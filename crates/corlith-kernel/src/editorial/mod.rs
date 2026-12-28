//! Editorial work around the content form (module `editorial`, a reserved name).
//!
//! * **Working copies** ([`working`]): the server-side autosave of an edit in progress, one
//!   per account and item (or per account and content type for an item not created yet).
//!   Held to the entry form the author edits in (fields it does not offer, hidden fields
//!   included, are never stored), checked like a save's values but never published, never
//!   shown to anyone but their author, held to the same checks as a save by their author
//!   whenever stored, restored or previewed (twelfth review C1), deleted with their account,
//!   at most [`MAX_PER_ACCOUNT`] per account (the oldest
//!   goes), pruned after [`RETENTION_DAYS`] days by a job, and compared with the item's current
//!   revision (a copy made from an older revision is reported as a conflict: restoring it is
//!   the author's explicit choice, never a silent overwrite). Writes are rate-limited per
//!   account; the admin routes are CSRF-protected like every unsafe request.
//! * **Live preview** ([`working::preview_item`]): a working copy rendered through the public
//!   page pipeline (field access, presentation, render tree, rendered text, media, layout)
//!   for its author only: the admin answers it `no-store` and `noindex`, outside the page
//!   cache, at an address that serves the requesting account's own copy only.
//! * **Scheduled publishing** ([`schedule`]): publish-at and unpublish-at per item, run by the
//!   jobs system's scheduler every minute, claimed with a compare-and-swap so each runs once
//!   across restarts and instances, and performed as the scheduling account **at execution
//!   time**: an account that is blocked, gone, no longer holds [`PUBLISHING_SCHEDULE`] or may
//!   no longer edit the item gets nothing done (the schedule is marked skipped and audited).
//!   A publish schedule publishes the revision it was set on (later revisions only if they are
//!   the scheduler's own, and never after an unpublish), and a manual unpublish cancels it.
//!   The change is an ordinary save (hooks, page cache, aliases, sitemap). Times are stored
//!   in UTC; the admin shows and takes them in the site's time zone ([`Settings`]).
//! * **Links that share a preview** ([`share`]): an item that is not public, shown to whoever
//!   has the link, for some days, until it is published or somebody withdraws the link.

pub mod schedule;
pub mod share;
pub mod working;

use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, LocalResult, NaiveDateTime, TimeZone, Utc};
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Message, Permission, Result, ValidationErrors, msg};
use corlith_db::schema::{Check, Column, Index, Migration, Step, Table, Type, Unique};
use corlith_db::sea_query::{Query, Value as SqlValue};
use corlith_db::{Db, Dialect, Timestamp, frag};
use corlith_entity::ConfigSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::jobs::{Every, Job, JobError};
use crate::module::{Module, Registrar};

/// The module's name (reserved).
pub const EDITORIAL_MODULE: &str = "editorial";
/// Schedule publishing and unpublishing of the items one may edit.
pub const PUBLISHING_SCHEDULE: &str = "publishing.schedule";
/// Set the site's time zone for schedules.
pub const PUBLISHING_ADMINISTER: &str = "publishing.administer";
/// The publishing settings document.
pub const SETTINGS_DOCUMENT: &str = "editorial.settings";
/// Audit action of a settings change.
pub const SETTINGS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::EDITORIAL_SETTINGS_UPDATE;

/// Working copies one account keeps at most (the least recently saved goes first).
pub const MAX_PER_ACCOUNT: i64 = 25;
/// Largest working copy, in bytes of JSON.
pub const MAX_WORKING_COPY_BYTES: usize = 1024 * 1024;
/// Days a working copy is kept after its last save.
pub const RETENTION_DAYS: i64 = 30;
/// Autosaves: a burst, then one per interval, per account and process.
pub const AUTOSAVE_BURST: f64 = 30.0;
pub const AUTOSAVE_INTERVAL_MS: f64 = 1_000.0;
/// Previews: a burst, then one per interval, per account and process.
pub const PREVIEW_BURST: f64 = 10.0;
pub const PREVIEW_INTERVAL_MS: f64 = 1_000.0;
/// The answer when an account saves or previews too often.
pub fn throttled() -> Message {
    msg!("kernel-editorial-throttled")
}

/// Table names.
pub const WORKING_COPIES: &str = "working_copies";
pub const SCHEDULES: &str = "publication_schedule";

const WORKING_TABLE: Table = Table::new(WORKING_COPIES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("account_id", Type::Uuid),
        Column::new("subject", Type::Text { max: Some(160) }),
        Column::new("entity_type", Type::Text { max: Some(64) }),
        Column::new("subtype", Type::Text { max: Some(64) }),
        Column::new("entity_id", Type::Uuid).nullable(),
        Column::new("base_revision", Type::Uuid).nullable(),
        Column::new("entry_form", Type::Text { max: Some(64) }),
        Column::new("data", Type::Json),
        Column::new("bytes", Type::BigInt),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new(
        "working_copies_subject_key",
        &["account_id", "subject"],
    )]);

const SCHEDULE_TABLE: Table = Table::new(SCHEDULES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("entity_id", Type::Uuid),
        Column::new("entity_type", Type::Text { max: Some(64) }),
        Column::new("action", Type::Text { max: Some(16) }),
        Column::new("run_at", Type::Timestamp),
        Column::new("scheduled_by", Type::Uuid),
        Column::new("state", Type::Text { max: Some(16) }),
        Column::new("outcome", Type::Text { max: Some(500) }).nullable(),
        Column::new("claimed_until", Type::Timestamp).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("finished_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"])
    .checks(&[
        Check::new(
            "publication_schedule_action_check",
            "action IN ('publish', 'unpublish')",
        ),
        Check::new(
            "publication_schedule_state_check",
            "state IN ('pending', 'running', 'done', 'skipped', 'failed', 'cancelled')",
        ),
    ]);

/// The module's schema.
pub const MIGRATIONS: &[Migration] = &[
    Migration::new(
        EDITORIAL_MODULE,
        "0001_create_editorial",
        &[
            Step::CreateTable(WORKING_TABLE),
            Step::CreateTable(SCHEDULE_TABLE),
            Step::CreateIndex(Index::new(
                "working_copies_updated_idx",
                WORKING_COPIES,
                &["updated_at"],
            )),
            Step::CreateIndex(Index::new(
                "working_copies_entity_idx",
                WORKING_COPIES,
                &["entity_id"],
            )),
            Step::CreateIndex(Index::new(
                "publication_schedule_due_idx",
                SCHEDULES,
                &["state", "run_at"],
            )),
            Step::CreateIndex(Index::new(
                "publication_schedule_entity_idx",
                SCHEDULES,
                &["entity_id"],
            )),
        ],
    ),
    // The revision a schedule was set on (twelfth review C6).
    Migration::new(
        EDITORIAL_MODULE,
        "0002_schedule_base_revision",
        &[Step::AddColumn {
            table: SCHEDULES,
            column: Column::new("base_revision", Type::Uuid).nullable(),
        }],
    ),
];

/// The editorial module's per-process state: its rate limits.
#[derive(Debug)]
pub struct EditorialService {
    pub(crate) autosave: crate::text::PreviewLimiter,
    pub(crate) preview: crate::text::PreviewLimiter,
    /// What the designer's canvas is filled in with, as often as an account may save.
    pub(crate) canvas: crate::text::PreviewLimiter,
    /// Addresses of shared previews that showed nothing, per client.
    pub(crate) shared_failures: corlith_api::limits::Buckets<corlith_media::ClientKey>,
}

impl Default for EditorialService {
    fn default() -> Self {
        Self {
            autosave: crate::text::PreviewLimiter::new(AUTOSAVE_BURST, AUTOSAVE_INTERVAL_MS),
            preview: crate::text::PreviewLimiter::new(PREVIEW_BURST, PREVIEW_INTERVAL_MS),
            canvas: crate::text::PreviewLimiter::new(AUTOSAVE_BURST, AUTOSAVE_INTERVAL_MS),
            shared_failures: corlith_api::limits::Buckets::per_minute(share::FAILURES_PER_MINUTE),
        }
    }
}

/// Run due schedules (every minute).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PublishDue {}

impl Job for PublishDue {
    const TYPE: &'static str = "editorial.publish_due";

    fn summary(&self) -> Value {
        json!({ "job": Self::TYPE })
    }
}

/// Delete old working copies and those of deleted items, and the shared previews' links that have
/// ended (hourly).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PruneWorkingCopies {}

impl Job for PruneWorkingCopies {
    const TYPE: &'static str = "editorial.prune_working_copies";

    fn summary(&self) -> Value {
        json!({ "job": Self::TYPE })
    }
}

/// Declares the publishing permissions, the schema, and the two jobs with their schedules.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditorialModule;

#[async_trait]
impl Module for EditorialModule {
    fn name(&self) -> &'static str {
        EDITORIAL_MODULE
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

    fn permissions(&self) -> Vec<Permission> {
        vec![
            Permission::new(
                EDITORIAL_MODULE,
                PUBLISHING_SCHEDULE,
                msg!("kernel-editorial-permission-schedule"),
            )
            .description(msg!("kernel-editorial-permission-schedule-description")),
            Permission::new(
                EDITORIAL_MODULE,
                PUBLISHING_ADMINISTER,
                msg!("kernel-editorial-permission-administer"),
            )
            .description(msg!("kernel-editorial-permission-administer-description")),
            Permission::new(
                EDITORIAL_MODULE,
                share::PUBLISHING_SHARE_PREVIEWS,
                msg!("kernel-editorial-permission-share"),
            )
            .description(msg!("kernel-editorial-permission-share-description"))
            .restricted(),
        ]
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<PublishDue, _, _>(|_, _, ctx: AppContext| async move {
            // A failure of the one keeps the other from nothing.
            let ended = share::end_left_over(&ctx).await;
            schedule::run_due(&ctx).await.map_err(JobError::from)?;
            ended.map(drop).map_err(JobError::from)
        });
        registrar.job::<PruneWorkingCopies, _, _>(|_, _, ctx: AppContext| async move {
            working::prune(&ctx).await.map_err(JobError::from)?;
            share::prune(&ctx).await.map(drop).map_err(JobError::from)
        });
        if let Ok(minutely) = Every::interval(Duration::from_secs(60)) {
            registrar.schedule(PublishDue::TYPE, minutely, PublishDue::default());
        }
        if let Ok(hourly) = Every::interval(Duration::from_secs(3600)) {
            registrar.schedule(
                PruneWorkingCopies::TYPE,
                hourly,
                PruneWorkingCopies::default(),
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// Settings: the site's time zone
// ---------------------------------------------------------------------------------------

/// The publishing settings (`editorial.settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The IANA name of the zone schedules are shown and entered in (`Europe/Berlin`).
    #[serde(default = "Settings::utc")]
    pub time_zone: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            time_zone: Self::utc(),
        }
    }
}

impl Settings {
    fn utc() -> String {
        "UTC".to_owned()
    }

    /// Problems with the settings (keyed `time_zone`).
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if chrono_tz::Tz::from_str(&self.time_zone).is_err() {
            errors.add("time_zone", msg!("kernel-editorial-bad-time-zone"));
        }
        errors
    }

    /// The zone (UTC when the stored name is not one).
    pub fn zone(&self) -> chrono_tz::Tz {
        chrono_tz::Tz::from_str(&self.time_zone).unwrap_or(chrono_tz::Tz::UTC)
    }

    /// A wall-clock time in the site's zone (`YYYY-MM-DDTHH:MM`, as an HTML `datetime-local`
    /// control sends it, seconds optional) as an instant. A time a clock change skips does
    /// not exist and is refused; one it repeats is the earlier of the two.
    pub fn parse_local(&self, text: &str) -> std::result::Result<DateTime<Utc>, Message> {
        let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M")
            .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S"))
            .map_err(|_| msg!("kernel-editorial-bad-local-time"))?;
        match self.zone().from_local_datetime(&naive) {
            LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => Ok(at.with_timezone(&Utc)),
            LocalResult::None => Err(msg!("kernel-editorial-skipped-local-time")),
        }
    }

    /// `at` as a wall-clock time in the site's zone (`YYYY-MM-DDTHH:MM`).
    pub fn local(&self, at: DateTime<Utc>) -> String {
        at.with_timezone(&self.zone())
            .format("%Y-%m-%dT%H:%M")
            .to_string()
    }
}

/// The publishing settings as stored (the defaults when none were saved, or when the stored
/// document does not parse).
pub async fn settings(ctx: &AppContext) -> Result<Settings> {
    Ok(match ctx.config.get(SETTINGS_DOCUMENT).await? {
        Some(value) => serde_json::from_value(value).unwrap_or_else(|error| {
            tracing::error!(%error, "the stored publishing settings are malformed; using UTC");
            Settings::default()
        }),
        None => Settings::default(),
    })
}

/// The zone somebody chose for the site, cached until the settings change; `None` until then:
/// pages show each reader's own, and [`settings`] answers UTC.
pub async fn chosen_zone(ctx: &AppContext) -> Result<Option<String>> {
    let read = || async {
        let stored = ctx.config.get(SETTINGS_DOCUMENT).await?;
        let settings = stored.and_then(|value| serde_json::from_value::<Settings>(value).ok());
        Ok::<_, Error>(settings.map(|settings| settings.time_zone))
    };
    // Kept as text (empty for none): a kept "nothing" would look like nothing kept.
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(SETTINGS_DOCUMENT, || async {
            let tags = vec![
                Tag::config(SETTINGS_DOCUMENT)?,
                crate::pages::authority_tag()?,
            ];
            Ok(Computed::value(read().await?.unwrap_or_default(), tags))
        })
        .await;
    match cached {
        Ok(Some(zone)) => Ok(Some(zone).filter(|zone: &String| !zone.is_empty())),
        Ok(None) => read().await,
        Err(error) => {
            tracing::warn!(%error, "the cache failed; reading the publishing settings directly");
            read().await
        }
    }
}

/// Store the publishing settings as `actor` (who needs [`PUBLISHING_ADMINISTER`]), under the
/// authority gate's lock, audited [`SETTINGS_UPDATE`].
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: Settings,
) -> Result<Settings> {
    settings.problems().into_result()?;
    let value = serde_json::to_value(&settings).map_err(Error::internal)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PUBLISHING_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(SETTINGS_DOCUMENT).await?;
    config.set(SETTINGS_DOCUMENT, &value).await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({ "before": before, "after": value }),
    )
    .await?;
    lock.release().await?;
    if let Err(error) = ctx
        .cache
        .invalidate_tags(&[Tag::config(SETTINGS_DOCUMENT)?])
        .await
    {
        tracing::warn!(%error, "the cache invalidation after a time zone change failed; it stays pending");
    }
    Ok(settings)
}

/// The schema of `editorial.settings` and `editorial.preview_links`, checked on import.
#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsSchema;

impl ConfigSchema for SettingsSchema {
    fn prefix(&self) -> &str {
        "editorial."
    }

    /// The publishing settings name no subtype (only a time zone and a number of days).
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// The publishing settings hold no text people read (only a time zone and a number of days).
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let problems = match name {
            SETTINGS_DOCUMENT => {
                serde_json::from_value(data.clone()).map(|settings: Settings| settings.problems())
            }
            share::SHARE_DOCUMENT => serde_json::from_value(data.clone())
                .map(|settings: share::ShareSettings| settings.problems()),
            _ => {
                let mut errors = ValidationErrors::new();
                errors.add("", msg!("kernel-language-unknown-document"));
                return errors;
            }
        };
        match problems {
            Ok(problems) => problems,
            Err(error) => {
                let mut errors = ValidationErrors::new();
                errors.add(
                    "",
                    msg!("kernel-editorial-not-settings", error = error.to_string()),
                );
                errors
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------------------

/// The database server's current time, in its own round trip (every instance compares due
/// times against the same clock, as the jobs system does).
pub(crate) async fn db_now(db: &Db) -> Result<DateTime<Utc>> {
    let sql = match db.dialect() {
        Dialect::Postgres => "clock_timestamp()",
        Dialect::MySql => "UTC_TIMESTAMP(6)",
        Dialect::Sqlite => "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    };
    let select = Query::select()
        .expr(frag(db.dialect(), sql, std::iter::empty::<SqlValue>())?)
        .to_owned();
    if db.dialect() == Dialect::Sqlite {
        let (text,): (String,) = db.fetch_one(&select).await?;
        DateTime::parse_from_rfc3339(&text)
            .map(|at| at.with_timezone(&Utc))
            .map_err(|_| Error::storage("the database returned an invalid time"))
    } else {
        let (at,): (Timestamp,) = db.fetch_one(&select).await?;
        Ok(at.as_datetime())
    }
}

#[cfg(test)]
mod tests {
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn schema_renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            // Two tables and four indexes, then the schedule's base revision.
            assert_eq!(render(MIGRATIONS, dialect).expect("valid").len(), 7);
        }
    }

    #[test]
    fn times_are_entered_and_shown_in_the_site_zone_and_stored_in_utc() {
        let berlin = Settings {
            time_zone: "Europe/Berlin".into(),
        };
        assert!(berlin.problems().is_empty());
        let at = berlin.parse_local("2026-07-01T12:00").expect("valid");
        assert_eq!(at.to_rfc3339(), "2026-07-01T10:00:00+00:00");
        assert_eq!(berlin.local(at), "2026-07-01T12:00");
        // Winter time.
        let at = berlin.parse_local("2026-01-15T08:30").expect("valid");
        assert_eq!(at.to_rfc3339(), "2026-01-15T07:30:00+00:00");
        // Skipped by the spring clock change.
        assert!(berlin.parse_local("2026-03-29T02:30").is_err());
        // Repeated in autumn: the earlier.
        let at = berlin.parse_local("2026-10-25T02:30").expect("valid");
        assert_eq!(at.to_rfc3339(), "2026-10-25T00:30:00+00:00");
        assert!(berlin.parse_local("tomorrow").is_err());
        assert!(
            !Settings {
                time_zone: "Mars/Olympus".into()
            }
            .problems()
            .is_empty()
        );
        assert_eq!(Settings::default().zone(), chrono_tz::Tz::UTC);
        let schema = SettingsSchema;
        assert!(
            schema
                .validate(SETTINGS_DOCUMENT, &json!({ "time_zone": "UTC" }), None)
                .is_empty()
        );
        assert!(
            !schema
                .validate(
                    SETTINGS_DOCUMENT,
                    &json!({ "time_zone": "UTC", "x": 1 }),
                    None
                )
                .is_empty()
        );
        for (days, good) in [(json!(1), true), (json!(0), false), (json!("7"), false)] {
            let problems =
                schema.validate(share::SHARE_DOCUMENT, &json!({ "max_days": days }), None);
            assert_eq!(problems.is_empty(), good, "{days}");
        }
        assert!(
            !schema
                .validate("editorial.other", &json!({}), None)
                .is_empty()
        );
    }
}
