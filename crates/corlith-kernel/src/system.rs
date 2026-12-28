//! The built-in modules every application has: `entity` and `auth` (the leaf crates'
//! schema and permissions) and `system` (default content structure and grants).

use async_trait::async_trait;
use corlith_auth::{ANONYMOUS_ROLE, AUTHENTICATED_ROLE};
use corlith_core::{Error, Identifier, Permission, Result};
use corlith_db::schema::{Check, Column, Index, Migration, Sql, Step, Table, Type};
use corlith_display::{LabelPlacement, Presentation, Registry};
use corlith_entity::{FieldDefinition, Subtype};

use crate::access::view_permission;
use crate::context::AppContext;
use crate::module::Module;

/// Version of the built-in modules.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Schema of `corlith-entity` (config, key/value, entities, revisions).
#[derive(Debug, Clone, Copy, Default)]
pub struct EntityModule;

impl Module for EntityModule {
    fn name(&self) -> &'static str {
        corlith_entity::PROVIDER
    }

    fn version(&self) -> &'static str {
        VERSION
    }

    fn migrations(&self) -> &'static [Migration] {
        corlith_entity::SCHEMA
    }
}

/// Schema and permissions of `corlith-auth`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AuthModule;

impl Module for AuthModule {
    fn name(&self) -> &'static str {
        corlith_auth::PROVIDER
    }

    fn version(&self) -> &'static str {
        VERSION
    }

    fn migrations(&self) -> &'static [Migration] {
        corlith_auth::SCHEMA
    }

    fn permissions(&self) -> Vec<Permission> {
        corlith_auth::permissions()
    }
}

/// Default content structure (`article` and `page` subtypes of `content`) and grants
/// (`content.view_published` for anonymous and authenticated users).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemModule {
    /// The first content types have a plain body, as those of sites made before 2026-12-24
    /// ([`crate::AppBuilder::testing`]).
    pub(crate) plain_bodies: bool,
}

/// Name of the built-in system module.
pub const SYSTEM: &str = "system";

/// Plugin state (installed versions, status, grants) with a revision counter: every save
/// is a compare-and-swap on `revision`, and other processes notice a change by reading it
/// (see [`crate::plugins`]).
pub const PLUGIN_STATE: Table = Table::new("plugin_state")
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("revision", Type::BigInt),
        Column::new("state", Type::Json),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .checks(&[
        Check::new("plugin_state_single_row", "id = 1"),
        Check::new("plugin_state_revision_positive", "revision > 0"),
    ]);

/// The row administration changes lock (see [`crate::governance`]): updating it inside
/// the change's transaction serializes changes across processes on every backend.
pub const GOVERNANCE_LOCK: Table = Table::new("governance_lock")
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("changes", Type::BigInt),
    ])
    .primary_key(&["id"])
    .checks(&[Check::new("governance_lock_single_row", "id = 1")]);

/// The shared decision epoch: one counter every change a plugin decision may depend on moves
/// inside its own transaction (fifth review V5). It is **not** the gate's lock row, so an
/// entity write never waits for the gate; every writer increments it as the *last* write of its
/// transaction, so it is held only for the instant before the commit and no lock order can
/// invert (see [`crate::governance`]).
pub const DECISION_EPOCH: Table = Table::new("decision_epoch")
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("epoch", Type::BigInt),
    ])
    .primary_key(&["id"])
    .checks(&[Check::new("decision_epoch_single_row", "id = 1")]);

/// Continues the count the lock row kept until now, so no epoch ever repeats.
const SEED_DECISION_EPOCH: &str = "INSERT INTO decision_epoch (id, epoch) \
     SELECT 1, changes FROM governance_lock WHERE id = 1";

/// The lock row exists from the start, so locking is a plain row update everywhere.
const SEED_GOVERNANCE_LOCK: &str = "INSERT INTO governance_lock (id, changes) VALUES (1, 0)";

/// The audit log of authority changes (see [`crate::governance`]): one row per change,
/// written in the change's transaction.
pub const AUTHORITY_AUDIT: Table = Table::new(crate::governance::AUDIT_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("at", Type::Timestamp),
        Column::new("source", Type::Text { max: Some(16) }),
        Column::new("actor_kind", Type::Text { max: Some(16) }),
        Column::new("actor_id", Type::Text { max: Some(64) }).nullable(),
        Column::new("actor_name", Type::Text { max: Some(128) }),
        Column::new("action", Type::Text { max: Some(64) }),
        Column::new("target_kind", Type::Text { max: Some(16) }),
        Column::new("target", Type::Text { max: Some(255) }),
        Column::new("summary", Type::Json),
    ])
    .primary_key(&["id"]);

/// The publisher ledger of plugins (pins, consent bindings, key revocations; see
/// [`corlith_plugin::PluginStateStore::ledger`]), apart from the `plugin_state` row:
/// rows are only ever inserted, in `seq` order. The database refuses updates and deletes
/// (triggers on every backend, and on Postgres `TRUNCATE` too); no code path issues them
/// (tripwire test `plugin_ledger::only_inserts_reach_the_ledger`).
pub const PLUGIN_LEDGER: Table = Table::new(crate::plugins::LEDGER_TABLE)
    .columns(&[
        Column::new("seq", Type::BigInt),
        Column::new("at", Type::Timestamp),
        Column::new("entry", Type::Json),
    ])
    .primary_key(&["seq"])
    .checks(&[Check::new("plugin_ledger_seq_positive", "seq > 0")]);

const LEDGER_REFUSE_PG: &str = "CREATE FUNCTION plugin_ledger_append_only() RETURNS trigger \
     LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'plugin_ledger is append-only'; END $$";
const LEDGER_ROWS_PG: &str = "CREATE TRIGGER plugin_ledger_append_only BEFORE UPDATE OR DELETE \
     ON plugin_ledger FOR EACH ROW EXECUTE FUNCTION plugin_ledger_append_only()";
const LEDGER_TRUNCATE_PG: &str = "CREATE TRIGGER plugin_ledger_no_truncate BEFORE TRUNCATE \
     ON plugin_ledger FOR EACH STATEMENT EXECUTE FUNCTION plugin_ledger_append_only()";
const LEDGER_UPDATE_MYSQL: &str = "CREATE TRIGGER plugin_ledger_no_update BEFORE UPDATE \
     ON plugin_ledger FOR EACH ROW \
     SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'plugin_ledger is append-only'";
const LEDGER_DELETE_MYSQL: &str = "CREATE TRIGGER plugin_ledger_no_delete BEFORE DELETE \
     ON plugin_ledger FOR EACH ROW \
     SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'plugin_ledger is append-only'";
const LEDGER_UPDATE_SQLITE: &str = "CREATE TRIGGER plugin_ledger_no_update BEFORE UPDATE \
     ON plugin_ledger BEGIN SELECT RAISE(ABORT, 'plugin_ledger is append-only'); END";
const LEDGER_DELETE_SQLITE: &str = "CREATE TRIGGER plugin_ledger_no_delete BEFORE DELETE \
     ON plugin_ledger BEGIN SELECT RAISE(ABORT, 'plugin_ledger is append-only'); END";

/// Schema owned by the kernel itself.
pub const SCHEMA: &[Migration] = &[
    CREATE,
    AUDIT,
    LEDGER,
    AUDIT_CHAIN,
    EPOCH,
    AUDIT_CREDENTIAL,
    AUDIT_FORM,
    CONTENT_HEADS,
    CONTENT_RECORDS,
    ENTITY_KEYS,
    IMPORTS,
    APPROVALS,
    SITE_ASSISTANT,
    SCHEDULED_BACKUPS,
    BACKUPS_ASKED_FOR,
    PREVIEW_LINKS,
];

/// The stable keys of content items and terms, current and retired (`crate::keys`): unique
/// within a type, never reused once retired.
pub const ENTITY_KEYS_TABLE: Table = Table::new(crate::keys::KEYS_TABLE)
    .columns(&[
        Column::new("entity_type", Type::Text { max: Some(64) }),
        Column::new("subtype", Type::Text { max: Some(64) }),
        Column::new("key", Type::Text { max: Some(64) }),
        Column::new("entity_id", Type::Uuid),
        Column::new("created_at", Type::Timestamp),
        Column::new("retired_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["entity_type", "subtype", "key"]);

/// Stable keys (`crate::keys`): a table of its own, so an existing site gains it without a change
/// to any stored item.
const ENTITY_KEYS: Migration = Migration::new(
    SYSTEM,
    "0010_entity_keys",
    &[
        Step::CreateTable(ENTITY_KEYS_TABLE),
        Step::CreateIndex(Index::new(
            "entity_keys_entity",
            crate::keys::KEYS_TABLE,
            &["entity_id"],
        )),
    ],
);

/// The runs of the importers (`crate::imports`).
pub const IMPORT_RUNS_TABLE: Table = Table::new(crate::imports::RUNS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("source", Type::Text { max: Some(32) }),
        // The address of the site the file came from.
        Column::new("site", Type::Text { max: Some(200) }),
        Column::new("file", Type::Text { max: Some(255) }),
        Column::new("digest", Type::Text { max: Some(64) }),
        Column::new("state", Type::Text { max: Some(24) }),
        Column::new("counts", Type::Json),
        Column::new("started_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// What every foreign id became: one record for each, written with the item it names.
pub const IMPORT_RECORDS_TABLE: Table = Table::new(crate::imports::RECORDS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("source", Type::Text { max: Some(32) }),
        Column::new("site", Type::Text { max: Some(200) }),
        Column::new("kind", Type::Text { max: Some(16) }),
        Column::new("foreign_id", Type::Text { max: Some(200) }),
        Column::new("target_kind", Type::Text { max: Some(16) }),
        Column::new("target_type", Type::Text { max: Some(129) }),
        Column::new("target", Type::Text { max: Some(64) }),
        Column::new("digest", Type::Text { max: Some(64) }),
        Column::new("revision", Type::Uuid).nullable(),
        Column::new("run_id", Type::Uuid),
        Column::new("made", Type::Bool),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// What a run said of the things it did not bring, or not as they were.
pub const IMPORT_MESSAGES_TABLE: Table = Table::new(crate::imports::MESSAGES_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("run_id", Type::Uuid),
        Column::new("level", Type::Text { max: Some(16) }),
        Column::new("kind", Type::Text { max: Some(16) }),
        Column::new("foreign_id", Type::Text { max: Some(200) }),
        Column::new("title", Type::Text { max: Some(200) }),
        Column::new("message", Type::Text { max: Some(1000) }),
    ])
    .primary_key(&["id"]);

const IMPORTS: Migration = Migration::new(
    SYSTEM,
    "0011_imports",
    &[
        Step::CreateTable(IMPORT_RUNS_TABLE),
        Step::CreateTable(IMPORT_RECORDS_TABLE),
        Step::CreateIndex(
            Index::new(
                "import_records_foreign",
                crate::imports::RECORDS_TABLE,
                &["source", "site", "kind", "foreign_id"],
            )
            .unique(),
        ),
        Step::CreateIndex(Index::new(
            "import_records_run",
            crate::imports::RECORDS_TABLE,
            &["run_id", "kind", "id"],
        )),
        Step::CreateIndex(Index::new(
            "import_records_target",
            crate::imports::RECORDS_TABLE,
            &["target"],
        )),
        Step::CreateTable(IMPORT_MESSAGES_TABLE),
        Step::CreateIndex(Index::new(
            "import_messages_run",
            crate::imports::MESSAGES_TABLE,
            &["run_id", "id"],
        )),
    ],
);

/// What API tokens asked a person for (`crate::governance::approvals`).
const APPROVALS: Migration = Migration::new(
    SYSTEM,
    "0012_approvals",
    &[
        Step::CreateTable(crate::governance::approvals::REQUESTS),
        Step::CreateIndex(crate::governance::approvals::STATE_INDEX),
        Step::CreateIndex(crate::governance::approvals::ASKER_INDEX),
    ],
);

/// People's conversations with the site-owner assistant (`crate::site_assistant`).
const SITE_ASSISTANT: Migration = Migration::new(
    SYSTEM,
    "0013_site_assistant",
    &[
        Step::CreateTable(crate::site_assistant::CONVERSATIONS),
        Step::CreateIndex(crate::site_assistant::EXPIRY_INDEX),
    ],
);

/// The backups the site made by itself (`crate::backup::schedule`).
const SCHEDULED_BACKUPS: Migration = Migration::new(
    SYSTEM,
    "0014_scheduled_backups",
    &[
        Step::CreateTable(crate::backup::schedule::RUNS),
        Step::CreateIndex(crate::backup::schedule::SLOT_INDEX),
        Step::CreateIndex(crate::backup::schedule::STATE_INDEX),
    ],
);

/// Which backups a person asked for.
const BACKUPS_ASKED_FOR: Migration = Migration::new(
    SYSTEM,
    "0015_backups_asked_for",
    &[Step::AddColumn {
        table: crate::backup::schedule::RUNS_TABLE,
        column: crate::backup::schedule::ASKED,
    }],
);

/// The links that show somebody an item that is not public (`crate::editorial::share`).
const PREVIEW_LINKS: Migration = Migration::new(
    SYSTEM,
    "0018_preview_links",
    &[
        Step::CreateTable(crate::editorial::share::TABLE),
        Step::CreateIndex(crate::editorial::share::ITEM_INDEX),
        Step::CreateIndex(crate::editorial::share::MAKER_INDEX),
        Step::CreateTable(crate::editorial::share::LEFT_TABLE),
    ],
);

/// The content audit records written in the change's own transaction, waiting to be carried
/// into the audit log (forty-second review AI3; `crate::revisions`): a destruction of revisions,
/// a publication or an unpublication, with who made it (`summary.by`).
pub const CONTENT_RECORDS_TABLE: Table = Table::new(crate::revisions::RECORDS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("action", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("summary", Type::Json),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

const CONTENT_RECORDS: Migration = Migration::new(
    SYSTEM,
    "0009_content_records",
    &[
        Step::CreateTable(CONTENT_RECORDS_TABLE),
        Step::CreateIndex(Index::new(
            "content_records_created",
            crate::revisions::RECORDS_TABLE,
            &["created_at"],
        )),
    ],
);

/// Every item's chain head, as each record `content.heads` took it (forty-second review AI1,
/// AI7; `crate::revisions::anchor_heads`): what the content check compares the items with.
pub const CONTENT_HEADS_TABLE: Table = Table::new(crate::revisions::HEADS_TABLE)
    .columns(&[
        Column::new("anchor_id", Type::Uuid),
        Column::new("item", Type::Uuid),
        Column::new("revision_id", Type::Uuid).nullable(),
        Column::new("hash", Type::Text { max: Some(64) }).nullable(),
        Column::new("unhashed", Type::BigInt),
    ])
    .primary_key(&["anchor_id", "item"]);

const CONTENT_HEADS: Migration = Migration::new(
    SYSTEM,
    "0008_content_heads",
    &[Step::CreateTable(CONTENT_HEADS_TABLE)],
);

/// The form each audit record's hash was computed in (thirty-eighth review AE8). A version that
/// does not know a form fails verification at that record, saying it was changed or written by
/// a newer version, and checks the records after it (thirty-ninth review AF2; fortieth review
/// AG5). Records written before keep it empty and derive it from their columns.
const AUDIT_FORM: Migration = Migration::new(
    SYSTEM,
    "0007_audit_form",
    &[Step::AddColumn {
        table: crate::governance::AUDIT_TABLE,
        column: Column::new("form", Type::Text { max: Some(32) }).nullable(),
    }],
);

/// The API token a change was made with (its id, never its secret) and, for an import, the front
/// it came through (thirty-seventh review AD6). Records written before keep both empty, and
/// hash as they did.
const AUDIT_CREDENTIAL: Migration = Migration::new(
    SYSTEM,
    "0006_audit_credential",
    &[
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("token", Type::Text { max: Some(64) }).nullable(),
        },
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("front", Type::Text { max: Some(16) }).nullable(),
        },
    ],
);

/// The decision epoch in a counter of its own (fifth review V5).
const EPOCH: Migration = Migration::new(
    SYSTEM,
    "0005_decision_epoch",
    &[
        Step::CreateTable(DECISION_EPOCH),
        Step::Raw {
            postgres: Sql::Run(SEED_DECISION_EPOCH),
            mysql: Sql::Run(SEED_DECISION_EPOCH),
            sqlite: Sql::Run(SEED_DECISION_EPOCH),
        },
    ],
);

const AUDIT_REFUSE_PG: &str = "CREATE FUNCTION authority_audit_append_only() RETURNS trigger \
     LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'authority_audit is append-only'; END $$";
const AUDIT_ROWS_PG: &str = "CREATE TRIGGER authority_audit_append_only BEFORE UPDATE OR DELETE \
     ON authority_audit FOR EACH ROW EXECUTE FUNCTION authority_audit_append_only()";
const AUDIT_TRUNCATE_PG: &str = "CREATE TRIGGER authority_audit_no_truncate BEFORE TRUNCATE \
     ON authority_audit FOR EACH STATEMENT EXECUTE FUNCTION authority_audit_append_only()";
const AUDIT_UPDATE_MYSQL: &str = "CREATE TRIGGER authority_audit_no_update BEFORE UPDATE \
     ON authority_audit FOR EACH ROW \
     SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'authority_audit is append-only'";
const AUDIT_DELETE_MYSQL: &str = "CREATE TRIGGER authority_audit_no_delete BEFORE DELETE \
     ON authority_audit FOR EACH ROW \
     SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'authority_audit is append-only'";
const AUDIT_UPDATE_SQLITE: &str = "CREATE TRIGGER authority_audit_no_update BEFORE UPDATE \
     ON authority_audit BEGIN SELECT RAISE(ABORT, 'authority_audit is append-only'); END";
const AUDIT_DELETE_SQLITE: &str = "CREATE TRIGGER authority_audit_no_delete BEFORE DELETE \
     ON authority_audit BEGIN SELECT RAISE(ABORT, 'authority_audit is append-only'); END";

/// The audit log's hash chain, origin and append-only guards (fourth review F9; see
/// [`crate::governance::audit`]). Records written before it keep `seq` empty.
const AUDIT_CHAIN: Migration = Migration::new(
    SYSTEM,
    "0004_audit_chain",
    &[
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("seq", Type::BigInt).nullable(),
        },
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("ip", Type::Text { max: Some(64) }).nullable(),
        },
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("session", Type::Text { max: Some(32) }).nullable(),
        },
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("prev_hash", Type::Text { max: Some(64) }).nullable(),
        },
        Step::AddColumn {
            table: crate::governance::AUDIT_TABLE,
            column: Column::new("hash", Type::Text { max: Some(64) }).nullable(),
        },
        Step::CreateIndex(
            Index::new(
                "authority_audit_seq",
                crate::governance::AUDIT_TABLE,
                &["seq"],
            )
            .unique(),
        ),
        Step::Raw {
            postgres: Sql::Run(AUDIT_REFUSE_PG),
            mysql: Sql::Run(AUDIT_UPDATE_MYSQL),
            sqlite: Sql::Run(AUDIT_UPDATE_SQLITE),
        },
        Step::Raw {
            postgres: Sql::Run(AUDIT_ROWS_PG),
            mysql: Sql::Run(AUDIT_DELETE_MYSQL),
            sqlite: Sql::Run(AUDIT_DELETE_SQLITE),
        },
        Step::Raw {
            postgres: Sql::Run(AUDIT_TRUNCATE_PG),
            mysql: Sql::Skip,
            sqlite: Sql::Skip,
        },
    ],
);

const LEDGER: Migration = Migration::new(
    SYSTEM,
    "0003_plugin_ledger",
    &[
        Step::CreateTable(PLUGIN_LEDGER),
        Step::Raw {
            postgres: Sql::Run(LEDGER_REFUSE_PG),
            mysql: Sql::Run(LEDGER_UPDATE_MYSQL),
            sqlite: Sql::Run(LEDGER_UPDATE_SQLITE),
        },
        Step::Raw {
            postgres: Sql::Run(LEDGER_ROWS_PG),
            mysql: Sql::Run(LEDGER_DELETE_MYSQL),
            sqlite: Sql::Run(LEDGER_DELETE_SQLITE),
        },
        Step::Raw {
            postgres: Sql::Run(LEDGER_TRUNCATE_PG),
            mysql: Sql::Skip,
            sqlite: Sql::Skip,
        },
    ],
);

const CREATE: Migration = Migration::new(
    SYSTEM,
    "0001_create",
    &[
        Step::CreateTable(PLUGIN_STATE),
        Step::CreateTable(GOVERNANCE_LOCK),
        Step::Raw {
            postgres: Sql::Run(SEED_GOVERNANCE_LOCK),
            mysql: Sql::Run(SEED_GOVERNANCE_LOCK),
            sqlite: Sql::Run(SEED_GOVERNANCE_LOCK),
        },
    ],
);

const AUDIT: Migration = Migration::new(
    SYSTEM,
    "0002_authority_audit",
    &[
        Step::CreateTable(AUTHORITY_AUDIT),
        Step::CreateIndex(Index::new(
            "authority_audit_at",
            crate::governance::AUDIT_TABLE,
            &["at"],
        )),
        Step::CreateIndex(Index::new(
            "authority_audit_action",
            crate::governance::AUDIT_TABLE,
            &["action", "at"],
        )),
    ],
);

fn name(value: &str) -> Result<Identifier> {
    Identifier::new(value)
}

/// The content type whose items are made in the designer.
pub const DESIGNED_PAGE: &str = "designed_page";

fn designed_page() -> Result<Subtype> {
    Ok(
        Subtype::new(name(crate::CONTENT)?, name(DESIGNED_PAGE)?, "Designed page").with_field(
            FieldDefinition::new(name("body")?, "Page", name("composition")?)
                .per_language(true)
                .settings(serde_json::json!({ "design": true })),
        ),
    )
}

/// Give the site the content type "Designed page", as a new site has it. A site that has a type
/// of that name keeps it: a conflict.
pub async fn add_designed_page(
    ctx: &AppContext,
    actor: &crate::governance::Actor,
) -> Result<Subtype> {
    add_subtype(ctx, actor, designed_page()?).await
}

/// Make `subtype` with the way a new site shows it.
async fn add_subtype(
    ctx: &AppContext,
    actor: &crate::governance::Actor,
    subtype: Subtype,
) -> Result<Subtype> {
    let page = first_presentation(&subtype, ctx.display.registry())?;
    ctx.entity_access
        .create_presented(actor, subtype, &page)
        .await
}

/// The content types a new site begins with. Their body holds formatted text, so that what is
/// written or imported keeps its headings, links and lists.
fn default_subtypes(plain_bodies: bool) -> Result<Vec<Subtype>> {
    let of_body = if plain_bodies {
        "long_text"
    } else {
        corlith_entity::FORMATTED_TEXT
    };
    let content = name(crate::CONTENT)?;
    let body = || -> Result<FieldDefinition> {
        Ok(FieldDefinition::new(name("body")?, "Body", name(of_body)?))
    };
    Ok(vec![
        Subtype::new(content.clone(), name("article")?, "Article")
            .with_field(body()?.description("The text of the article.")),
        Subtype::new(content, name("page")?, "Basic page").with_field(body()?),
        designed_page()?,
    ])
}

/// How a new site shows an item of `subtype` on its own page: the main text without a label,
/// and type, author and date only of an article (nobody wants them on a contact page).
fn first_presentation(subtype: &Subtype, registry: &Registry) -> Result<Presentation> {
    let mut page = Presentation::default_for(subtype, &name(corlith_display::FULL)?, registry);
    page.components = page.effective(subtype, registry);
    for component in &mut page.components {
        if component.field.as_str() == "body" {
            component.label = LabelPlacement::None;
        }
    }
    page.byline = subtype.name.as_str() == "article";
    Ok(page)
}

#[async_trait]
impl Module for SystemModule {
    fn name(&self) -> &'static str {
        SYSTEM
    }

    fn version(&self) -> &'static str {
        VERSION
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[corlith_entity::PROVIDER, corlith_auth::PROVIDER]
    }

    fn migrations(&self) -> &'static [Migration] {
        SCHEMA
    }

    /// Reading the site's status and routes (the tools `site.status` and `routes.list`).
    fn permissions(&self) -> Vec<corlith_core::Permission> {
        vec![
            corlith_core::Permission::new(
                SYSTEM,
                crate::tools::SITE_STATUS,
                corlith_core::msg!("kernel-system-permission-status"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-status-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::maintenance::SITE_MAINTENANCE,
                corlith_core::msg!("kernel-system-permission-maintenance"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-maintenance-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::deploy::SITE_DEPLOY,
                corlith_core::msg!("kernel-system-permission-deploy"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-deploy-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::keys::SET_KEYS,
                corlith_core::msg!("kernel-system-permission-set-keys"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-set-keys-description"
            )),
            corlith_core::Permission::new(
                SYSTEM,
                crate::content_files::SET_DATES,
                corlith_core::msg!("kernel-system-permission-set-dates"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-set-dates-description"
            )),
            corlith_core::Permission::new(
                SYSTEM,
                crate::content_files::CONTENT_FILES,
                corlith_core::msg!("kernel-system-permission-content-files"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-content-files-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::imports::IMPORT_ADMINISTER,
                corlith_core::msg!("kernel-system-permission-imports"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-imports-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::governance::approvals::APPROVALS_DECIDE,
                corlith_core::msg!("kernel-system-permission-approvals"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-approvals-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::site_assistant::SITE_ASSISTANT_USE,
                corlith_core::msg!("kernel-system-permission-site-assistant"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-site-assistant-description"
            ))
            .restricted(),
            corlith_core::Permission::new(
                SYSTEM,
                crate::preview::kept::PREVIEWS_VIEW,
                corlith_core::msg!("kernel-system-permission-previews"),
            )
            .description(corlith_core::msg!(
                "kernel-system-permission-previews-description"
            ))
            .restricted(),
        ]
    }

    /// The record of every item's chain head, daily (`crate::revisions::anchor_heads`); the
    /// approval requests that ran out and the assistant's old conversations, hourly; and who is
    /// to be told of new requests.
    fn register(&self, registrar: &mut crate::module::Registrar) {
        use crate::jobs::{Job, JobError};
        use crate::revisions::AnchorHeads;
        registrar.job::<AnchorHeads, _, _>(|_, _, app| async move {
            crate::revisions::anchor_heads(&app)
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
        if let Ok(every) = crate::jobs::Every::interval(crate::revisions::ANCHOR_PERIOD) {
            registrar.schedule(AnchorHeads::TYPE, every, AnchorHeads::default());
        }
        use crate::governance::approvals::{self, SweepApprovals};
        registrar.job::<SweepApprovals, _, _>(|_, _, app| async move {
            approvals::sweep(&app)
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
        if let Ok(hourly) = crate::jobs::Every::interval(std::time::Duration::from_secs(60 * 60)) {
            registrar.schedule(SweepApprovals::TYPE, hourly, SweepApprovals::default());
        }
        use crate::site_assistant::{self, SweepConversations};
        registrar.job::<SweepConversations, _, _>(|_, _, app| async move {
            site_assistant::sweep(&app)
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
        if let Ok(hourly) = crate::jobs::Every::interval(std::time::Duration::from_secs(60 * 60)) {
            registrar.schedule(
                SweepConversations::TYPE,
                hourly,
                SweepConversations::default(),
            );
        }
        crate::governance::approval_notices::register(registrar);
    }

    /// Content items have public pages at `/content/<id>`.
    fn routed_types(&self) -> Vec<crate::paths::RoutedType> {
        vec![crate::paths::routed::CONTENT_ROUTE]
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        for subtype in default_subtypes(self.plain_bodies)? {
            let system = crate::governance::Actor::system();
            match add_subtype(ctx, &system, subtype).await {
                // A site that has the type keeps how it is shown, too.
                Ok(_) | Err(Error::Conflict(_)) => {}
                Err(error) => return Err(error),
            }
        }
        let view = view_permission(crate::CONTENT, true);
        for role in [ANONYMOUS_ROLE, AUTHENTICATED_ROLE] {
            crate::governance::grant(ctx, &crate::governance::Actor::system(), role, &view, false)
                .await?;
        }
        Ok(())
    }
}
