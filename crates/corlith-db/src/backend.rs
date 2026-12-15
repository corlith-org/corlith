use corlith_core::{Error, Result};

/// The SQL dialect a statement is rendered in. MySQL and MariaDB share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialect {
    Postgres,
    MySql,
    Sqlite,
}

/// Which server a MySQL-protocol connection talks to, detected from `SELECT VERSION()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MySqlFlavor {
    MySql,
    MariaDb,
}

/// The four supported database targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backend {
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
}

impl Backend {
    /// Every target, in CI order.
    pub const ALL: [Self; 4] = [Self::Postgres, Self::MySql, Self::MariaDb, Self::Sqlite];

    pub fn dialect(self) -> Dialect {
        match self {
            Self::Postgres => Dialect::Postgres,
            Self::MySql | Self::MariaDb => Dialect::MySql,
            Self::Sqlite => Dialect::Sqlite,
        }
    }

    /// Lower-case name, as used in test output and CI job names.
    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::MySql => "mysql",
            Self::MariaDb => "mariadb",
            Self::Sqlite => "sqlite",
        }
    }
}

/// The URL scheme family of a database URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scheme {
    Postgres,
    MySql,
    Sqlite,
}

/// Pick the backend family from a database URL's scheme. The error never echoes the URL,
/// which may hold a password.
pub(crate) fn scheme(url: &str) -> Result<Scheme> {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme).unwrap_or("");
    match scheme.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" => Ok(Scheme::Postgres),
        "mysql" | "mariadb" => Ok(Scheme::MySql),
        "sqlite" => Ok(Scheme::Sqlite),
        _ => Err(Error::config(
            "database URL must start with postgres://, mysql://, mariadb:// or sqlite:",
        )),
    }
}

/// Oldest supported releases (see the multi-database design, "Supported versions").
const MIN_POSTGRES: u32 = 15;
const MIN_MYSQL: (u32, u32) = (8, 4);
const MIN_MARIADB: (u32, u32) = (10, 11);

/// Detect the flavour from `SELECT VERSION()` and refuse unsupported releases.
///
/// MySQL reports e.g. `8.4.6`; MariaDB reports e.g. `11.4.8-MariaDB-ubu2404`.
pub(crate) fn mysql_flavor(version: &str) -> Result<MySqlFlavor> {
    let flavor = if version.to_ascii_lowercase().contains("mariadb") {
        MySqlFlavor::MariaDb
    } else {
        MySqlFlavor::MySql
    };
    let (minimum, name) = match flavor {
        MySqlFlavor::MySql => (MIN_MYSQL, "MySQL"),
        MySqlFlavor::MariaDb => (MIN_MARIADB, "MariaDB"),
    };
    match major_minor(version) {
        Some(found) if found >= minimum => Ok(flavor),
        _ => Err(Error::config(format!(
            "{name} {version} is not supported; the minimum is {}.{}",
            minimum.0, minimum.1
        ))),
    }
}

/// Refuse Postgres releases below the supported floor (`server_version_num`, e.g. `170004`).
pub(crate) fn check_postgres(version_num: &str) -> Result<()> {
    match version_num.trim().parse::<u32>() {
        Ok(number) if number / 10_000 >= MIN_POSTGRES => Ok(()),
        _ => Err(Error::config(format!(
            "PostgreSQL {version_num} is not supported; the minimum is {MIN_POSTGRES}"
        ))),
    }
}

fn major_minor(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_select_the_backend_family() {
        assert_eq!(scheme("postgres://u@h/d").ok(), Some(Scheme::Postgres));
        assert_eq!(scheme("PostgreSQL://u@h/d").ok(), Some(Scheme::Postgres));
        assert_eq!(scheme("mysql://u@h/d").ok(), Some(Scheme::MySql));
        assert_eq!(scheme("mariadb://u@h/d").ok(), Some(Scheme::MySql));
        assert_eq!(scheme("sqlite://data.db").ok(), Some(Scheme::Sqlite));
        assert_eq!(scheme("sqlite:data.db").ok(), Some(Scheme::Sqlite));
        for bad in ["oracle://secret@h/d", "no-scheme", ""] {
            let error = scheme(bad).expect_err("rejected");
            assert!(matches!(&error, Error::Config(m) if !m.contains("secret")));
        }
    }

    #[test]
    fn detects_the_flavour_and_refuses_old_releases() {
        assert_eq!(mysql_flavor("8.4.6").ok(), Some(MySqlFlavor::MySql));
        assert_eq!(mysql_flavor("9.1.0").ok(), Some(MySqlFlavor::MySql));
        assert_eq!(
            mysql_flavor("11.4.8-MariaDB-ubu2404").ok(),
            Some(MySqlFlavor::MariaDb)
        );
        assert_eq!(
            mysql_flavor("10.11.2-MariaDB").ok(),
            Some(MySqlFlavor::MariaDb)
        );
        for old in ["8.0.40", "5.7.44", "10.6.20-MariaDB", "garbage", ""] {
            assert!(matches!(mysql_flavor(old), Err(Error::Config(_))), "{old}");
        }
        assert!(check_postgres("170004").is_ok());
        assert!(check_postgres("150000\n").is_ok());
        assert!(matches!(check_postgres("140011"), Err(Error::Config(_))));
        assert!(matches!(check_postgres("x"), Err(Error::Config(_))));
    }

    #[test]
    fn backends_map_to_dialects_and_names() {
        let names: Vec<_> = Backend::ALL.iter().map(|b| b.name()).collect();
        assert_eq!(names, ["postgres", "mysql", "mariadb", "sqlite"]);
        assert_eq!(Backend::MariaDb.dialect(), Dialect::MySql);
        assert_eq!(Backend::MySql.dialect(), Dialect::MySql);
        assert_eq!(Backend::Postgres.dialect(), Dialect::Postgres);
        assert_eq!(Backend::Sqlite.dialect(), Dialect::Sqlite);
    }
}
