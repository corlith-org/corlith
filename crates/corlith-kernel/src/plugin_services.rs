//! What the services plugins use (interface 0.3) share: the module that owns their tables and
//! periodic work, and what happens to everything they keep when a plugin is uninstalled.
//!
//! The services themselves: [`crate::plugin_records`], [`crate::plugin_mail_jobs`] and
//! [`crate::plugin_data`].

use std::time::Duration;

use corlith_core::{Identifier, Result};
use corlith_db::Db;
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_jobs::{Every, Job, JobError};
use corlith_plugin::services::ServiceError;
use serde::{Deserialize, Serialize};

use crate::context::AppContext;
use crate::module::{Module, Registrar};
use crate::routes::Routes;

/// The module's name (reserved).
pub const PLUGIN_SERVICES_MODULE: &str = "plugin_services";

pub(crate) const RECORDS: &str = "plugin_records";
pub(crate) const RECORD_INDEX: &str = "plugin_record_index";
pub(crate) const RECORD_WORDS: &str = "plugin_record_words";
pub(crate) const RECORD_STORES: &str = "plugin_record_stores";
pub(crate) const RECORD_COLLECTIONS: &str = "plugin_record_collections";

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// Plugin ids, collection and field names: identifiers of at most 64 characters.
const NAME: Type = text(64);
const RECORD_ID: Type = text(corlith_plugin::records::MAX_RECORD_ID_BYTES as u32);

/// One row per plugin that ever stored a record, locked by each of its writes: its writes run
/// one after another, so versions, quotas, unique values and increments need no other lock.
const STORES_TABLE: Table = Table::new(RECORD_STORES)
    .columns(&[
        Column::new("plugin", NAME),
        // The version the last write got; versions are never used twice.
        Column::new("writes", Type::BigInt),
        Column::new("records", Type::BigInt),
        Column::new("bytes", Type::BigInt),
    ])
    .primary_key(&["plugin"]);

/// The declaration each collection's index rows were made with.
const COLLECTIONS_TABLE: Table = Table::new(RECORD_COLLECTIONS)
    .columns(&[
        Column::new("plugin", NAME),
        Column::new("collection", NAME),
        Column::new("declaration", Type::Json),
    ])
    .primary_key(&["plugin", "collection"]);

const RECORDS_TABLE: Table = Table::new(RECORDS)
    .columns(&[
        Column::new("plugin", NAME),
        Column::new("collection", NAME),
        Column::new("id", RECORD_ID),
        Column::new("version", Type::BigInt),
        // JSON as text: read back exactly as written, on every backend.
        Column::new("value", Type::Text { max: None }),
        Column::new("bytes", Type::BigInt),
        // Whether `file_references` holds rows for it.
        Column::new("names_files", Type::Bool),
        Column::new("written_at", Type::Timestamp),
    ])
    .primary_key(&["plugin", "collection", "id"]);

/// The declared fields of each record that has a value for them.
const INDEX_TABLE: Table = Table::new(RECORD_INDEX)
    .columns(&[
        Column::new("plugin", NAME),
        Column::new("collection", NAME),
        Column::new("field", NAME),
        Column::new("id", RECORD_ID),
        // The value as text whose byte order is the order of the values.
        Column::new(
            "sort_key",
            text(corlith_plugin::records::MAX_INDEXED_TEXT_BYTES as u32),
        ),
        // For sums: an integer's value, any other number as decimal text.
        Column::new("whole", Type::BigInt).nullable(),
        Column::new("fraction", text(32)).nullable(),
    ])
    .primary_key(&["plugin", "collection", "field", "id"]);

const RECORDS_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0001_records",
    &[
        Step::CreateTable(STORES_TABLE),
        Step::CreateTable(COLLECTIONS_TABLE),
        Step::CreateTable(RECORDS_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_records_written_idx",
            RECORDS,
            &["plugin", "collection", "written_at"],
        )),
        Step::CreateTable(INDEX_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_record_index_sort_idx",
            RECORD_INDEX,
            &["plugin", "collection", "field", "sort_key", "id"],
        )),
        // A record's own index rows, replaced with each write of it.
        Step::CreateIndex(Index::new(
            "plugin_record_index_record_idx",
            RECORD_INDEX,
            &["plugin", "collection", "id"],
        )),
    ],
);

/// The words of each record's `searchable` fields, each once.
const WORDS_TABLE: Table = Table::new(RECORD_WORDS)
    .columns(&[
        Column::new("plugin", NAME),
        Column::new("collection", NAME),
        // In lower case, which has at most one character more for one of two bytes.
        Column::new(
            "word",
            text(corlith_plugin::records::MAX_INDEXED_TEXT_BYTES as u32),
        ),
        Column::new("id", RECORD_ID),
    ])
    .primary_key(&["plugin", "collection", "word", "id"]);

const WORDS_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0004_record_words",
    &[
        Step::CreateTable(WORDS_TABLE),
        // A record's own words, replaced with each write of it.
        Step::CreateIndex(Index::new(
            "plugin_record_words_record_idx",
            RECORD_WORDS,
            &["plugin", "collection", "id"],
        )),
    ],
);

/// How far each plugin's records were read for the files they name ([`crate::file_uses`]): the last
/// write read, and what it was read with. Gone with the plugin's row, as its count of writes is.
const NAMES_READ_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0015_names_read",
    &[
        Step::AddColumn {
            table: RECORD_STORES,
            column: Column::new("names_read", Type::BigInt).nullable(),
        },
        Step::AddColumn {
            table: RECORD_STORES,
            column: Column::new("names_read_with", text(80)).nullable(),
        },
        Step::CreateIndex(Index::new(
            "plugin_records_version_idx",
            RECORDS,
            &["plugin", "version"],
        )),
    ],
);

/// Which row of a plugin this is, given at random by the first reading for the files its records name:
/// a plugin removed and installed again has another row, whose count of writes begins anew. Nothing
/// else sets it, so it is empty in a row from before this or one an earlier release makes.
const STORE_LIFE_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0016_store_life",
    &[Step::AddColumn {
        table: RECORD_STORES,
        column: Column::new("life", Type::Uuid).nullable(),
    }],
);

/// The module's schema.
pub const MIGRATIONS: &[Migration] = &[
    RECORDS_MIGRATION,
    crate::plugin_mail::MIGRATION,
    crate::plugin_media::MIGRATION,
    WORDS_MIGRATION,
    crate::plugin_visitors::schema::MIGRATION,
    crate::plugin_mail::JOBS_MIGRATION,
    crate::plugin_visits::MIGRATION,
    crate::plugin_visitors::schema::HOLDERS_MIGRATION,
    crate::plugin_content::MIGRATION,
    crate::plugin_outside::MIGRATION,
    crate::plugin_outside::senders::MIGRATION,
    crate::browse::MIGRATION,
    NAMES_READ_MIGRATION,
    STORE_LIFE_MIGRATION,
    crate::plugin_visitors::schema::LINKS_MIGRATION,
    crate::plugin_visitors::schema::RULES_MIGRATION,
];

/// Delete plugins' records past their collection's `retain_days`, and the messages whose keys
/// and addresses are no longer remembered.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PruneRecords {}

impl Job for PruneRecords {
    const TYPE: &'static str = "plugin_services.prune_records";
}

/// Publish and take back the items whose time, set by a package, has come.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunContentDates {}

impl Job for RunContentDates {
    const TYPE: &'static str = "plugin_services.content_dates";
}

/// Tell packages what became of their messages.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TellMailResults {}

impl Job for TellMailResults {
    const TYPE: &'static str = "plugin_services.mail_results";
}

/// Check links in published content.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CheckLinks {}

impl Job for CheckLinks {
    const TYPE: &'static str = "plugin_services.links";
}

/// Look once a day for new versions of plugins, where an administrator wanted that
/// ([`crate::browse`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookForUpdates {}

impl Job for LookForUpdates {
    const TYPE: &'static str = "plugin_services.look_for_updates";
}

/// Delete what plugins' services need no more: [`PruneRecords`], every hour.
pub async fn prune(app: &AppContext) -> Result<()> {
    crate::plugin_records::prune(app).await?;
    crate::plugin_mail::prune(app).await?;
    crate::plugin_visitors::prune(app).await?;
    crate::plugin_content::order::prune(app).await?;
    crate::plugin_outside::mail::prune(app).await?;
    crate::plugin_outside::connections::prune(app).await?;
    crate::plugin_outside::senders::prune(app).await?;
    crate::plugin_content::preview::prune(app).await?;
    Ok(())
}

/// The module.
#[derive(Debug, Clone, Copy, Default)]
pub struct PluginServicesModule;

impl Module for PluginServicesModule {
    fn name(&self) -> &'static str {
        PLUGIN_SERVICES_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM, crate::jobs::JOBS_MODULE]
    }

    fn migrations(&self) -> &'static [Migration] {
        MIGRATIONS
    }

    fn routes(&self) -> Routes {
        use crate::plugin_visitors::{gate, grants};
        Routes::new()
            .get(grants::ROUTE, grants::serve)
            .get(gate::PASS_ROUTE, gate::ask)
            .post(gate::PASS_ROUTE, gate::check)
            .no_store(gate::PASS_ROUTE)
            .get(gate::LINK_ROUTE, gate::follow)
            .no_store(gate::LINK_ROUTE)
            .post(
                crate::plugin_events::MEASURED,
                crate::plugin_events::measured,
            )
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<PruneRecords, _, _>(|_job, _context, app: AppContext| async move {
            prune(&app).await?;
            Ok::<_, JobError>(())
        });
        if let Ok(hourly) = Every::interval(Duration::from_secs(3600)) {
            registrar.schedule(PruneRecords::TYPE, hourly, PruneRecords::default());
        }
        registrar.job::<RunContentDates, _, _>(|_job, _context, app: AppContext| async move {
            crate::plugin_content::dates::run_due(&app).await?;
            Ok::<_, JobError>(())
        });
        if let Ok(minute) = Every::interval(Duration::from_secs(60)) {
            registrar.schedule(RunContentDates::TYPE, minute, RunContentDates::default());
        }
        registrar.job::<TellMailResults, _, _>(|_job, _context, app: AppContext| async move {
            crate::plugin_outside::mail::tell_results(&app).await?;
            Ok::<_, JobError>(())
        });
        if let Ok(minute) = Every::interval(Duration::from_secs(60)) {
            registrar.schedule(TellMailResults::TYPE, minute, TellMailResults::default());
        }
        registrar.job::<CheckLinks, _, _>(|_job, _context, app: AppContext| async move {
            crate::plugin_outside::links::check(&app).await?;
            Ok::<_, JobError>(())
        });
        if let Ok(often) = Every::interval(Duration::from_secs(300)) {
            registrar.schedule(CheckLinks::TYPE, often, CheckLinks::default());
        }
        registrar.job::<LookForUpdates, _, _>(|_job, _context, app: AppContext| async move {
            crate::browse::look_daily(&app).await?;
            Ok::<_, JobError>(())
        });
        if let Ok(hourly) = Every::interval(Duration::from_secs(3600)) {
            registrar.schedule(LookForUpdates::TYPE, hourly, LookForUpdates::default());
        }
    }
}

/// Forget everything the services keep for `plugin`, in the transaction of its removal (`db`
/// is the gate's scope).
pub(crate) async fn forget(ctx: &AppContext, db: &Db, plugin: &Identifier) -> Result<u64> {
    // The plugin's row first, as everything that writes for it takes it first.
    let mut tx = db.begin_write().await?;
    crate::plugin_records::lock(&mut tx, plugin).await?;
    tx.commit().await?;
    let producer = ctx.jobs.package_producer(plugin)?;
    let jobs = ctx.jobs.jobs().forget_producer(db, &producer).await?;
    let kept = crate::plugin_kept::forget(ctx, db, plugin).await?;
    let messages = crate::plugin_mail::forget(db, plugin).await?;
    let media = crate::plugin_media::forget(ctx, db, plugin).await?;
    let visitors = crate::plugin_visitors::forget(db, plugin).await?;
    let records = crate::plugin_records::forget(ctx, db, plugin).await?;
    let content = crate::plugin_content::forget(db, plugin).await?;
    let outside = crate::plugin_outside::forget(db, plugin).await?;
    Ok(jobs + kept + messages + media + visitors + records + content + outside)
}

/// Why a service's transaction ended without a result: the plugin asked for something it
/// cannot have, or the database failed.
#[derive(Debug)]
pub(crate) enum Fault {
    Refused(ServiceError),
    Failed(corlith_core::Error),
}

impl From<ServiceError> for Fault {
    fn from(error: ServiceError) -> Self {
        Self::Refused(error)
    }
}

impl From<corlith_core::Error> for Fault {
    fn from(error: corlith_core::Error) -> Self {
        Self::Failed(error)
    }
}

/// Run `transaction` — which begins and commits its own, and does nothing outside it — again
/// when it loses a lock conflict, but not when it refuses.
pub(crate) async fn transact<T, F, Fut>(
    db: &Db,
    mut transaction: F,
) -> corlith_plugin::ServiceResult<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<T, Fault>>,
{
    db.retry_transient(|| {
        let attempt = transaction();
        async move {
            match attempt.await {
                Ok(done) => Ok(Ok(done)),
                Err(Fault::Refused(refused)) => Ok(Err(refused)),
                Err(Fault::Failed(error)) => Err(error),
            }
        }
    })
    .await?
}

#[cfg(test)]
mod tests {
    use corlith_db::Backend;
    use corlith_db::schema::render_for;

    use super::*;

    #[test]
    fn the_schema_renders_on_every_database() {
        for backend in [
            Backend::Sqlite,
            Backend::Postgres,
            Backend::MySql,
            Backend::MariaDb,
        ] {
            let statements = render_for(MIGRATIONS, backend).expect("valid schema");
            let steps: usize = MIGRATIONS.iter().map(|m| m.steps.len()).sum();
            assert_eq!(statements.len(), steps, "{backend:?}");
        }
    }
}
