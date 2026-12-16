//! The content model.
//!
//! * [`ConfigStore`]: named JSON configuration, exportable to YAML.
//! * [`KvStore`]: namespaced key/value storage (backs the plugin `kv` capability).
//! * [`FieldTypeRegistry`] and [`EntityTypeRegistry`]: extensible, provider-tagged.
//! * [`BundleStore`]: bundles and field definitions, stored as configuration.
//! * [`EntityService`]: the save and delete pipelines, revisions, reference integrity and
//!   [`EntityQuery`], over the [`EntityStorage`] port.
//! * [`hooks`]: every entity, bundle and field hook, with payloads and placement.
//!
//! No HTTP, authentication or access control lives here; the kernel layers them on top.

mod bundle;
mod config;
pub mod config_translation;
mod entity;
mod entity_type;
mod field_type;
pub mod hooks;
mod kv;
mod query;
mod references;
mod registry;
mod schema;
mod service;
mod storage;

pub use crate::bundle::{Bundle, BundleStore, Cardinality, FieldDefinition};
pub use crate::config::{
    BundleRename, ConfigSchema, ConfigStore, ImportEvents, ImportSummary, REDACTED,
    validate_config_name,
};
pub use crate::config_translation::{
    Members, OVERLAY_PREFIX, Overlay, TextKind, TranslatableText, overlay_document,
};
pub use crate::entity::{
    DEFAULT_LANGCODE, Entity, EntityData, NewEntity, Pending, Revision, RevisionMeta,
};
pub use crate::entity_type::{EntityTypeDef, EntityTypeRegistry};
pub use crate::field_type::{
    Embedded, EmbeddedFile, FORMATTED_TEXT, FieldType, FieldTypeRegistry, FormattedText,
    ReferenceTarget, canonical_datetime, english,
};
pub use crate::hooks::{BundleHook, EntityHook, FieldHook, MAX_HOOK_DEPTH, hook_depth};
pub use crate::kv::{KvLimits, KvNamespace, KvStore, KvUsage, MAX_KV_KEY_BYTES};
pub use crate::query::{
    Comparable, Condition, DEFAULT_LIMIT, Direction, EntityQuery, FieldKind, FieldRestriction,
    MAX_LIMIT, MAX_RESTRICTION_SIZE, Page, Quantifier, Restriction, Rows, SortKey, TimeBound,
    TimeOp,
};
pub use crate::references::{
    EntityKind, IndexedReference, MAX_REFERENCE_CASCADE, OnDelete, Referrer,
};
pub use crate::schema::SCHEMA;
pub use crate::service::{
    EntityService, HOOK_DELETED, HOOK_PENDING_SAVED, HOOK_PRESAVE, HOOK_SAVED, MAX_PENDING_WALK,
    MAX_TITLE_CHARS, pending_base_moved,
};
pub use crate::storage::{DbEntityStorage, EntityStorage, EntityTransaction};

/// Provider name for this module's migrations and built-in registrations.
pub const PROVIDER: &str = "entity";
