//! The write guard of a [`Db::guarded`](crate::Db::guarded) handle: which tables it may
//! not write, and the check of rendered SQL against them.
//!
//! The check reads the statement text this crate rendered from a sea-query tree (or a
//! migration's DDL), so it sees exactly what will run: the statement's verb and its target
//! table, with any quoting (`"t"`, `` `t` ``) and schema prefix removed.

use corlith_core::{Error, Result};

/// The tables a handle may not write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Guard {
    tables: Vec<&'static str>,
}

impl Guard {
    pub(crate) fn add(&mut self, tables: &[&'static str]) {
        for table in tables {
            if !self.tables.contains(table) {
                self.tables.push(table);
            }
        }
    }

    /// Refuse `sql` if it writes a guarded table.
    pub(crate) fn check(&self, sql: &str) -> Result<()> {
        match written_table(sql) {
            Some(table) if self.tables.iter().any(|guarded| *guarded == table) => {
                Err(Error::access_denied(format!(
                    "this database handle may not write `{table}`: it is changed only through \
                     the authority gate"
                )))
            }
            _ => Ok(()),
        }
    }

    /// Refuse anything but reads and writes of unguarded tables (migrations, DDL).
    pub(crate) fn refuse_ddl() -> Result<()> {
        Err(Error::access_denied(
            "a guarded database handle applies no migrations",
        ))
    }
}

/// The table an `INSERT`, `UPDATE`, `DELETE`, `REPLACE` or `TRUNCATE` statement writes
/// (lowercase, unquoted, without a schema), or `None` for anything else.
pub(crate) fn written_table(sql: &str) -> Option<String> {
    let normalized: String = sql
        .chars()
        .filter(|c| !matches!(c, '"' | '`' | '[' | ']'))
        .map(|c| match c {
            '(' | ')' | ',' | ';' => ' ',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    let table = |index: usize| {
        tokens.get(index).map(|name| {
            name.rsplit_once('.')
                .map_or(*name, |(_, table)| table)
                .to_owned()
        })
    };
    let skip = |mut index: usize, words: &[&str]| {
        while tokens.get(index).is_some_and(|word| words.contains(word)) {
            index += 1;
        }
        index
    };
    for (index, word) in tokens.iter().enumerate() {
        match *word {
            "insert" | "replace" => {
                let at = skip(
                    index + 1,
                    &[
                        "or",
                        "replace",
                        "ignore",
                        "abort",
                        "rollback",
                        "fail",
                        "low_priority",
                        "high_priority",
                        "delayed",
                    ],
                );
                if tokens.get(at) == Some(&"into") {
                    return table(at + 1);
                }
            }
            "update" => {
                // `ON CONFLICT … DO UPDATE SET` and `ON DUPLICATE KEY UPDATE` name no table.
                if index > 0 && matches!(tokens[index - 1], "do" | "key") {
                    continue;
                }
                return table(skip(index + 1, &["only", "low_priority", "ignore", "or"]));
            }
            "delete" => {
                let at = skip(index + 1, &["low_priority", "quick", "ignore"]);
                if tokens.get(at) == Some(&"from") {
                    return table(skip(at + 1, &["only"]));
                }
            }
            "truncate" => return table(skip(index + 1, &["table", "only"])),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_table_is_found_in_every_dialect() {
        for (sql, table) in [
            (r#"INSERT INTO "users" ("id") VALUES ($1)"#, Some("users")),
            ("INSERT INTO `users` (`id`) VALUES (?)", Some("users")),
            ("insert or replace into users(id) values (1)", Some("users")),
            ("REPLACE INTO `roles` VALUES (1)", Some("roles")),
            (r#"UPDATE "public"."users" SET "a" = 1"#, Some("users")),
            (
                "UPDATE LOW_PRIORITY `user_roles` SET a = 1",
                Some("user_roles"),
            ),
            (
                r#"DELETE FROM "role_permissions" WHERE 1"#,
                Some("role_permissions"),
            ),
            ("DELETE FROM ONLY other_log", Some("other_log")),
            ("TRUNCATE TABLE some_log", Some("some_log")),
            (
                r#"INSERT INTO "config" ("k") VALUES (1) ON CONFLICT ("k") DO UPDATE SET "v" = 2"#,
                Some("config"),
            ),
            (
                "INSERT INTO `config` (`k`) VALUES (1) ON DUPLICATE KEY UPDATE `v` = 2",
                Some("config"),
            ),
            (r#"SELECT "id" FROM "users""#, None),
            ("", None),
        ] {
            assert_eq!(written_table(sql).as_deref(), table, "{sql}");
        }
    }

    #[test]
    fn a_guard_refuses_only_its_tables() {
        let mut guard = Guard::default();
        guard.add(&["users", "users", "roles"]);
        assert!(guard.check(r#"UPDATE "users" SET "a" = 1"#).is_err());
        assert!(guard.check("DELETE FROM roles").is_err());
        assert!(guard.check(r#"UPDATE "entities" SET "a" = 1"#).is_ok());
        assert!(guard.check(r#"SELECT * FROM "users""#).is_ok());
        assert!(matches!(Guard::refuse_ddl(), Err(Error::AccessDenied(_))));
    }
}
