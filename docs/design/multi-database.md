# Design: Postgres, MySQL/MariaDB and SQLite support

Status: accepted. The three owner decisions are recorded under "Decisions" below.

This document is for the engineers implementing multi-database support. Crates are named
generically ("the db crate", "the entity crate", "the auth crate", "the http crate", "the kernel
crate", "the admin crate", "the cli crate") because the project is being renamed to Corlith.
File references are relative to the named crate (for example `src/query.rs` in the entity crate).

Claims about libraries and databases carry one of these labels:

- **VERIFIED (local):** checked against the locked sources in `~/.cargo/registry/src/*/`
  (sqlx 0.9.1, tower-sessions-sqlx-store 0.16.0, libsqlite3-sys 0.40.0).
- **VERIFIED:** checked against the URL given.
- **VERIFIED (test):** pinned by a test in the db crate that runs on every backend (MySQL
  8.4.11, MariaDB 11.4.14, PostgreSQL 17, bundled SQLite), or by a spike against those
  servers where noted.
- **UNVERIFIED:** not checked. Every UNVERIFIED claim is repeated in "Open verification items"
  at the end.

## 1. Inventory of Postgres-specific constructs

The workspace has about 70 SQL statement sites in `src` and 121 `#[sqlx::test]` sites across
21 test files.

| Construct | Count | Where | Replacement |
|---|---|---|---|
| Numbered `$n` binds, including reuse and gaps (UPDATE uses `$4..$12`) | every statement | e.g. entity `src/entity.rs:42-44`, entity `src/query.rs:316-327` | sea-query placeholders per dialect |
| `JSONB` columns; `'{}'::jsonb` default | 4 + 1 | entity `migrations/0001_config_kv.sql:3,10`; entity `migrations/0002_entities.sql:10,28` | DSL `Json`: JSONB / JSON / LONGTEXT (MariaDB) / TEXT |
| `UUID` columns | 8 | entity `0002`, auth `0001` | DSL `Uuid`: uuid / BINARY(16) / BLOB. sqlx already encodes `Uuid` as bytes on MySQL and SQLite (VERIFIED local) |
| `TIMESTAMPTZ` | 10 | all migrations; db `src/migrate.rs:37` | DSL `Timestamp`: timestamptz / DATETIME(6) with session time zone `+00:00` (sqlx default, VERIFIED local) / fixed-width TEXT |
| `DEFAULT now()`; `now()` in DML | 6 + 8 | migrations; entity `src/subtype.rs:21`, `src/config.rs:17-18`, `src/kv.rs:12-13`; auth `src/user.rs:343,361,551` | Bind the time from Rust (the entity crate's `now()` already does this) |
| `now() - make_interval(...)` / `interval` literals | 2 + 3 in tests | auth `src/user.rs:567,589`; auth `tests/authenticate.rs:144,185,260` | Compute the cutoff in Rust and bind it |
| `ON CONFLICT ... DO UPDATE SET ... EXCLUDED` | 2 | entity `src/config.rs:17`, `src/kv.rs:12` | sea-query `OnConflict` (MySQL: `ON DUPLICATE KEY UPDATE`) |
| `ON CONFLICT DO NOTHING` | 2 | entity `src/subtype.rs:21`; auth `src/role.rs:209` | `do_nothing_on(pk)` on MySQL (VERIFIED, see §2). For `subtype.rs`, a plain INSERT with the unique violation mapped to `Conflict` |
| `RETURNING` | 6 | entity `src/entity.rs:46`; auth `src/role.rs:125,167`, `src/user.rs:245,343,552` | Remove everywhere: write, then SELECT in the same transaction |
| `= ANY($1)` with array binds | 8 | auth `src/access.rs:136`, `src/role.rs:313`, `src/user.rs:397,442,466`; entity `src/entity.rs:36,63`, `src/query.rs:288` | Expanded `IN (...)`; an empty list becomes `FALSE` |
| `unnest($2::text[])` | 2 | auth `src/role.rs:254`, `src/user.rs:421` | Multi-row `VALUES` |
| `ILIKE ... ESCAPE '\'` | 3 | entity `src/query.rs:302,342`; auth `src/user.rs:28` | `instr` / `strpos` over Rust-folded text; no LIKE at all |
| `lower()` unique indexes and lookups | 2 + 4 | auth `migrations/0001_create_auth.sql:14-15`; auth `src/user.rs:276,289,311,516` | `username_folded` / `email_folded` columns filled from Rust, with plain unique indexes |
| `starts_with()` | 2 | entity `src/config.rs:16`, `src/kv.rs:16` | `substr(col, 1, n) = ?` on binary-collated columns |
| `SELECT ... FOR UPDATE` | 1 | entity `src/config.rs:14` | Kept on PG and MySQL; on SQLite, `BEGIN IMMEDIATE` |
| `count(*) FILTER (WHERE ...)` | 1 | auth `src/user.rs:565` | `SUM(CASE ...)` |
| `fields - text[]`, `?\|` | 1 | entity `src/subtype.rs:19-20` | JSON layer `remove_keys` (`json_remove` / `JSON_REMOVE`) |
| jsonb functions and casts: `jsonb_array_elements`, `jsonb_typeof`, `jsonb_build_array`, `->`, `#>>`, `::jsonb`, `COLLATE "C"`, `NULLS LAST` | ~14 fragments | entity `src/query.rs:267-385` | Per-dialect JSON layer (§3.1) |
| GIN index | 1 | entity `0002:21` | Postgres-only escape hatch |
| `BIGSERIAL` | 1 | auth `0001:43` | UUID v7 key generated in Rust |
| `TEXT` primary keys / indexed TEXT | 6 tables | config, kv, roles, role_permissions, user_roles, schema_migrations | MySQL cannot index unbounded TEXT. Use `VARCHAR(n)` (DSL `Text { max }`) with binary collation |
| `pg_advisory_xact_lock`; transactional DDL; multi-statement `raw_sql` | 1 each | db `src/migrate.rs:51-97` | Per-dialect migrator (§3.2) |
| `to_regclass` | 2 (tests) | db `tests/db.rs:67,71` | A `table_exists` helper on `Db` |
| SQLSTATE codes; `db.constraint()` | 2 + 2 | db `src/error.rs:4-23`; auth `src/db.rs:17` | `DatabaseError::kind()` plus a per-dialect constraint name (§3.3) |
| `PgRow`, `PgConnection`, `PgExecutor`, `PgArguments`, `PgPoolOptions` | ~12 | entity `src/entity.rs:9,244-312`, `src/config.rs:11`, `src/query.rs:19,446`; db `src/lib.rs:17,23` | `Db` / `Tx` enums; rows decoded generically |
| Postgres session store (`tower_sessions.session`) | 1 + 2 tests | http `src/session.rs:16,65`; http `tests/postgres_sessions.rs:32`; kernel `tests/kernel.rs:615` | Session store enum (§3.1) |
| `#[sqlx::test]`; `DATABASE_URL` in `.cargo/config.toml`; Postgres-only `compose.yaml`; Postgres default URL | 121; 1; 1; 1 | tests; `.cargo/config.toml`; `compose.yaml`; core `src/settings.rs:135` | A project test attribute; three-backend CI (§4) |

## 2. What the libraries and databases can do today

### sqlx 0.9.1

- `Any` supports only Null, Bool, SmallInt, Integer, BigInt, Real, Double, Text and Blob. There
  is no JSON, UUID or chrono support (VERIFIED local, `sqlx-core/src/any/type_info.rs`).
- The MySQL and SQLite drivers implement `kind()`, which maps errors to `UniqueViolation` and
  `ForeignKeyViolation`. They do not implement `constraint()`, so it returns `None` (VERIFIED
  local).
- Exception: SQLite implements `ON DELETE RESTRICT` with an internal trigger, so that
  violation arrives as `SQLITE_CONSTRAINT_TRIGGER` (code 1811) with the message
  `FOREIGN KEY constraint failed`, and `kind()` returns `Other`. The db crate maps it to a
  foreign-key violation itself (VERIFIED (test), `tests/migrator.rs`).
- MySQL `found_rows` defaults to true (VERIFIED local).
- SQLite defaults are `foreign_keys=ON` and a 5 s busy timeout. WAL is not set (VERIFIED local).
- SQLite accepts `$N` placeholders (VERIFIED local).
- `chrono::DateTime` is encoded as variable-width RFC 3339 on SQLite (`SecondsFormat::AutoSi`)
  (VERIFIED local), so we need our own fixed-width encoding.
- `begin_with` exists for custom BEGIN statements (VERIFIED local).
- `#[sqlx::test]` supports MySQL (per-test databases tracked in `_sqlx_test_databases`) and SQLite
  (files under `target/sqlx/test-dbs`). However, the pool type fixes the backend at compile time,
  and every backend reads the same `DATABASE_URL` (VERIFIED local).
- Built SQL must be `SqlSafeStr`. `AssertSqlSafe` is the bypass (VERIFIED local).

### sea-query

- Version 1.0.2, released 2026-08-12 (VERIFIED https://crates.io/api/v1/crates/sea-query).
- `sea-query-sqlx` 0.9.1 depends on `sqlx ^0.9`. Its features include `sqlx-postgres`,
  `sqlx-mysql`, `sqlx-sqlite`, `with-json`, `with-uuid` and `with-chrono` (VERIFIED
  https://docs.rs/crate/sea-query-sqlx/0.9.1/features). Built statements are executed with
  `sqlx::query_with`.
- `do_nothing()` is invalid on MySQL. `do_nothing_on(pk)` renders
  `ON DUPLICATE KEY UPDATE pk = pk` (VERIFIED
  https://docs.rs/sea-query/1.0.2/sea_query/query/struct.OnConflict.html).
- JSON operator support is uneven. The SQLite extension has `->` and `->>`
  (VERIFIED https://docs.rs/sea-query/1.0.2/sea_query/extension/sqlite/enum.SqliteBinOper.html).
  The MySQL extension has no JSON items
  (VERIFIED https://docs.rs/sea-query/1.0.2/sea_query/extension/mysql/index.html). I saw no
  portable JSON layer, so the JSON layer has to be ours.
- `Expr::cust_with_values` renumbers local `$N` placeholders into the statement's global
  sequence **on Postgres only**. The placeholder syntax of a custom fragment is the
  builder's: `$N` (numbered) on Postgres, positional `?` on MySQL and SQLite, where a `$N` is
  written into the SQL verbatim. A reused `$N` on Postgres renders the value twice, as two
  global placeholders; on MySQL reuse is impossible. A fragment with fewer values than
  placeholders panics (`values[n - 1]` indexing) (VERIFIED local,
  `sea-query-1.0.2/src/backend/query_builder.rs`, and unit tests in the db crate's
  `src/sql.rs`). So `frag` takes the dialect and `?` placeholders, checks the count and
  rewrites `?` to `$N` for Postgres (§3.1).
- sea-query's schema builder does not map types the way sqlx encodes them:
  `TimestampWithTimeZone` is `timestamp` on MySQL (whole seconds, 2038 limit) and
  `timestamp_with_timezone_text` on SQLite, and `Uuid` is `uuid_text` on SQLite, while sqlx
  binds `Uuid` as a 16-byte BLOB there (VERIFIED local,
  `sea-query-1.0.2/src/backend/{mysql,sqlite}/table.rs`). This justifies the in-house DSL.
- sea-query-sqlx's Postgres and SQLite binders `unwrap` a `u64` into `i64`, so binding a
  `u64` above `i64::MAX` panics (VERIFIED local, `sqlx_postgres.rs:55`,
  `sqlx_sqlite.rs:36`). The execution boundary converts and refuses such values first.
- Upserts render as `ON CONFLICT (k) DO UPDATE SET v = "excluded"."v"` (Postgres, SQLite)
  and `ON DUPLICATE KEY UPDATE v = VALUES(v)` (MySQL, MariaDB); both MySQL servers accept
  `VALUES()` (VERIFIED (test)).
- An ignored `do_nothing_on` insert reports 1 affected row on MySQL and MariaDB (sqlx
  connects with `CLIENT_FOUND_ROWS`) but 0 on Postgres and SQLite. An `UPDATE` that matches
  a row without changing it reports 1 everywhere (VERIFIED (test), `tests/statements.rs`).

### Alternatives

- SeaORM is an ORM over sea-query and adds nothing for a schema whose field data lives in one
  JSON column (UNVERIFIED).
- Diesel's async support (`diesel-async`) covers PG and MySQL; SQLite needs a sync wrapper, and it
  would mean rewriting everything (UNVERIFIED).
- Neither beats sea-query plus sqlx.

### MySQL

- 8.0 reached EOL on 2026-04-30; 8.4 LTS is supported until 2032-04-30 (VERIFIED
  https://endoflife.date/api/mysql.json).
- 8.4 has functional key parts and multi-valued JSON indexes. Multi-valued indexes serve
  `MEMBER OF`, `JSON_CONTAINS` and `JSON_OVERLAPS`. `->>` (and `JSON_UNQUOTE`) yields
  `utf8mb4_bin` (VERIFIED https://dev.mysql.com/doc/refman/8.4/en/create-index.html).
- DDL statements implicitly commit the current transaction (VERIFIED
  https://dev.mysql.com/doc/refman/8.4/en/implicit-commit.html).
- `GET_LOCK` is a session-level named lock: it is held across statements on the connection
  that took it, reported by `IS_USED_LOCK` as that connection's id, and refused to other
  sessions until `RELEASE_LOCK` or the session ends. Lock names are server-wide, not per
  database (VERIFIED (test) `tests/migrator.rs`, and spike on 8.4.11 and 11.4.14).
- There is no `RETURNING` on `INSERT` or `DELETE` (VERIFIED spike, 8.4.11).
- Identifiers are limited to 64 characters (PG: 63): a 65-character table name is refused
  (VERIFIED spike, 8.4.11 and MariaDB 11.4.14).
- The `JSON_TABLE` path argument must be a string literal: `CONCAT('$', '[*]')` is a syntax
  error on MySQL 8.4.11 and MariaDB 11.4.14 (VERIFIED spike). This is why the design uses a
  literal `'$[*]'` over a computed expression.
- A unique violation names the key as `for key 'table.index'`; a primary key is
  `'table.PRIMARY'` (VERIFIED spike and test, 8.4.11).
- `EXISTS (SELECT 1 FROM JSON_TABLE(<outer column>, …) …)` returns **no rows** on 8.4.11
  (the semijoin rewrite of a correlated table function); `NOT EXISTS`, `IN` and the scalar
  form `(SELECT 1 … LIMIT 1) IS NOT NULL` are right. The JSON layer uses the scalar form on
  MySQL and MariaDB (VERIFIED spike, and pinned by the entity query tests).
- A JSON `null` array element becomes SQL `NULL` in a `JSON` column of `JSON_TABLE`
  (MariaDB yields the text `null`); `COALESCE(JSON_TYPE(v), 'NULL')` covers both (VERIFIED
  spike, 8.4.11 and 11.4.14).
- `utf8mb4_bin` is a PAD SPACE collation on MySQL and MariaDB: `'a' = 'a '` is true, also
  for primary and unique keys. Byte comparisons (`CAST(x AS BINARY)`) are exact (VERIFIED
  spike). The JSON layer compares and sorts text as `BINARY`; see "Gaps" for columns.

### MariaDB

- `JSON` is an alias for `LONGTEXT COLLATE utf8mb4_bin` with an automatic `JSON_VALID` check.
  JSON values compare as strings (VERIFIED https://mariadb.com/kb/en/json-data-type/).
- `JSON_TABLE` is available from 10.6 (VERIFIED https://mariadb.com/kb/en/json_table/).
- 10.6 reached EOL on 2026-07-06. The supported LTS lines are 10.11, 11.4, 11.8 and 12.3
  (VERIFIED https://endoflife.date/api/mariadb.json).
- There are no `->` / `->>` operators and no functional indexes (`CREATE INDEX ... ((expr))`
  is a syntax error), only virtual generated columns (VERIFIED spike, 11.4.14).
- `INSERT ... RETURNING` and `DELETE ... RETURNING` exist, but `UPDATE ... RETURNING` does not
  (VERIFIED spike, 11.4.14).
- `JSON_TABLE` can reference columns of preceding tables (`FROM j, JSON_TABLE(j.f, ...)`) and
  accepts `JSON` and `LONGTEXT` column types (VERIFIED spike, 11.4.14).
- A unique violation names the key without the table: `for key 'index'`, and a primary key
  as just `'PRIMARY'`, so a MariaDB primary-key violation cannot be named after its table
  (VERIFIED spike and test, 11.4.14). The server's default collation is
  `utf8mb4_uca1400_ai_ci`; the DSL always sets `utf8mb4_bin`.

### SQLite

- `->` / `->>` and built-in JSON since 3.38. JSONB since 3.45. `json_each(X, P)` walks the
  element at path `P` and returns a primitive as a single row. `json_type` returns `'null'`,
  `'true'`, `'false'`, `'integer'`, `'real'`, `'text'`, `'array'` or `'object'` (VERIFIED
  https://www.sqlite.org/json1.html).
- The bundled SQLite is 3.54.1 (VERIFIED local, libsqlite3-sys 0.40.0).
- SQLite has a single writer. A deferred transaction that reads, then tries to write after
  another writer committed, fails with `SQLITE_BUSY` at once, without waiting for the busy
  timeout; with `BEGIN IMMEDIATE` the second writer instead waits and succeeds (VERIFIED
  (test), `tests/connection.rs`). This is why write transactions use `BEGIN IMMEDIATE`.
- DDL is transactional: a migration run that fails half way under `BEGIN IMMEDIATE` leaves
  no table, not even the ledger (VERIFIED (test), `tests/migrator.rs`).
- `json_each(X, P)` on an **object** walks its members, not the object as one value, so the
  JSON layer wraps every non-array in `json_array(…)` first, as Postgres does (VERIFIED
  (test), entity `tests/conformance.rs`).
- For a uniqueness failure on plain columns, the error message names the columns
  (`UNIQUE constraint failed: t.c1, t.c2`), not the index; the same holds for a primary key
  and for a unique index. A foreign-key failure names nothing
  (`FOREIGN KEY constraint failed`) (VERIFIED (test), `tests/errors.rs`).

### Session storage

- tower-sessions-sqlx-store 0.16.0 ships `mysql` and `sqlite` features built on sqlx 0.9
  (VERIFIED local).
- By default its MySQL store creates a separate `tower_sessions` database. Call
  `with_schema_name(<current database>)` so the session table lives in the application's (and each
  test's) database (VERIFIED local, `src/mysql_store.rs`). The http crate's
  `session::store_for(&Db)` does this, reading the database name from the pool's connect
  options, and names the table `tower_sessions` as on SQLite (VERIFIED (test), http
  `tests/sessions.rs`, all four backends).

## 3. Design

### 3.1 Storage abstraction: an enum of pools plus sea-query

**Connection type.**

- The db crate's `Db` is an enum over `PgPool`, `MySqlPool` and `SqlitePool`.
- `connect` picks the variant from the URL scheme, so one binary serves all three.
- MariaDB is the MySQL variant with a `flavor: MySqlFlavor::MariaDb` flag detected from
  `SELECT VERSION()`. `connect` refuses MySQL below 8.4, MariaDB below 10.11 and PostgreSQL
  below 15. `Db::from(PgPool)` wraps a legacy pool during the migration.
- `Tx` is the matching enum of transactions. `Db::begin_write()` uses `BEGIN IMMEDIATE` on
  SQLite and an ordinary BEGIN elsewhere.
- Connection setup:
  - **SQLite:** WAL journal mode, a 5 s busy timeout, `foreign_keys=ON`; the file is created
    if missing.
  - **MySQL:** `NAMES utf8mb4 COLLATE utf8mb4_bin`, session time zone `+00:00`,
    `READ COMMITTED` isolation (set on every new connection).
  - All of these are verified on live connections by `tests/connection.rs`.

**Executing statements.**

- Execution goes through `db.fetch_all / fetch_one / fetch_optional / execute(&impl Statement)`
  (any sea-query `SELECT`, `INSERT`, `UPDATE`, `DELETE` or `WITH`); the same methods exist on
  `Tx`. `fetch_one` returns `NotFound` when there is no row. Rows decode into any
  `FromAnyRow` type: `#[derive(FromRow)]` structs and tuples.
- Each call builds for the dialect with `build_sqlx`, then matches on the variant.
- Rows decode through `#[derive(FromRow)]` or a generic `fn from_row<R: Row>`.
- Why the alternatives lose:
  - `Any` lacks JSON, UUID and time types.
  - `<DB: Database>` generics would spread trait bounds into every service, `Module` and the app
    state.
  - Per-backend SQL files triple every statement and drift apart.

**Writing queries.**

- All statements are written with sea-query.
- Text columns use binary collation everywhere: `COLLATE "C"` on PG, `utf8mb4_bin` on MySQL and
  MariaDB, and the SQLite default.
- Ordering by title or username uses the Rust-folded mirror columns first, then the raw value.

**The JSON layer.** This is a `json` module in the db crate: a trait `JsonDialect` with three
implementations. Its operations:

- `elements(field)`: an EXISTS over the field's elements, with a scalar wrapped as one element.
  - **PG:** as today (`jsonb_array_elements` over the value, or over `jsonb_build_array(value)`
    for a scalar).
  - **MySQL and MariaDB:** `JSON_TABLE(IF(JSON_TYPE(x) = 'ARRAY', x, JSON_ARRAY(x)), '$[*]' ...)`.
  - **SQLite:** `json_each(e.fields, ?)`.
- `type_is`, `text_eq` (binary collation), `num_cmp`, `text_cmp_binary` (used for datetimes),
  `remove_keys`, `sort_key`.

As built (`corlith_db::json`, step 5): `JsonDialect` has primitives per dialect (`elements`,
`null`, `boolean`, `number`/`number_bound`, `text`/`text_bound`, `contains`, `text_order`,
`remove_key`, `has_key`, `sort_keys`) and composes a `Test` tree (`Is`, `In`, `Number`,
`Text`, `Contains`, `Present`, `Not`, `All`, `Const`) identically on top of them.
`for_backend` returns the Postgres, MySQL/MariaDB (one implementation) or SQLite layer.
Fragments compose through `frag_with(dialect, "…?…", exprs)`, the expression-taking form of
`frag` (one custom-expression site remains). Per dialect:

- **Elements:** PG `jsonb_array_elements(CASE … jsonb_build_array(…) END)`; MySQL/MariaDB
  `(SELECT 1 FROM JSON_TABLE(IF(…, …, JSON_ARRAY(…)), '$[*]' COLUMNS (v JSON PATH '$')) AS
  el WHERE … LIMIT 1) IS NOT NULL`; SQLite `json_each(CASE … ELSE json_array(x -> ?) END)`.
- **Numbers:** PG `numeric`; MySQL/MariaDB `CAST(JSON_UNQUOTE(v) AS DECIMAL(65,30))`;
  SQLite the native value (integer or double). Bounds are bound as text (PG, MySQL) or as
  `i64`/`f64` (SQLite).
- **Text:** PG `#>> '{}'` with `COLLATE "C"`; MySQL/MariaDB `CAST(JSON_UNQUOTE(v) AS
  BINARY)`; SQLite the value. Substring search: `strpos` / `INSTR` / `instr`.

JSON paths and field values:

- The JSON path is built in Rust from an `Identifier` and is always bound, never spliced.
- Where a fragment needs the path more than once, it binds the value again each time instead of
  reusing a placeholder.
- `Eq` and `In` are rendered per JSON type, because the Rust value is known: for a string,
  `type = string AND text = ?`, and so on. This avoids MariaDB's string comparison of JSON.
- `Eq` against an object or array value is a validation error on every backend (as built:
  also `Ne` and any such member of `In`).
- `Contains` matches against the folded search mirror (§3.4).

**One trust boundary.**

- The db crate's `exec` module is the only `AssertSqlSafe` site (one call, in
  `exec::trusted`). It wraps only sea-query output and DDL rendered by the schema DSL from
  validated names.
- Custom fragments go only through `frag(dialect, &'static str, values)` over
  `cust_with_values`, so only static text reaches the SQL string. The fragment uses one `?`
  per value on every dialect; `frag` rewrites them to `$1..$n` for Postgres (see §2), and
  refuses a count mismatch, `?` inside quotes, `??`, comments and `;`.
- Bound `Timestamp`s travel as UTC datetimes; for SQLite the boundary rewrites every zoned
  datetime value into the fixed-width text.
- Enforced inside the db crate by `tests/trust_boundary.rs` and by the crate's own
  `clippy.toml` (`disallowed-types` for `AssertSqlSafe`, `disallowed-methods` for
  `Expr::cust*`). A workspace-wide ban on `AssertSqlSafe`, `Expr::cust*` and `sqlx::query*`
  outside the db crate needs a root `clippy.toml` and can only land in step 9, once no
  other crate calls sqlx directly.

**Sessions.** One session store that runs its statements through `Db`, in the table that
`PostgresStore`, `MySqlStore` or `SqliteStore` creates with its own migration at startup.

### 3.2 Migrations

**Format.** A small in-house DSL in the db crate:

- `Table`, `Column`, `Index` and `Unique`.
- Logical types: `Uuid`, `Text { max }`, `Bool`, `Int`, `BigInt`, `Json`, `Timestamp`.
- Foreign keys and `CHECK`.
- It enforces names of at most 63 characters and a bounded `Text` for indexed columns.

sea-query's schema builder is rejected because its type mapping does not match sqlx's encodings
(see §2) and we need exact control over storage types.

As built (`schema` module): `Type::{Uuid, Text { max }, Bool, Int, BigInt, Json, Timestamp}`,
literal `ColumnDefault`s (no time defaults), `Unique`, `ForeignKey` with `OnDelete`,
`Check` (static expression; it is not quoted, so avoid reserved words such as MySQL's
`rank`), `Index` (optionally unique), and the steps `CreateTable`, `DropTable`,
`AddColumn`, `CreateIndex`, `DropIndex` and `Raw`. Every step renders to exactly one
statement. Primary keys are named `<table>_pkey`. MySQL tables are `ENGINE=InnoDB` with
`utf8mb4_bin`; SQLite columns get `CHECK`s (text length, `json_valid`, UUID and timestamp
width) so all backends reject the same values. Validation covers the whole migration list
before anything runs: names, unique names across the schema, key columns bounded and at most
3072 bytes (the InnoDB key limit), `NOT NULL` primary keys, defaults that fit, added
`NOT NULL` columns with a default, and foreign keys that reference a primary key or unique
constraint column for column with the same types.

**Escape hatch.**

- `Step::Raw { postgres, mysql, sqlite }`. All three fields are required at compile time, so no
  dialect can be forgotten. Each field is one statement (`Sql::Run`) so MySQL progress
  stays exact.
- A field may be an explicit `Skip`, as for the GIN index on PG-only `entities.fields`.

**Rewrite the existing migrations.** Nothing is released, so replace all three `.sql` files with
DSL `0001`s:

- **Entity crate:** `config`, `kv`, `entities` (with the `fields_search` mirror) and
  `entity_revisions`.
- **Auth crate:** users with folded columns, roles, grants, and `login_attempts` with a UUID key.
- Existing development databases must be dropped. Say so in the changelog.

**Locking and atomicity.**

- **Ledger:** `migration_steps (provider, name, step, seq, applied_at)`, one row per step,
  created by the DSL itself. While the legacy Postgres migrator still exists, its
  `schema_migrations` ledger is separate and both share the advisory-lock key, so they can
  run against one database.
- **PG:** unchanged. One transaction around the whole run, under `pg_advisory_xact_lock`.
- **SQLite:** `BEGIN IMMEDIATE` around the whole run (retried while busy, up to 60 s). The
  run is atomic: DDL is transactional (see §2).
- **MySQL / MariaDB (DECIDED: resumable, non-atomic runs):**
  - Take `GET_LOCK(CONCAT('corlith_migrate_', MD5(DATABASE())), 60)` on one dedicated
    connection (detached from the pool, so a dropped future closes it and frees the lock)
    and release it with `RELEASE_LOCK`. Lock names are server-wide, so the name includes
    the database: two databases on one server migrate independently.
  - Each step runs in its own `BEGIN … COMMIT` with its ledger row. A DML step and its row
    commit together; a DDL step commits implicitly before its row. (As built, step 9: an
    intent row in `migration_intents`, written in the step's transaction, survives only
    when a DDL step started and was not recorded. The next run checks the schema for that
    step's effect — table, column or index present, or gone for a drop; MySQL 8 and
    MariaDB 10.6+ DDL is atomic — and records it instead of repeating it, or runs it when
    absent. An interrupted `Raw` step cannot be checked: the run stops with an error naming
    it and saying what to verify. Pinned by `tests/migrator.rs`,
    `mysql_recovers_a_ddl_step_interrupted_before_its_ledger_row`.)
  - The ledger records `(provider, name, step)` after each step.
  - A failed run leaves the completed steps recorded, and the next run resumes at the first
    unrecorded step.
  - The existing test asserting a whole-run rollback becomes per backend: rollback on PG and
    SQLite, resumability on MySQL and MariaDB.

### 3.3 Error mapping

- Map `db.kind()`:
  - `UniqueViolation` and `ForeignKeyViolation` become `Error::Conflict`.
  - `RowNotFound` becomes `NotFound`.
  - Anything else becomes `Storage`.
- Constraint name, per backend:
  - **PG:** `constraint()`.
  - **MySQL / MariaDB:** parse the last `for key '…'` from the message (`table.name` on
    MySQL, `name` on MariaDB), and `CONSTRAINT `name`` for foreign keys. MySQL's `PRIMARY`
    becomes `<table>_pkey`; MariaDB's bare `PRIMARY` can only become `primary key`.
  - **SQLite:** parse `UNIQUE constraint failed: t.c1, t.c2` and resolve it through a registry of
    `(table, columns) → name` built from the DSL (primary keys, unique constraints and unique
    indexes), filled on every `Db::migrate` call. Foreign-key failures are unnamed
    (`constraint`).
- This keeps the names that the auth crate's `map_unique` relies on stable: `users_username_key`,
  `users_email_key`, and `roles_pkey` (renamed `roles_name_key`). The rename is required, not
  cosmetic: a primary-key name cannot be recovered on MariaDB. As built, `roles` has no
  primary key, only the `roles_name_key` unique constraint, which the foreign keys
  reference. Services read the name back from the mapped error with
  `corlith_db::unique_violation(&Error)`. Concurrent duplicate inserts map to the same
  field errors on all four backends (VERIFIED (test), auth `tests/users.rs`).
- Deadlocks and lock waits (MySQL 1213 and 1205, PG 40P01) and `SQLITE_BUSY` become `Storage`.

### 3.4 Semantics that must be identical, pinned by a shared conformance test file

The conformance file runs on all three backends.

- **NULL ordering:** NULLS LAST always, emulated with an `x IS NULL` sort key on MySQL and
  MariaDB. (As built, on every backend: a field sorts by `rank IS NULL`, then rank, number
  and text; the column sorts have no NULLs.)
- **Sorting by a field:** rank by JSON type, then number, then text in binary order. This is a
  deliberate change from jsonb ordering. As built: boolean (false before true), number,
  string, array, object; missing and `null` last in both directions; title sorts by
  `title_folded`, then `title`, in byte order.
- **Case-insensitive text (DECIDED: keep the Rust-folded mirror):**
  - `username`, `email` and `title` have folded columns, filled with Rust `to_lowercase`.
  - Entities have a `fields_search` mirror column holding the same JSON with string values
    folded in Rust.
  - `title_contains` and `Condition::Contains` use `instr` / `strpos` over the folded text with
    a folded needle, so there is no LIKE escaping and full Unicode case folding on every
    backend.
  - Equality comparisons are case-sensitive.
  - Cost: roughly double the storage for text field values.
- **Datetimes:**
  - Field values are canonical fixed-width UTC text, compared bytewise.
  - Column timestamps use a `Timestamp` newtype in the db crate, encoded fixed-width on SQLite
    (`YYYY-MM-DDTHH:MM:SS.ffffffZ`, 27 bytes) and truncated to microseconds, limited to the
    years 1000–9999 (MySQL's `DATETIME` range).
- **Numbers:** integers are exact within i64. Decimals compare as IEEE doubles on MySQL, MariaDB
  and SQLite (exact on PG). Tests use values exactly representable as doubles. As built,
  MySQL and MariaDB compare as `DECIMAL(65,30)` instead (exact within ±10³⁵ and 30 decimal
  places); only SQLite uses doubles for non-integers.
- **Multi-valued fields:** any-match; an absent field counts as JSON null; `Ne` and `IsNull` are
  the negations of `Eq` and `IsNotNull`. The existing query tests already pin this.
- **Isolation:**
  - MySQL sessions run at READ COMMITTED to match PG.
  - Optimistic concurrency stays `UPDATE ... WHERE revision_id = ?`, checked through
    `rows_affected`.
  - This is safe on all backends because the revision id always changes, so changed rows equal
    matched rows.

### 3.5 Feature gaps and supported versions

**Supported:**

- PostgreSQL ≥ 15 (PG 14 reached EOL on 2026-11-12, VERIFIED
  https://endoflife.date/api/postgresql.json).
- MySQL ≥ 8.4.
- MariaDB ≥ 10.11.
- SQLite through the bundled 3.54 only.

**Refused:**

- MySQL 8.0 or older.
- MariaDB below 10.11.
- The `sqlite-unbundled` feature (the system SQLite).
- In-memory SQLite in production.
- Untested MySQL-compatible services (TiDB, PlanetScale and the like).

**Gaps we could not close:**

- JSON field conditions are not indexed on MySQL, MariaDB and SQLite. They scan within
  `(entity_type, subtype)`. Only PG has a GIN index. MySQL multi-valued indexes would need DDL per
  field and are left for later.
- Migration runs are not atomic on MySQL and MariaDB (DECIDED, §3.2).
- Decimal comparison precision differs (§3.4): on MySQL and MariaDB a value below 10⁻³⁰
  rounds to 0 and values beyond 10³⁵ clamp to the largest `DECIMAL`, so `1e-31 > 0` and
  `1e300 > 1e299` are false there and true on Postgres and SQLite (pinned by entity
  `tests/conformance.rs`, `decimal_precision_differs_as_documented`).
- (Closed in step 9.) Text columns on MySQL and MariaDB used the PAD SPACE `utf8mb4_bin`,
  so `'a' = 'a '` there. The DSL now renders a binary NO PAD collation:
  `utf8mb4_0900_bin` on MySQL and `utf8mb4_nopad_bin` on MariaDB (MariaDB 11.4 also knows
  `utf8mb4_0900_bin` as an alias, 10.11 does not — VERIFIED spike on 10.11.20 and 11.4.14),
  so the rendering depends on the backend, not only the dialect (`schema::render_for`).
  Pinned on all four backends by `tests/migrator.rs`,
  `trailing_spaces_are_significant_on_every_backend`; usernames additionally refuse spaces.

## 4. Test infrastructure and CI

- **Test attribute:** the `corlith-db-macros` proc-macro crate provides
  `#[corlith_db::test] async fn name(db: Db)` (re-exported by the db crate). Swapping the
  existing `#[sqlx::test(migrations = false)]` sites for it is mechanical; tests take a `Db`
  instead of a `PgPool`. The attribute:
  - reads `TEST_DATABASE_URL` (falling back to `DATABASE_URL`), whose scheme selects the
    backend; `sqlite:` selects SQLite;
  - creates a uniquely named database `corlith_test_<uuid>` (PG, MySQL, MariaDB; the URL's
    user must be allowed to create databases) or a file in a temporary directory (SQLite);
  - drops it when the test finishes, also when it panics, then re-raises the panic.
- **One suite run per backend.** The suite runs once for each backend, selected by environment.
  It is not parameterized per test, because:
  - it compiles once;
  - test names stay stable;
  - failures are labelled by CI job;
  - local runs need only one server.
- **compose.yaml:** services `mysql` (`mysql:8.4`, `127.0.0.1:33069`) and `mariadb`
  (`mariadb:11.4`, `127.0.0.1:33079`), root password `corlith`, data on tmpfs (throwaway test
  servers). SQLite needs no service.
- **CI (DECIDED: MariaDB is a separate required target alongside MySQL):**
  - Four test targets: Postgres, MySQL, MariaDB and SQLite.
  - `cargo xtask test-db [postgres|mysql|mariadb|sqlite]` starts the needed services and runs
    the db crate's suite with the matching `TEST_DATABASE_URL`; without an argument it runs
    all four in turn, compiled once. In `.github/workflows/ci.yml` the `db` job runs it once
    per backend (a matrix), so each failure is labelled by job; the `ci` job's
    `cargo xtask ci` still runs every suite on Postgres.
  - Expect the test phase to take about 4× as long. MySQL and MariaDB per-test DDL is the slowest
    part.

## 5. Work breakdown

Each step leaves the workspace green. Until step 9, `Db` wraps the existing `PgPool`
(`Db::from(pool)`), and the legacy Postgres API (`Pool`, `connect`, `migrate`, `Migration`)
stays beside the new one.

Status: steps 1–3 are done (db crate, `corlith-db-macros`, compose services, `xtask test-db`
and the CI `db` matrix job). Steps 4 and 5 are done: the entity crate runs on `Db` with the
DSL schema `corlith_entity::SCHEMA` (`MIGRATIONS` stays, as its Postgres rendering, for the
legacy runner until step 8), the JSON layer is `corlith_db::json`, and the entity suite,
with `tests/conformance.rs`, is part of `xtask test-db` on all four targets. Steps 6 and 7 are done: the auth suite and the http session
test run on all four backends in `xtask test-db`. Until step 8, the auth crate also exports
`MIGRATIONS`, its DSL schema rendered for Postgres, for the legacy migrator. A unit test
keeps the two identical.

| # | Size | Crate(s) | Change | Proven by |
|---|---|---|---|---|
| 1 | M | db | `Db` / `Tx` enums; `connect` per URL scheme (SQLite WAL, busy timeout, foreign keys; MySQL READ COMMITTED, utf8mb4, `+00:00`); the `exec` trust boundary; `frag`; `Timestamp`; error mapping by `kind()` | Error-mapping tests on PG |
| 2 | M | db | Schema DSL with three renderers; per-dialect migrator (locks, step ledger); constraint-name registry | DDL snapshot tests per dialect; the db crate's migration tests |
| 3 | S | new test-macro crate, `compose.yaml`, CI | `#[db::test]` harness; MySQL and MariaDB services; four-target CI for the db crate's tests only | db crate suite green on all four targets |
| 4 | M | entity | DSL migrations (including `fields_search`); config, kv, subtype and service on `Db` via sea-query; generic row decoding | Ported entity tests |
| 5 | L | entity, db | `json` dialect layer; rewrite `src/query.rs` | Entity query tests plus the new conformance file |
| 6 | M | auth | DSL migration with folded columns and UUID `login_attempts`; statements on sea-query; throttle cutoff computed in Rust | Ported auth tests |
| 7 | S | http | Session store enum; MySQL store pointed at the current database | Parameterized session test |
| 8 ✓ | M | kernel, admin, cli | Builder and test constructor take `Db`; replace the remaining `#[sqlx::test]` sites; generic health check | Ported kernel, admin and cli suites |
| 9 ✓ | S | all, docs | Make `Pool` an alias of `Db`; remove Postgres-only paths and defaults; enable the four-target matrix for every crate; update `docs/ARCHITECTURE.md` "Databases" | Full suite green on all four targets |

Ordering and parallelism:

- Steps 1 → 2 → 3 run in sequence.
- Steps 4, 6 and 7 can then run in parallel; they touch disjoint crates.
- Step 5 follows step 4 (shared `src/entity.rs`).
- Step 8 follows steps 4–7.
- Step 9 comes last.

### Steps 8 and 9 as built

- `App`, `AppBuilder` (`.db(Db)`, `AppBuilder::testing(Db)`) and the CLI take a `Db`; modules
  return `schema::Migration`s applied by `Db::apply`; the kernel's own schema
  (`plugin_state`, `governance_lock`) is DSL; sessions use `session::store_for(&db)`; the
  health check is `Db::ping`. The legacy `Pool` / `connect` / `migrate` / `Migration` API,
  `PgEntityStorage` and the `MIGRATIONS` exports are gone; `Db` is opaque (no public
  variants; `Db::sqlx_pool` for sqlx-based libraries only) and every `#[sqlx::test]` is a
  `#[corlith_db::test]`.
- **No SQL outside the db crate**: the root `clippy.toml` bans `sqlx::query*`,
  `sqlx::raw_sql`, `AssertSqlSafe` and `Expr::cust*` (the db crate keeps its own
  configuration), and `tests/trust_boundary.rs` checks every crate's sources.
- **`Scope`** (`src/scope.rs`): one transaction shared by any number of `Db`-based services.
  A transaction begun on a scoped handle is a savepoint; on Postgres a statement run
  directly on the handle gets its own savepoint, so a failed statement does not abort the
  whole transaction (as on the other backends). Pinned by `tests/scope.rs`, including a
  pool of one connection.
- **Governance** (kernel): the Postgres advisory lock is replaced by updating the single
  `governance_lock` row inside a `Scope` (`Scope::begin` is `BEGIN IMMEDIATE`, retried for
  up to 60 s, on SQLite). Every read and write of an administration change goes through
  the lock's services, so a change needs exactly one connection and commits as a whole.
  The subtype rename moves grants, subtype and entities in the same way, in one
  transaction (its journal and startup recovery are gone).
- **Test harness**: databases are named `corlith_test_<unix seconds>_<uuid>`; the first test
  of every process drops leftovers over an hour old (and old-style names) that nobody is
  connected to, and SQLite directories over an hour old. Test bodies need not be `Send`.
- **Settings**: `database.connect_timeout_secs` (default 10) bounds connecting; production
  refuses in-memory SQLite; the default URL is `sqlite://storage/corlith.db`.
- **CI**: `cargo xtask test-db [backend]` runs every crate's database tests (the workspace
  minus the crates without any) per backend; `cargo xtask e2e --db sqlite` runs the browser
  suite against the single-container SQLite image (`compose.e2e.sqlite.yaml`).

Semantics that differ per backend and are kept on purpose: migration runs are atomic on
Postgres and SQLite and resumable per step on MySQL/MariaDB (§3.2); decimal comparison
precision (§3.5); SQLite serializes writers (a governance change holds the write lock for
its duration, so a concurrent write elsewhere waits up to the 5 s busy timeout).

## 6. Risks

- MariaDB's `JSON_TABLE` may not support lateral references to `e.fields`, or a `JSON` column
  type. If not, the MariaDB element expansion needs another shape. Spike this before starting
  step 5. (Resolved: it does; it was MySQL whose correlated `EXISTS` misbehaves, §2.)
- SQLite write contention under concurrent web requests. `BEGIN IMMEDIATE` and the busy timeout
  make writes serial; heavy write loads belong on Postgres.
- Parsing constraint names out of MySQL and SQLite error messages is brittle. Pin it with tests
  for every unique constraint that surfaces as a field error.
- Custom fragments are dialect-specific text: write them with `frag(dialect, …)` and `?`
  placeholders, and bind a value again where it is needed twice (§2).
- An insert-ignore reports different affected-row counts on MySQL/MariaDB and on
  Postgres/SQLite (§2). Code that reports "added or not" from it (e.g. a role grant) must
  read the row back instead.
- The `fields_search` mirror must be written in the same statement as `fields`; any path that
  writes `fields` without it (including the field-strip in `subtype.rs`) corrupts `Contains`.
  The conformance tests must cover a strip followed by a `Contains`.

## 7. Decisions

1. **DECIDED:** accept resumable, non-atomic migration runs on MySQL and MariaDB (§3.2).
2. **DECIDED:** keep the Rust-folded `fields_search` mirror column for case-insensitive
   `Contains` (§3.4).
3. **DECIDED:** MariaDB is a separate required CI target alongside MySQL (§4).

## 8. Open verification items

Spike these before or at the start of the step named. Resolved items are kept with their
outcome.

| Claim to verify | Step | Outcome |
|---|---|---|
| sea-query's schema builder does not map `Uuid` and timestamps to the storage types sqlx encodes (justifies the in-house DSL) | 2 | Confirmed (§2) |
| MySQL `GET_LOCK` is session-scoped and survives across statements on one dedicated connection | 2 | Confirmed; names are server-wide, so the lock name includes the database (§3.2) |
| MySQL has no `RETURNING`; identifiers are limited to 64 characters (PG 63) | 2, 4, 6 | Confirmed |
| SQLite DDL is transactional, so a whole migration run rolls back atomically under `BEGIN IMMEDIATE` | 2 | Confirmed |
| For a uniqueness failure on plain columns, SQLite's error message names the columns (`UNIQUE constraint failed: t.c1, t.c2`) | 1, 2 | Confirmed, also for primary keys and unique indexes |
| A deferred SQLite transaction that reads then writes can fail with `SQLITE_BUSY` regardless of busy timeout | 1 | Confirmed: it fails at once after another writer commits |
| How `Expr::cust_with_values` renders a reused `$N` for MySQL | 5 | Refuted premise: `$N` is Postgres-only; MySQL/SQLite use positional `?` and print `$N` verbatim. `frag` takes `?` and the dialect (§2, §3.1) |
| MySQL `JSON_TABLE` requires a literal path argument | 5 | Confirmed (MySQL and MariaDB) |
| MariaDB `JSON_TABLE` supports lateral references to preceding tables and a `JSON` column type | 5 | Confirmed |
| MariaDB has no `->` / `->>` operators and no functional indexes | 5 | Confirmed |
| A correlated `JSON_TABLE` works inside `EXISTS` on MySQL and MariaDB | 5 | Refuted for MySQL 8.4.11 (no rows); the scalar `(SELECT 1 … LIMIT 1) IS NOT NULL` form is used (§2) |
| `utf8mb4_bin` compares bytes exactly on MySQL/MariaDB | 5 | Refuted: PAD SPACE ignores trailing spaces; `CAST(… AS BINARY)` is exact (§2, §3.5) |
| MariaDB supports `RETURNING` on INSERT/DELETE but not UPDATE (irrelevant if `RETURNING` is removed everywhere, as designed) | 4, 6 | Confirmed |
| PostgreSQL 14 reaches EOL in November 2026 (sets the PG ≥ 15 floor) | 9 | Confirmed: 2026-11-12 (VERIFIED https://endoflife.date/api/postgresql.json); `connect` refuses PG < 15 |
| SeaORM offers nothing over sea-query here; `diesel-async` lacks native async SQLite | none (background only) | Not checked |
