//! Shared fixtures for the integration tests.
#![allow(dead_code)] // each test binary uses a different subset

use std::sync::{Arc, Mutex};

use corlith_core::{HookBus, MachineName, handler_fn};
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, Func, Query};
use corlith_entity::{
    Cardinality, ConfigStore, Entity, EntityData, EntityService, EntityTypeRegistry,
    FieldDefinition, FieldTypeRegistry, NewEntity, RevisionMeta, Subtype, SubtypeStore,
};
use serde_json::{Value, json};

pub fn name(value: &str) -> MachineName {
    MachineName::new(value).expect("valid machine name")
}

/// Apply this crate's schema to the per-test database.
pub async fn migrate(db: &Db) {
    db.migrate(corlith_entity::SCHEMA)
        .await
        .expect("migrations apply");
}

/// `SELECT COUNT(*) FROM table [WHERE filter]`.
pub async fn count(db: &Db, table: &'static str, filter: Option<Expr>) -> i64 {
    let mut select = Query::select();
    select.expr(Func::count(Expr::col(Asterisk))).from(table);
    if let Some(filter) = filter {
        select.and_where(filter);
    }
    let (count,): (i64,) = db.fetch_one(&select).await.expect("count");
    count
}

pub struct Fixture {
    pub db: Db,
    pub hooks: Arc<HookBus>,
    pub config: ConfigStore,
    pub subtypes: SubtypeStore,
    pub entities: EntityService,
}

/// Migrated database plus services, without any subtypes.
pub async fn bare(db: Db) -> Fixture {
    migrate(&db).await;
    let hooks = Arc::new(HookBus::new());
    let config = ConfigStore::new(db.clone());
    let subtypes = SubtypeStore::new(
        config.clone(),
        Arc::new(EntityTypeRegistry::new()),
        Arc::new(FieldTypeRegistry::new()),
    );
    let entities = EntityService::new(db.clone(), Arc::clone(&hooks), subtypes.clone());
    Fixture {
        db,
        hooks,
        config,
        subtypes,
        entities,
    }
}

/// [`bare`] plus the `article`, `page` and `tags` subtypes.
pub async fn fixture(db: Db) -> Fixture {
    let fixture = bare(db).await;
    for subtype in [article(), page(), tags()] {
        fixture
            .subtypes
            .create(subtype)
            .await
            .expect("subtype created");
    }
    fixture
}

fn field(field_name: &str, field_type: &str) -> FieldDefinition {
    FieldDefinition::new(
        name(field_name),
        field_name.replace('_', " "),
        name(field_type),
    )
}

/// `content.article`: one field of every built-in type.
pub fn article() -> Subtype {
    Subtype::new(name("content"), name("article"), "Article")
        .with_field(field("body", "long_text").required(true))
        .with_field(field("subtitle", "text").settings(json!({ "max_length": 20 })))
        .with_field(field("rating", "integer").settings(json!({ "min": 0, "max": 10 })))
        .with_field(field("price", "decimal"))
        .with_field(field("featured", "boolean"))
        .with_field(field("published_on", "datetime"))
        .with_field(field("contact", "email"))
        .with_field(field("link", "url"))
        .with_field(
            field("color", "list").settings(json!({ "allowed_values": ["red", "green", "blue"] })),
        )
        .with_field(field("tags", "text").cardinality(Cardinality::Unlimited))
        .with_field(
            field("related", "entity_reference")
                .cardinality(Cardinality::Unlimited)
                .settings(json!({ "target_type": "content", "target_subtypes": ["article"] })),
        )
        .with_field(field("topic", "entity_reference").settings(json!({ "target_type": "term" })))
        .with_field(field("meta", "json"))
}

/// `content.page`: just an optional body.
pub fn page() -> Subtype {
    Subtype::new(name("content"), name("page"), "Page").with_field(field("body", "long_text"))
}

/// `term.tags`: no fields.
pub fn tags() -> Subtype {
    Subtype::new(name("term"), name("tags"), "Tags")
}

impl Fixture {
    /// Create an entity, panicking on failure.
    pub async fn create(
        &self,
        entity_type: &str,
        subtype: &str,
        title: &str,
        fields: Value,
    ) -> Entity {
        self.try_create(entity_type, subtype, title, fields)
            .await
            .expect("entity created")
    }

    pub async fn try_create(
        &self,
        entity_type: &str,
        subtype: &str,
        title: &str,
        fields: Value,
    ) -> corlith_core::Result<Entity> {
        let Value::Object(fields) = fields else {
            panic!("fields must be a JSON object");
        };
        let data = EntityData {
            fields,
            ..EntityData::new(title)
        };
        self.entities
            .create(
                NewEntity::new(name(entity_type), name(subtype), data),
                RevisionMeta::default(),
            )
            .await
    }

    /// An article with only the required body.
    pub async fn article(&self, title: &str) -> Entity {
        self.create("content", "article", title, json!({ "body": "Body" }))
            .await
    }

    pub async fn entity_count(&self) -> i64 {
        count(&self.db, "entities", None).await
    }

    /// Record every payload dispatched to `hook`.
    pub fn record(&self, hook: &str) -> Arc<Mutex<Vec<Value>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        self.hooks.register(
            hook,
            "recorder",
            0,
            handler_fn(move |payload: Value| {
                let sink = Arc::clone(&sink);
                async move {
                    sink.lock().expect("lock").push(payload.clone());
                    Ok(payload)
                }
            }),
        );
        seen
    }
}
