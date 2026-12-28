//! A dialect-neutral schema DSL, rendered to Postgres, MySQL/MariaDB and SQLite DDL.
//!
//! Every definition is `const`-constructible, so a module declares its schema as constants:
//!
//! ```
//! use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
//!
//! const NOTES: Table = Table::new("notes")
//!     .columns(&[
//!         Column::new("id", Type::Uuid),
//!         Column::new("title", Type::Text { max: Some(255) }),
//!         Column::new("body", Type::Json).nullable(),
//!     ])
//!     .primary_key(&["id"]);
//!
//! const NOTES_0001: Migration = Migration::new(
//!     "notes",
//!     "0001_create",
//!     &[
//!         Step::CreateTable(NOTES),
//!         Step::CreateIndex(Index::new("notes_title_idx", "notes", &["title"])),
//!     ],
//! );
//! # let _ = NOTES_0001;
//! ```
//!
//! Each [`Step`] renders to exactly one statement, so the MySQL migrator can record progress
//! step by step. [`Step::Raw`] is the escape hatch: it names the SQL for every dialect,
//! where [`Sql::Skip`] states explicitly that a dialect has nothing to do.
//!
//! The rules the DSL enforces (checked for the whole migration list before anything runs):
//! lower-case `snake_case` names of at most 63 characters, unique across the schema; key
//! columns (primary key, unique, foreign key, index) are bounded `Text` or a fixed-width
//! type, at most [`MAX_KEY_BYTES`] per key; primary-key columns are `NOT NULL`; an added
//! `NOT NULL` column has a default; a foreign key references a primary key or unique
//! constraint of a known table, column for column.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use corlith_core::{Error, Result};

use crate::backend::{Backend, Dialect};

/// The text collation of MySQL and MariaDB columns: binary and NO PAD, so `'a'` and `'a '`
/// differ in comparisons and unique keys, as they do on Postgres and SQLite. (Their
/// `utf8mb4_bin` is PAD SPACE.) MariaDB 10.11 has no `utf8mb4_0900_bin`, hence two names.
pub fn text_collation(backend: Backend) -> &'static str {
    match backend {
        Backend::MariaDb => "utf8mb4_nopad_bin",
        _ => "utf8mb4_0900_bin",
    }
}

/// Longest identifier on every backend (Postgres truncates at 63; MySQL allows 64).
pub const MAX_NAME: usize = 63;
/// Largest index key InnoDB accepts, in bytes (`utf8mb4` text counts 4 bytes a character).
pub const MAX_KEY_BYTES: u32 = 3072;

/// A logical column type and its storage on each backend.
///
/// | Type | Postgres | MySQL / MariaDB | SQLite |
/// |---|---|---|---|
/// | `Uuid` | `UUID` | `BINARY(16)` | `BLOB` |
/// | `Text { max: Some(n) }` | `VARCHAR(n) COLLATE "C"` | `VARCHAR(n)` with a binary NO PAD collation | `TEXT` + length check |
/// | `Text { max: None }` | `TEXT COLLATE "C"` | `LONGTEXT` with a binary NO PAD collation | `TEXT` |
/// | `Bool` | `BOOLEAN` | `BOOLEAN` | `BOOLEAN` |
/// | `Int` | `INTEGER` | `INT` | `INTEGER` |
/// | `BigInt` | `BIGINT` | `BIGINT` | `INTEGER` |
/// | `Json` | `JSONB` | `JSON` (MariaDB: `LONGTEXT` + `JSON_VALID` check) | `TEXT` + `json_valid` check |
/// | `Timestamp` | `TIMESTAMPTZ` | `DATETIME(6)` | `TEXT`, fixed width (see [`Timestamp`](crate::Timestamp)) |
///
/// The SQLite checks give it the same rejections the typed backends make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Uuid,
    Text { max: Option<u32> },
    Bool,
    Int,
    BigInt,
    Json,
    Timestamp,
}

impl Type {
    /// Bytes this type takes in an index key, or `None` if it cannot be indexed.
    fn key_bytes(self) -> Option<u32> {
        match self {
            Self::Uuid => Some(16),
            Self::Text { max: Some(n) } => Some(n.saturating_mul(4)),
            Self::Text { max: None } | Self::Json => None,
            Self::Bool => Some(1),
            Self::Int => Some(4),
            Self::BigInt | Self::Timestamp => Some(8),
        }
    }

    fn render(self, backend: Backend) -> String {
        let collate = text_collation(backend);
        match (backend.dialect(), self) {
            (Dialect::Postgres, Self::Uuid) => "UUID".into(),
            (Dialect::Postgres, Self::Text { max: Some(n) }) => {
                format!("VARCHAR({n}) COLLATE \"C\"")
            }
            (Dialect::Postgres, Self::Text { max: None }) => "TEXT COLLATE \"C\"".into(),
            (Dialect::Postgres, Self::Int) => "INTEGER".into(),
            (Dialect::Postgres, Self::Json) => "JSONB".into(),
            (Dialect::Postgres, Self::Timestamp) => "TIMESTAMPTZ".into(),
            (Dialect::MySql, Self::Uuid) => "BINARY(16)".into(),
            (Dialect::MySql, Self::Text { max: Some(n) }) => {
                format!("VARCHAR({n}) COLLATE {collate}")
            }
            (Dialect::MySql, Self::Text { max: None }) => format!("LONGTEXT COLLATE {collate}"),
            (Dialect::MySql, Self::Int) => "INT".into(),
            (Dialect::MySql, Self::Json) => "JSON".into(),
            (Dialect::MySql, Self::Timestamp) => "DATETIME(6)".into(),
            (Dialect::Sqlite, Self::Uuid) => "BLOB".into(),
            (Dialect::Sqlite, Self::Text { .. } | Self::Json | Self::Timestamp) => "TEXT".into(),
            (Dialect::Sqlite, Self::Int | Self::BigInt) => "INTEGER".into(),
            (_, Self::Bool) => "BOOLEAN".into(),
            (_, Self::BigInt) => "BIGINT".into(),
        }
    }

    /// SQLite has no typed storage; these checks reject what the other backends' types do.
    fn sqlite_check(self, column: &str) -> Option<String> {
        let column = quote(Dialect::Sqlite, column);
        match self {
            Self::Uuid => Some(format!("CHECK (length({column}) = 16)")),
            Self::Text { max: Some(n) } => Some(format!("CHECK (length({column}) <= {n})")),
            Self::Json => Some(format!("CHECK (json_valid({column}))")),
            Self::Timestamp => Some(format!(
                "CHECK (length({column}) = {})",
                crate::timestamp::TEXT_LEN
            )),
            Self::Text { max: None } | Self::Bool | Self::Int | Self::BigInt => None,
        }
    }
}

/// A literal column default. Time defaults are not offered: bind the time from Rust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnDefault {
    Bool(bool),
    Int(i64),
    Text(&'static str),
    /// JSON text, e.g. `"{}"`.
    Json(&'static str),
}

impl ColumnDefault {
    fn fits(self, ty: Type) -> bool {
        match (self, ty) {
            (Self::Bool(_), Type::Bool)
            | (Self::Int(_), Type::Int | Type::BigInt)
            | (Self::Json(_), Type::Json) => true,
            (Self::Text(text), Type::Text { max }) => {
                max.is_none_or(|max| text.chars().count() <= max as usize)
            }
            _ => false,
        }
    }

    fn render(self, dialect: Dialect, ty: Type) -> String {
        match self {
            Self::Bool(true) => "TRUE".into(),
            Self::Bool(false) => "FALSE".into(),
            Self::Int(n) => n.to_string(),
            Self::Text(text) | Self::Json(text) => {
                let literal = string_literal(dialect, text);
                // MySQL accepts a default on TEXT/JSON columns only as an expression.
                let expression = matches!(ty, Type::Json | Type::Text { max: None });
                if dialect == Dialect::MySql && expression {
                    format!("({literal})")
                } else {
                    literal
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    pub name: &'static str,
    pub ty: Type,
    pub nullable: bool,
    pub default: Option<ColumnDefault>,
}

impl Column {
    /// A `NOT NULL` column without a default.
    pub const fn new(name: &'static str, ty: Type) -> Self {
        Self {
            name,
            ty,
            nullable: false,
            default: None,
        }
    }

    pub const fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub const fn default(mut self, default: ColumnDefault) -> Self {
        self.default = Some(default);
        self
    }

    pub(crate) fn render(&self, backend: Backend) -> String {
        let dialect = backend.dialect();
        let mut sql = format!("{} {}", quote(dialect, self.name), self.ty.render(backend));
        if !self.nullable {
            sql.push_str(" NOT NULL");
        }
        if let Some(default) = self.default {
            let _ = write!(sql, " DEFAULT {}", default.render(dialect, self.ty));
        }
        if dialect == Dialect::Sqlite
            && let Some(check) = self.ty.sqlite_check(self.name)
        {
            sql.push(' ');
            sql.push_str(&check);
        }
        sql
    }
}

/// What deleting a referenced row does to the referencing rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDelete {
    /// Refuse the delete (checked at the end of the statement).
    NoAction,
    /// Refuse the delete immediately.
    Restrict,
    Cascade,
    SetNull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForeignKey {
    pub name: &'static str,
    pub columns: &'static [&'static str],
    /// The referenced table.
    pub table: &'static str,
    /// The referenced columns: its primary key or one of its unique constraints.
    pub references: &'static [&'static str],
    pub on_delete: OnDelete,
}

impl ForeignKey {
    pub const fn new(
        name: &'static str,
        columns: &'static [&'static str],
        table: &'static str,
        references: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            columns,
            table,
            references,
            on_delete: OnDelete::NoAction,
        }
    }

    pub const fn on_delete(mut self, action: OnDelete) -> Self {
        self.on_delete = action;
        self
    }
}

/// A named unique constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unique {
    pub name: &'static str,
    pub columns: &'static [&'static str],
}

impl Unique {
    pub const fn new(name: &'static str, columns: &'static [&'static str]) -> Self {
        Self { name, columns }
    }
}

/// A named `CHECK` constraint. The expression is static SQL that must mean the same on
/// every backend (comparisons, `IN` lists, `length(...)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub expr: &'static str,
}

impl Check {
    pub const fn new(name: &'static str, expr: &'static str) -> Self {
        Self { name, expr }
    }
}

/// A table. Its primary key is named `<table>_pkey` on every backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
    pub primary_key: &'static [&'static str],
    pub uniques: &'static [Unique],
    pub foreign_keys: &'static [ForeignKey],
    pub checks: &'static [Check],
}

impl Table {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            columns: &[],
            primary_key: &[],
            uniques: &[],
            foreign_keys: &[],
            checks: &[],
        }
    }

    pub const fn columns(mut self, columns: &'static [Column]) -> Self {
        self.columns = columns;
        self
    }

    pub const fn primary_key(mut self, columns: &'static [&'static str]) -> Self {
        self.primary_key = columns;
        self
    }

    pub const fn uniques(mut self, uniques: &'static [Unique]) -> Self {
        self.uniques = uniques;
        self
    }

    pub const fn foreign_keys(mut self, foreign_keys: &'static [ForeignKey]) -> Self {
        self.foreign_keys = foreign_keys;
        self
    }

    pub const fn checks(mut self, checks: &'static [Check]) -> Self {
        self.checks = checks;
        self
    }

    /// `<table>_pkey`.
    pub fn primary_key_name(&self) -> String {
        format!("{}_pkey", self.name)
    }

    pub(crate) fn render(&self, backend: Backend, if_not_exists: bool) -> String {
        let dialect = backend.dialect();
        let q = |name: &str| quote(dialect, name);
        let list = |names: &[&str]| names.iter().map(|n| q(n)).collect::<Vec<_>>().join(", ");
        let mut items: Vec<String> = self.columns.iter().map(|c| c.render(backend)).collect();
        if !self.primary_key.is_empty() {
            let columns = list(self.primary_key);
            items.push(match dialect {
                Dialect::MySql => format!("PRIMARY KEY ({columns})"),
                _ => format!(
                    "CONSTRAINT {} PRIMARY KEY ({columns})",
                    q(&self.primary_key_name())
                ),
            });
        }
        for unique in self.uniques {
            let (name, columns) = (q(unique.name), list(unique.columns));
            items.push(match dialect {
                Dialect::MySql => format!("UNIQUE KEY {name} ({columns})"),
                _ => format!("CONSTRAINT {name} UNIQUE ({columns})"),
            });
        }
        for fk in self.foreign_keys {
            let action = match fk.on_delete {
                OnDelete::NoAction => "",
                OnDelete::Restrict => " ON DELETE RESTRICT",
                OnDelete::Cascade => " ON DELETE CASCADE",
                OnDelete::SetNull => " ON DELETE SET NULL",
            };
            items.push(format!(
                "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}){action}",
                q(fk.name),
                list(fk.columns),
                q(fk.table),
                list(fk.references)
            ));
        }
        for check in self.checks {
            items.push(format!(
                "CONSTRAINT {} CHECK ({})",
                q(check.name),
                check.expr
            ));
        }
        let mut sql = format!(
            "CREATE TABLE {}{} (\n    {}\n)",
            if if_not_exists { "IF NOT EXISTS " } else { "" },
            q(self.name),
            items.join(",\n    ")
        );
        if dialect == Dialect::MySql {
            let _ = write!(
                sql,
                " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE={}",
                text_collation(backend)
            );
        }
        sql
    }
}

/// A secondary index, unique or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Index {
    pub name: &'static str,
    pub table: &'static str,
    pub columns: &'static [&'static str],
    pub unique: bool,
}

impl Index {
    pub const fn new(
        name: &'static str,
        table: &'static str,
        columns: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            table,
            columns,
            unique: false,
        }
    }

    pub const fn unique(mut self) -> Self {
        self.unique = true;
        self
    }
}

/// The SQL of an escape-hatch step for one dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sql {
    /// One statement (one statement only, so MySQL progress stays exact).
    Run(&'static str),
    /// Nothing to do on this dialect. The step is still recorded as done.
    Skip,
}

/// One schema change; renders to one statement on each dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    CreateTable(Table),
    DropTable(&'static str),
    AddColumn {
        table: &'static str,
        column: Column,
    },
    CreateIndex(Index),
    DropIndex {
        table: &'static str,
        name: &'static str,
    },
    /// Dialect-specific SQL; every dialect must be spelled out.
    Raw {
        postgres: Sql,
        mysql: Sql,
        sqlite: Sql,
    },
}

/// A named list of steps owned by a provider (module). Identified by `(provider, name)` and
/// applied in list order; never edit or reorder a released one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub provider: &'static str,
    pub name: &'static str,
    pub steps: &'static [Step],
}

impl Migration {
    pub const fn new(provider: &'static str, name: &'static str, steps: &'static [Step]) -> Self {
        Self {
            provider,
            name,
            steps,
        }
    }
}

/// What one step does on the dialect being planned for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Planned {
    /// DDL rendered by the DSL.
    Rendered(String),
    /// The escape hatch's static SQL.
    Static(&'static str),
    Skip,
}

/// A unique key the DSL declares: `(table, columns, name)`.
pub(crate) type UniqueKey = (&'static str, Vec<&'static str>, String);

/// The validated, rendered form of a migration list.
#[derive(Debug)]
pub(crate) struct Plan {
    /// Per migration, the planned statement of each step.
    pub migrations: Vec<(Migration, Vec<Planned>)>,
    pub uniques: Vec<UniqueKey>,
}

/// Validate `migrations` (in order, as one schema history) and render every step for
/// `backend`.
pub(crate) fn plan(migrations: &[Migration], backend: Backend) -> Result<Plan> {
    let mut model = Model::default();
    let mut ids = HashSet::new();
    let mut planned = Vec::with_capacity(migrations.len());
    for migration in migrations {
        let id = format!("{}/{}", migration.provider, migration.name);
        let context = |error: Error| match error {
            Error::Config(why) => Error::config(format!("migration {id}: {why}")),
            other => other,
        };
        check_label(migration.provider).map_err(context)?;
        check_label(migration.name).map_err(context)?;
        if !ids.insert((migration.provider, migration.name)) {
            return Err(context(Error::config("is listed twice")));
        }
        if migration.steps.is_empty() {
            return Err(context(Error::config("has no steps")));
        }
        let steps = migration
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                model.apply(step, backend).map_err(|error| match error {
                    Error::Config(why) => {
                        Error::config(format!("migration {id} step {}: {why}", index + 1))
                    }
                    other => other,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        planned.push((*migration, steps));
    }
    Ok(Plan {
        migrations: planned,
        uniques: model.uniques(),
    })
}

/// Render every step of `migrations` for `dialect`, as the migrator would run them
/// (skipped escape-hatch steps are left out). Validates first. MySQL-dialect DDL is
/// rendered for MySQL; see [`render_for`] for MariaDB.
pub fn render(migrations: &[Migration], dialect: Dialect) -> Result<Vec<String>> {
    render_for(
        migrations,
        match dialect {
            Dialect::Postgres => Backend::Postgres,
            Dialect::MySql => Backend::MySql,
            Dialect::Sqlite => Backend::Sqlite,
        },
    )
}

/// [`render`] for one backend.
pub fn render_for(migrations: &[Migration], backend: Backend) -> Result<Vec<String>> {
    Ok(plan(migrations, backend)?
        .migrations
        .into_iter()
        .flat_map(|(_, steps)| steps)
        .filter_map(|step| match step {
            Planned::Rendered(sql) => Some(sql),
            Planned::Static(sql) => Some(sql.to_owned()),
            Planned::Skip => None,
        })
        .collect())
}

/// What the escape-hatch steps among `steps` run on `dialect`.
pub(crate) fn raw_statements(steps: &[Step], dialect: Dialect) -> Vec<&'static str> {
    let ran = |step: &Step| match step {
        Step::Raw {
            postgres,
            mysql,
            sqlite,
        } => match dialect {
            Dialect::Postgres => Some(*postgres),
            Dialect::MySql => Some(*mysql),
            Dialect::Sqlite => Some(*sqlite),
        },
        _ => None,
    };
    steps
        .iter()
        .filter_map(ran)
        .filter_map(|sql| match sql {
            Sql::Run(text) => Some(text),
            Sql::Skip => None,
        })
        .collect()
}

/// The schema as the migrations so far define it, for validation.
#[derive(Debug, Default)]
struct Model {
    tables: HashMap<&'static str, TableModel>,
    /// Every constraint and index name in use, with its table.
    names: HashMap<String, &'static str>,
    /// Unique indexes created by `CreateIndex`, by name.
    unique_indexes: HashMap<&'static str, (&'static str, Vec<&'static str>)>,
}

#[derive(Debug)]
struct TableModel {
    columns: Vec<Column>,
    /// The primary key and unique constraints, by name.
    keys: Vec<(String, Vec<&'static str>)>,
    /// Tables this one references.
    references: Vec<&'static str>,
}

impl TableModel {
    fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}

impl Model {
    fn apply(&mut self, step: &Step, backend: Backend) -> Result<Planned> {
        let dialect = backend.dialect();
        match step {
            Step::CreateTable(table) => {
                self.create_table(table)?;
                Ok(Planned::Rendered(table.render(backend, false)))
            }
            Step::DropTable(name) => {
                self.drop_table(name)?;
                Ok(Planned::Rendered(format!(
                    "DROP TABLE {}",
                    quote(dialect, name)
                )))
            }
            Step::AddColumn { table, column } => {
                self.add_column(table, column)?;
                Ok(Planned::Rendered(format!(
                    "ALTER TABLE {} ADD COLUMN {}",
                    quote(dialect, table),
                    column.render(backend)
                )))
            }
            Step::CreateIndex(index) => {
                self.create_index(index)?;
                let columns: Vec<String> =
                    index.columns.iter().map(|c| quote(dialect, c)).collect();
                Ok(Planned::Rendered(format!(
                    "CREATE {}INDEX {} ON {} ({})",
                    if index.unique { "UNIQUE " } else { "" },
                    quote(dialect, index.name),
                    quote(dialect, index.table),
                    columns.join(", ")
                )))
            }
            Step::DropIndex { table, name } => {
                self.drop_index(table, name)?;
                Ok(Planned::Rendered(match dialect {
                    Dialect::MySql => format!(
                        "DROP INDEX {} ON {}",
                        quote(dialect, name),
                        quote(dialect, table)
                    ),
                    _ => format!("DROP INDEX {}", quote(dialect, name)),
                }))
            }
            Step::Raw {
                postgres,
                mysql,
                sqlite,
            } => {
                for sql in [postgres, mysql, sqlite] {
                    if matches!(sql, Sql::Run(text) if text.trim().is_empty()) {
                        return Err(Error::config("raw SQL is empty; use Sql::Skip"));
                    }
                }
                let sql = match dialect {
                    Dialect::Postgres => postgres,
                    Dialect::MySql => mysql,
                    Dialect::Sqlite => sqlite,
                };
                Ok(match sql {
                    Sql::Run(text) => Planned::Static(text),
                    Sql::Skip => Planned::Skip,
                })
            }
        }
    }

    fn claim(&mut self, name: &str, table: &'static str) -> Result<()> {
        check_name(name)?;
        if self.names.contains_key(name) {
            return Err(Error::config(format!("the name `{name}` is already used")));
        }
        self.names.insert(name.to_owned(), table);
        Ok(())
    }

    fn table(&self, name: &str) -> Result<&TableModel> {
        self.tables
            .get(name)
            .ok_or_else(|| Error::config(format!("unknown table `{name}`")))
    }

    fn create_table(&mut self, table: &Table) -> Result<()> {
        check_name(table.name)?;
        if self.tables.contains_key(table.name) {
            return Err(Error::config(format!(
                "table `{}` already exists",
                table.name
            )));
        }
        if table.columns.is_empty() {
            return Err(Error::config(format!(
                "table `{}` has no columns",
                table.name
            )));
        }
        let mut model = TableModel {
            columns: Vec::new(),
            keys: Vec::new(),
            references: Vec::new(),
        };
        for column in table.columns {
            check_column(&model, column)?;
            model.columns.push(*column);
        }
        if !table.primary_key.is_empty() {
            check_key(&model, table.primary_key)?;
            if let Some(column) = table
                .primary_key
                .iter()
                .filter_map(|c| model.column(c))
                .find(|c| c.nullable)
            {
                return Err(Error::config(format!(
                    "primary-key column `{}` must be NOT NULL",
                    column.name
                )));
            }
            let name = table.primary_key_name();
            self.claim(&name, table.name)?;
            model.keys.push((name, table.primary_key.to_vec()));
        }
        for unique in table.uniques {
            check_key(&model, unique.columns)?;
            self.claim(unique.name, table.name)?;
            model
                .keys
                .push((unique.name.to_owned(), unique.columns.to_vec()));
        }
        for fk in table.foreign_keys {
            check_key(&model, fk.columns)?;
            let target = if fk.table == table.name {
                &model
            } else {
                self.table(fk.table)?
            };
            check_reference(&model, target, fk)?;
            self.claim(fk.name, table.name)?;
            if fk.table != table.name {
                model.references.push(fk.table);
            }
        }
        for check in table.checks {
            if check.expr.trim().is_empty() {
                return Err(Error::config(format!("check `{}` is empty", check.name)));
            }
            self.claim(check.name, table.name)?;
        }
        self.tables.insert(table.name, model);
        Ok(())
    }

    fn drop_table(&mut self, name: &'static str) -> Result<()> {
        self.table(name)?;
        if let Some((other, _)) = self
            .tables
            .iter()
            .find(|(other, model)| **other != name && model.references.contains(&name))
        {
            return Err(Error::config(format!(
                "table `{name}` is still referenced by `{other}`"
            )));
        }
        self.tables.remove(name);
        self.names.retain(|_, table| *table != name);
        self.unique_indexes.retain(|_, (table, _)| *table != name);
        Ok(())
    }

    fn add_column(&mut self, table: &'static str, column: &Column) -> Result<()> {
        let model = self.table(table)?;
        check_column(model, column)?;
        if !column.nullable && column.default.is_none() {
            return Err(Error::config(format!(
                "added column `{}` is NOT NULL, so it needs a default",
                column.name
            )));
        }
        if let Some(model) = self.tables.get_mut(table) {
            model.columns.push(*column);
        }
        Ok(())
    }

    fn create_index(&mut self, index: &Index) -> Result<()> {
        check_key(self.table(index.table)?, index.columns)?;
        self.claim(index.name, index.table)?;
        if index.unique {
            self.unique_indexes
                .insert(index.name, (index.table, index.columns.to_vec()));
        }
        Ok(())
    }

    fn drop_index(&mut self, table: &'static str, name: &'static str) -> Result<()> {
        let is_constraint = self
            .tables
            .get(table)
            .is_some_and(|model| model.keys.iter().any(|(key, _)| key == name));
        if self.names.get(name) != Some(&table) || is_constraint {
            return Err(Error::config(format!(
                "`{name}` is not an index on `{table}`"
            )));
        }
        self.names.remove(name);
        self.unique_indexes.remove(name);
        Ok(())
    }

    /// Every unique key of the final schema.
    fn uniques(&self) -> Vec<UniqueKey> {
        let mut keys: Vec<UniqueKey> = self
            .tables
            .iter()
            .flat_map(|(table, model)| {
                model
                    .keys
                    .iter()
                    .map(|(name, columns)| (*table, columns.clone(), name.clone()))
            })
            .chain(
                self.unique_indexes
                    .iter()
                    .map(|(name, (table, columns))| (*table, columns.clone(), (*name).to_owned())),
            )
            .collect();
        keys.sort();
        keys
    }
}

fn check_column(table: &TableModel, column: &Column) -> Result<()> {
    check_name(column.name)?;
    if table.column(column.name).is_some() {
        return Err(Error::config(format!(
            "column `{}` is declared twice",
            column.name
        )));
    }
    if let Type::Text { max: Some(0) } = column.ty {
        return Err(Error::config(format!(
            "column `{}` has a zero length",
            column.name
        )));
    }
    if let Some(default) = column.default
        && !default.fits(column.ty)
    {
        return Err(Error::config(format!(
            "the default of `{}` does not fit its type",
            column.name
        )));
    }
    Ok(())
}

/// Key columns exist, are indexable and fit in one InnoDB key.
fn check_key(table: &TableModel, columns: &[&str]) -> Result<()> {
    if columns.is_empty() {
        return Err(Error::config("a key needs at least one column"));
    }
    let mut bytes = 0u32;
    for (position, name) in columns.iter().enumerate() {
        if columns[..position].contains(name) {
            return Err(Error::config(format!(
                "key column `{name}` is listed twice"
            )));
        }
        let column = table
            .column(name)
            .ok_or_else(|| Error::config(format!("unknown column `{name}`")))?;
        let size = column.ty.key_bytes().ok_or_else(|| {
            Error::config(format!(
                "column `{name}` cannot be in a key: use bounded Text, not unbounded Text or Json"
            ))
        })?;
        bytes = bytes.saturating_add(size);
    }
    if bytes > MAX_KEY_BYTES {
        return Err(Error::config(format!(
            "key ({}) is {bytes} bytes; the limit is {MAX_KEY_BYTES}",
            columns.join(", ")
        )));
    }
    Ok(())
}

fn check_reference(from: &TableModel, to: &TableModel, fk: &ForeignKey) -> Result<()> {
    if fk.columns.len() != fk.references.len() {
        return Err(Error::config(format!(
            "foreign key `{}` has {} columns but references {}",
            fk.name,
            fk.columns.len(),
            fk.references.len()
        )));
    }
    if !to
        .keys
        .iter()
        .any(|(_, key)| key.as_slice() == fk.references)
    {
        return Err(Error::config(format!(
            "foreign key `{}` must reference the primary key or a unique constraint of `{}`",
            fk.name, fk.table
        )));
    }
    for (column, referenced) in fk.columns.iter().zip(fk.references) {
        let (Some(column), Some(referenced)) = (from.column(column), to.column(referenced)) else {
            return Err(Error::config(format!(
                "foreign key `{}` names an unknown column",
                fk.name
            )));
        };
        if std::mem::discriminant(&column.ty) != std::mem::discriminant(&referenced.ty) {
            return Err(Error::config(format!(
                "foreign key `{}`: `{}` and `{}` have different types",
                fk.name, column.name, referenced.name
            )));
        }
        if fk.on_delete == OnDelete::SetNull && !column.nullable {
            return Err(Error::config(format!(
                "foreign key `{}` sets `{}` to NULL, so it must be nullable",
                fk.name, column.name
            )));
        }
    }
    Ok(())
}

/// Lower-case `snake_case`, at most [`MAX_NAME`] characters.
fn check_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.len() <= MAX_NAME;
    if valid {
        Ok(())
    } else {
        Err(Error::config(format!(
            "`{name}` is not a valid name: lower-case letters, digits and `_`, starting with \
             a letter, at most {MAX_NAME} characters"
        )))
    }
}

/// Providers and migration names go into the ledger's 128-character columns.
fn check_label(label: &str) -> Result<()> {
    let valid = !label.is_empty()
        && label.len() <= 128
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if valid {
        Ok(())
    } else {
        Err(Error::config(format!(
            "`{label}` is not a valid provider or migration name"
        )))
    }
}

/// Quote an identifier. Names are validated, so the quote character never occurs inside.
pub(crate) fn quote(dialect: Dialect, name: &str) -> String {
    match dialect {
        Dialect::MySql => format!("`{name}`"),
        Dialect::Postgres | Dialect::Sqlite => format!("\"{name}\""),
    }
}

/// A SQL string literal. MySQL also treats backslash as an escape character by default.
fn string_literal(dialect: Dialect, text: &str) -> String {
    let mut escaped = text.replace('\'', "''");
    if dialect == Dialect::MySql {
        escaped = escaped.replace('\\', "\\\\");
    }
    format!("'{escaped}'")
}
