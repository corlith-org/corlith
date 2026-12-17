# corlith-entity changelog

Nothing is released yet; this records changes that need action from users of earlier builds.

## Unreleased

- **Multi-database.** The crate runs on every backend `corlith_db::Db` supports (Postgres,
  MySQL 8.4+, MariaDB 10.11+, SQLite). Constructors (`ConfigStore::new`, `KvStore::new`,
  `KvStore::with_limits`, `EntityService::new`, `DbEntityStorage::new`) take
  `impl Into<Db>`, so a Postgres `Pool` still works. `PgEntityStorage` is now an alias of
  `DbEntityStorage`.
- **Schema rewritten (drop existing development databases).** The three SQL migrations
  (`0001_config_kv`, `0002_entities`, `0003_entity_references`) are replaced by one DSL
  migration, `entity/0001_create` (`SCHEMA`, for `Db::migrate`). `MIGRATIONS` is the same
  schema rendered for Postgres, for the legacy `corlith_db::migrate` runner. New columns:
  `entities.title_folded` and `entities.fields_search` (Rust-folded mirrors used by
  case-insensitive search), `kv.size` and the `kv_namespaces` table (quotas).
- **Query semantics** are identical on every backend (see `tests/conformance.rs`):
  `Condition::Eq`/`Ne`/`In` with an object or list is a validation error; text equality is
  exact; `Contains` and `title_contains` fold case with Rust `to_lowercase`; field sorts
  rank by JSON type, then number, then text bytes, missing values last; title sorts by the
  folded title, then the title.
- **Key/value quotas.** `KvLimits` gains `max_keys` (10 000) and `max_namespace_bytes`
  (16 MiB) per namespace, enforced under concurrent writers; `KvNamespace::usage`. Keys may
  not end with a space, and are at most `MAX_KV_KEY_BYTES` (512) bytes.
- **Load hooks** can change only an entity's presentation (title, language, fields);
  `EntityService::get_raw` / `get_many_raw` return stored entities for access decisions,
  and `EntityService::edit` updates from stored data.
- **Deletes on behalf of someone.** `EntityService::delete_with_context` passes the
  deleter's context to the `before_delete` hook of every entity removed, cascaded ones
  included (with `deleted_with` naming the cascade's root).
