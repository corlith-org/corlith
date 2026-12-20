//! Fourth review, kernel side: exploit tests written before the fixes (each names the
//! finding it proves).
//!
//! * **L3** — a plugin's delete cascades only into entity types the plugin may write.
//! * **F9** — the database refuses to change or delete audit records.

use std::collections::BTreeSet;

use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::{self, Actor, AuditQuery};
use corlith_kernel::host::KernelHost;
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_kernel::{Module, Registrar};
use corlith_plugin::host::Host;
use corlith_plugin::testing::example_guest;
use corlith_plugin::{Capability, Package};
use serde_json::json;

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// A module declaring a second entity type, `note`.
struct Notes;

impl Module for Notes {
    fn name(&self) -> &'static str {
        "notes"
    }

    fn version(&self) -> &'static str {
        "1"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.entity_type("note", "Note");
    }
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db)
        .module(Notes)
        .settings(|settings| settings.plugins.allow_unsigned = true)
        .build()
        .await
        .expect("app builds")
}

/// The `hostile` guest as plugin `id`, requesting and granted `capabilities`.
async fn enable_plugin(ctx: &AppContext, id: &str, capabilities: &[&str]) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n\
         capabilities = [{}]\n",
        capabilities
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let package = Package::new(manifest.into_bytes(), component)
        .expect("package")
        .to_archive()
        .expect("archive");
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &package,
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&name(id)).await.expect("review");
    let granted: BTreeSet<Capability> = capabilities
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &name(id),
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");
}

/// L3 exploit (the originally reported attack): a plugin holding `entity:write:content`
/// deletes a content item that a `note` references with a `cascade` policy. The plugin
/// holds no write on notes, so the delete must be refused and nothing removed. A plugin
/// that may write both types deletes both.
#[corlith_db::test]
async fn l3_a_plugin_delete_cascades_only_into_types_it_may_write(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &corlith_kernel::governance::Actor::testing_system(),
            Subtype::new(name("note"), name("memo"), "Memo").with_field(
                FieldDefinition::new(name("about"), "About", name("entity_reference"))
                    .settings(json!({ "target_type": "content", "on_delete": "cascade" })),
            ),
        )
        .await
        .expect("subtype");
    enable_plugin(
        ctx,
        "writer",
        &["entity:read:content", "entity:write:content"],
    )
    .await;
    enable_plugin(ctx, "both", &["entity:write:content", "entity:write:note"]).await;
    let host = KernelHost::new(ctx.entities.clone(), ctx.config.clone(), ctx.kv.clone());
    let article = || async {
        ctx.entities
            .create(
                NewEntity::new(name("content"), name("article"), EntityData::new("A")),
                RevisionMeta::default(),
            )
            .await
            .expect("article")
    };
    let note_about = |target: uuid::Uuid| async move {
        ctx.entities
            .create(
                NewEntity::new(
                    name("note"),
                    name("memo"),
                    EntityData::new("N").field("about", json!(target)),
                ),
                RevisionMeta::default(),
            )
            .await
            .expect("note")
    };

    let target = article().await;
    let note = note_about(target.id).await;
    let refused = host
        .entity_delete(&name("writer"), &name("content"), &target.id.to_string())
        .await;
    assert!(
        ctx.entities.get_raw(note.id).await.is_ok(),
        "L3: a plugin without entity:write:note deleted a note through a cascade ({refused:?})"
    );
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "refused: {refused:?}"
    );
    assert!(
        ctx.entities.get_raw(target.id).await.is_ok(),
        "nothing removed"
    );

    // A plugin that is not installed has no capability at all.
    let refused = host
        .entity_delete(&name("ghost"), &name("content"), &target.id.to_string())
        .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );

    // Write on both types: the cascade goes ahead.
    host.entity_delete(&name("both"), &name("content"), &target.id.to_string())
        .await
        .expect("deleted with its note");
    assert!(ctx.entities.get_raw(note.id).await.is_err());
}

/// Run `sql` as the application's own credentials would (no witness, no gate).
async fn raw(db: &Db, sql: &str) -> Result<u64, String> {
    corlith_db::testing::execute_raw(db, sql)
        .await
        .map_err(|error| error.to_string())
}

/// F9 exploit: the audit log is append-only in the database itself (as the publisher
/// ledger is): an UPDATE or DELETE of a record is refused on every backend.
#[corlith_db::test]
async fn f9_the_database_refuses_to_change_or_delete_audit_records(db: Db) {
    let app = app(db.clone()).await;
    let ctx = app.context();
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::NewRole {
            name: "editor".into(),
            label: "Editor".into(),
            ..corlith_auth::NewRole::default()
        },
    )
    .await
    .expect("role created");
    let before = governance::audit_log(
        ctx,
        &AuditQuery {
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert!(before.total > 0);
    let update = raw(&db, "UPDATE authority_audit SET actor_name = 'nobody'").await;
    assert!(
        update.is_err(),
        "F9: the database let an audit record be rewritten ({update:?})"
    );
    let delete = raw(&db, "DELETE FROM authority_audit").await;
    assert!(
        delete.is_err(),
        "F9: the database let audit records be deleted ({delete:?})"
    );
    let after = governance::audit_log(
        ctx,
        &AuditQuery {
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(after.entries, before.entries);
}
