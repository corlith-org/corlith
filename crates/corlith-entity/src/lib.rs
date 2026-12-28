//! The content model.
//!
//! * [`ConfigStore`]: named JSON configuration, exportable to YAML.
//! * [`KvStore`]: namespaced key/value storage (backs the plugin `kv` capability).
//! * [`FieldTypeRegistry`] and [`EntityTypeRegistry`]: extensible, provider-tagged.
//! * [`SubtypeStore`]: subtypes and field definitions, stored as configuration.
//! * [`EntityService`]: the save and delete pipelines, revisions, reference integrity and
//!   [`EntityQuery`], over the [`EntityStorage`] port.
//! * [`hooks`]: every entity, subtype and field hook, with payloads and placement.
//!
//! No HTTP, authentication or access control lives here; the kernel layers them on top.

pub mod chain;
mod config;
pub mod config_translation;
mod entity;
mod entity_type;
mod field_type;
mod grouping;
pub mod hooks;
mod kv;
mod query;
mod references;
mod registry;
mod schema;
mod service;
mod storage;
mod subtype;
pub mod watch;

pub use crate::chain::Attribution;
pub use crate::config::{
    ConfigSchema, ConfigStore, ImportEvents, ImportSummary, REDACTED, SubtypeRename,
    validate_config_name,
};
pub use crate::config_translation::{
    Members, OVERLAY_PREFIX, Overlay, TextKind, TranslatableText, overlay_document,
};
pub use crate::entity::{
    DEFAULT_LANGUAGE, Entity, EntityData, NewEntity, Pending, Revision, RevisionMeta,
};
pub use crate::entity_type::{EntityTypeDef, EntityTypeRegistry};
pub use crate::field_type::{
    Embedded, EmbeddedFile, FORMATTED_TEXT, FieldType, FieldTypeRegistry, FormattedText,
    ReferenceTarget, canonical_datetime, english,
};
pub use crate::grouping::{Figures, Group, GroupBy, GroupKey, GroupOrder, Grouping, MAX_GROUPS};
pub use crate::hooks::{EntityHook, FieldHook, MAX_HOOK_DEPTH, SubtypeHook, hook_depth};
pub use crate::kv::{KvLimits, KvNamespace, KvStore, KvUsage, MAX_KV_KEY_BYTES};
pub use crate::query::{
    Comparable, Condition, DEFAULT_LIMIT, Direction, EntityQuery, FieldKind, FieldRestriction,
    MAX_LIMIT, MAX_RESTRICTION_SIZE, Page, Quantifier, Restriction, Rows, SortKey, Through,
    TimeBound, TimeOp,
};
pub use crate::references::{
    EntityKind, IndexedReference, MAX_REFERENCE_CASCADE, OnDelete, Referrer,
};
pub use crate::schema::{SCHEMA, TRANSLATION_SLOT};
#[cfg(any(test, feature = "testing"))]
pub use crate::service::with_next_revision_id;
pub use crate::service::{
    DeletionEffects, DeletionHold, EntityService, HOOK_BEFORE_SAVE, HOOK_DELETED,
    HOOK_PENDING_SAVED, HOOK_SAVED, HeldVersions, MAX_PENDING_WALK, MAX_TITLE_CHARS,
    PENDING_SAVED_EVENT, Restore, pending_base_moved, restoring, value_problems,
};
#[cfg(any(test, feature = "testing"))]
pub use crate::storage::locking_statements;
pub use crate::storage::{
    BeforeCommit, DbEntityStorage, Deleting, EntityStorage, EntityTransaction, Written, entity_in,
    revision_in, subtype_in,
};
pub use crate::subtype::{Cardinality, FieldDefinition, Subtype, SubtypeStore};
pub use crate::watch::{NamedValues, config_holder, kv_holder};

/// Provider name for this module's migrations and built-in registrations.
pub const PROVIDER: &str = "entity";
