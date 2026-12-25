//! Entity, subtype and field hooks: their names, payloads and the rules they run by.
//!
//! # Names
//!
//! Every hook exists at three scopes, fired broad to narrow:
//!
//! | Scope | Entity hooks | Subtype hooks | Field hooks |
//! |---|---|---|---|
//! | every entity type | `entity.<event>` | `subtype.<event>` | `field.<event>` |
//! | one entity type | `entity.<type>.<event>` | `subtype.<type>.<event>` | `field.<type>.<event>` |
//! | one subtype | `entity.<type>.<subtype>.<event>` | `subtype.<type>.<subtype>.<event>` | `field.<type>.<subtype>.<event>` |
//!
//! Segment counts differ per scope, so names never collide whatever the entity types and
//! subtypes are called. Build names with [`EntityHook`], [`SubtypeHook`] and [`FieldHook`]
//! rather than by hand. Field normalisation adds two narrower scopes (see
//! [`EntityHook::NormalizeField`]).
//!
//! # The table
//!
//! `E` is an entity serialised as [`Entity`](crate::Entity); extra keys sit beside the
//! entity's own keys at the top level. "Veto" means the first handler error aborts the
//! operation and is returned to the caller; "isolated" means a failing handler is logged and
//! skipped. Every filter and collect hook vetoes: a failing handler never lets an operation
//! through unchanged (a sandboxed plugin's failure is first mapped by its hook class —
//! `corlith_plugin::FAILURE_TABLE` — so a class that may be skipped answers with the
//! unchanged payload instead of an error). Filters run **before** the write transaction opens (no locks are held while
//! extension code runs, so a handler may itself save entities); notifications run **after**
//! commit (they only ever see committed state). Nothing runs inside the transaction.
//!
//! | Hook (`entity.` + event) | Style | Payload → reply | Failure | When |
//! |---|---|---|---|---|
//! | `load` | filter chain | `{"entities": [E…], "originals": {translation id: E}}` (for each translation in the batch, the item it is a version of, as stored: a module keying on shared values or the item's id decides on it) → same; only the presentation (title, language and fields) of each entity is taken back — `id`, type, subtype, `status`, `owner_id`, revision and timestamps never change, so access decisions are unaffected (and should use `EntityService::get_raw`); adding, dropping or re-ordering entities discards the result | veto | after a read, once per scope per batch |
//! | `before_save` | filter chain | `E` + `original` (`E` or `null`) → `E`; a field whose values carry authority (`FieldType::load_may_rewrite` is `false`: formatted text, files, compositions) may only keep, reorder or drop items that were submitted or are stored — a new item is a validation error (the handler's value is not the saving principal's). The handler **may** change `title`, `status` (published) and `owner_id` (and the other fields) under the saving principal's save: no more than a plugin holding `entity:write` can do with its own host write, but a subscriber can publish or re-own what the principal saves (twelfth review C11) | veto | before the transaction |
//! | `normalize_field` | filter chain | `{entity_type, subtype, field, field_type, settings, value}` → same with `value` changed; held to the same rule as `before_save` | veto | before validation, per non-empty field |
//! | `validate` | collect | `E` + `original` + `errors` (core errors), and `"draft": true` when an unsaved edit (a working copy, a live preview) is checked like a save (`EntityService::check_draft`: nothing is written; a handler should report only what makes the values unfit to hold or show, not that they are incomplete) → `{"errors": {key: [msg…]}}` (additions only) | veto | before the transaction; for a draft, before it is stored or shown |
//! | `inserted` | notify | `E` | isolated | after commit (create) |
//! | `updated` | notify | `E` + `original` | isolated | after commit (update, revert, `set_null`) |
//! | `saved` | notify | `E` | isolated | after commit, after `inserted`/`updated` |
//! | `revision_created` | notify | `E` + `revision` | isolated | after commit, after `saved` |
//! | `revision_reverted` | notify | `E` + `revision` + `reverted_from` (the restored revision) | isolated | after commit, after `revision_created` |
//! | `before_delete` | veto check | `E` + `context` (the deleter's, from `EntityService::delete_with_context`; `null` otherwise) + `deleted_with` (the id of the entity whose deletion cascades to this one; `null` for that entity itself) (reply ignored) | veto | before the transaction, for every entity a delete removes, cascaded ones included |
//! | `deleted` | notify | `E` | isolated | after commit, per removed entity |
//! | `restrict_query` | collect | `{entity_type, subtype, query, context}` → `{"restrictions": [Restriction…]}` | veto (fail closed) | before a query runs |
//!
//! A pending version (a version under review) sends none of the notifications above, only
//! `entity.<type>.pending_saved` and `entity.<type>.<subtype>.pending_saved` after its commit:
//! `{entity_type, subtype, id}`, never its values. The broad `entity.pending_saved` carries them
//! and is for the kernel alone ([`HOOK_PENDING_SAVED`](crate::HOOK_PENDING_SAVED)).
//!
//! | Hook | Style | Payload | Failure | When |
//! |---|---|---|---|---|
//! | `subtype.created` / `updated` / `deleted` | notify | `{"subtype": Subtype, "original": Subtype or null}` | isolated | after commit (also after a config import) |
//! | `subtype.renamed` | notify | `{"subtype": new, "original": old}`; the subtype-scoped name uses the **old** subtype name | isolated | after commit |
//! | `field.created` / `updated` / `deleted` | notify | `{"entity_type", "subtype", "field": FieldDefinition, "original": FieldDefinition or null}` | isolated | after commit, after the subtype event |
//!
//! *Collect* hooks call every handler with the same payload and combine what they return,
//! so no handler can undo another's contribution: validation errors are only ever added,
//! and query restrictions are only ever ANDed (see [`Restriction`](crate::Restriction)).
//!
//! # Re-entrancy
//!
//! A handler may create, update or delete entities. Operations started from a handler count
//! as nested; beyond [`MAX_HOOK_DEPTH`] levels the nested operation fails with a plugin
//! error (a filter's failure then vetoes its outer operation; a notification's is
//! isolated). Depth is tracked per task: work a handler spawns onto another task starts
//! again at zero.

use std::future::Future;
use std::sync::Arc;

use corlith_core::{Error, HookBus, Identifier, Result};
use serde_json::Value;
use uuid::Uuid;

/// How deeply entity operations may nest through hook handlers.
pub const MAX_HOOK_DEPTH: u32 = 8;

tokio::task_local! {
    static DEPTH: u32;
}

/// Current nesting depth of entity operations on this task (0 outside any operation).
pub fn hook_depth() -> u32 {
    DEPTH.try_with(|depth| *depth).unwrap_or(0)
}

/// Run one entity operation one level deeper, refusing beyond [`MAX_HOOK_DEPTH`].
pub(crate) async fn nested<T>(operation: impl Future<Output = Result<T>>) -> Result<T> {
    let depth = hook_depth();
    if depth >= MAX_HOOK_DEPTH {
        return Err(Error::plugin(format!(
            "entity operations nested more than {MAX_HOOK_DEPTH} levels deep through hook \
             handlers"
        )));
    }
    DEPTH.scope(depth + 1, operation).await
}

/// The hooks of the entity lifecycle. See the [module docs](self) for the full table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityHook {
    Load,
    BeforeSave,
    /// Field value normalisation. Besides the three usual scopes it fires per field type
    /// ([`for_field_type`](Self::for_field_type)) and per field
    /// ([`for_field`](Self::for_field)), in the order: every entity, field type, entity
    /// type, subtype, field.
    NormalizeField,
    Validate,
    Inserted,
    Updated,
    Saved,
    RevisionCreated,
    RevisionReverted,
    BeforeDelete,
    Deleted,
    RestrictQuery,
}

impl EntityHook {
    pub const ALL: [Self; 12] = [
        Self::Load,
        Self::BeforeSave,
        Self::NormalizeField,
        Self::Validate,
        Self::Inserted,
        Self::Updated,
        Self::Saved,
        Self::RevisionCreated,
        Self::RevisionReverted,
        Self::BeforeDelete,
        Self::Deleted,
        Self::RestrictQuery,
    ];

    /// The event word, e.g. `saved`.
    pub const fn event(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::BeforeSave => "before_save",
            Self::NormalizeField => "normalize_field",
            Self::Validate => "validate",
            Self::Inserted => "inserted",
            Self::Updated => "updated",
            Self::Saved => "saved",
            Self::RevisionCreated => "revision_created",
            Self::RevisionReverted => "revision_reverted",
            Self::BeforeDelete => "before_delete",
            Self::Deleted => "deleted",
            Self::RestrictQuery => "restrict_query",
        }
    }

    /// The hook for every entity type, e.g. `entity.saved`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Load => "entity.load",
            Self::BeforeSave => "entity.before_save",
            Self::NormalizeField => "entity.normalize_field",
            Self::Validate => "entity.validate",
            Self::Inserted => "entity.inserted",
            Self::Updated => "entity.updated",
            Self::Saved => "entity.saved",
            Self::RevisionCreated => "entity.revision_created",
            Self::RevisionReverted => "entity.revision_reverted",
            Self::BeforeDelete => "entity.before_delete",
            Self::Deleted => "entity.deleted",
            Self::RestrictQuery => "entity.restrict_query",
        }
    }

    /// Whether a handler error aborts the operation (otherwise it is logged and skipped).
    pub const fn vetoes(self) -> bool {
        matches!(
            self,
            Self::BeforeSave | Self::Validate | Self::BeforeDelete | Self::RestrictQuery
        )
    }

    /// Whether the hook runs after the write commits (otherwise before it starts, or with
    /// no transaction at all for reads).
    pub const fn after_commit(self) -> bool {
        matches!(
            self,
            Self::Inserted
                | Self::Updated
                | Self::Saved
                | Self::RevisionCreated
                | Self::RevisionReverted
                | Self::Deleted
        )
    }

    /// e.g. `entity.content.saved`.
    pub fn for_type(self, entity_type: &Identifier) -> String {
        format!("entity.{entity_type}.{}", self.event())
    }

    /// e.g. `entity.content.article.saved`.
    pub fn for_subtype(self, entity_type: &Identifier, subtype: &Identifier) -> String {
        format!("entity.{entity_type}.{subtype}.{}", self.event())
    }

    /// e.g. `entity.content.article.body.normalize_field`.
    pub fn for_field(
        self,
        entity_type: &Identifier,
        subtype: &Identifier,
        field: &Identifier,
    ) -> String {
        format!("entity.{entity_type}.{subtype}.{field}.{}", self.event())
    }

    /// e.g. `field_type.text.normalize_field`.
    pub fn for_field_type(self, field_type: &Identifier) -> String {
        format!("field_type.{field_type}.{}", self.event())
    }

    /// The three scoped names, broad to narrow.
    pub fn scoped(self, entity_type: &Identifier, subtype: &Identifier) -> [String; 3] {
        [
            self.name().to_owned(),
            self.for_type(entity_type),
            self.for_subtype(entity_type, subtype),
        ]
    }
}

/// Subtype lifecycle notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubtypeHook {
    Created,
    Updated,
    Deleted,
    Renamed,
}

impl SubtypeHook {
    pub const ALL: [Self; 4] = [Self::Created, Self::Updated, Self::Deleted, Self::Renamed];

    pub const fn event(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }

    /// e.g. `subtype.created`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Created => "subtype.created",
            Self::Updated => "subtype.updated",
            Self::Deleted => "subtype.deleted",
            Self::Renamed => "subtype.renamed",
        }
    }

    /// e.g. `subtype.content.created`.
    pub fn for_type(self, entity_type: &Identifier) -> String {
        format!("subtype.{entity_type}.{}", self.event())
    }

    /// e.g. `subtype.content.article.created`.
    pub fn for_subtype(self, entity_type: &Identifier, subtype: &Identifier) -> String {
        format!("subtype.{entity_type}.{subtype}.{}", self.event())
    }

    pub fn scoped(self, entity_type: &Identifier, subtype: &Identifier) -> [String; 3] {
        [
            self.name().to_owned(),
            self.for_type(entity_type),
            self.for_subtype(entity_type, subtype),
        ]
    }
}

/// Field definition lifecycle notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldHook {
    Created,
    Updated,
    Deleted,
}

impl FieldHook {
    pub const ALL: [Self; 3] = [Self::Created, Self::Updated, Self::Deleted];

    pub const fn event(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
        }
    }

    /// e.g. `field.created`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Created => "field.created",
            Self::Updated => "field.updated",
            Self::Deleted => "field.deleted",
        }
    }

    /// e.g. `field.content.created`.
    pub fn for_type(self, entity_type: &Identifier) -> String {
        format!("field.{entity_type}.{}", self.event())
    }

    /// e.g. `field.content.article.created`.
    pub fn for_subtype(self, entity_type: &Identifier, subtype: &Identifier) -> String {
        format!("field.{entity_type}.{subtype}.{}", self.event())
    }

    pub fn scoped(self, entity_type: &Identifier, subtype: &Identifier) -> [String; 3] {
        [
            self.name().to_owned(),
            self.for_type(entity_type),
            self.for_subtype(entity_type, subtype),
        ]
    }
}

/// Thread `value` through every handler of every hook in `names`; the first error vetoes.
pub(crate) async fn filter_veto(
    bus: &HookBus,
    names: &[String],
    mut value: Value,
) -> Result<Value> {
    for name in names {
        value = bus.try_filter(name, value).await?;
    }
    Ok(value)
}

/// Notify every handler of every hook in `names`; failures are logged by the bus. On a closed
/// bus (its application gone) the notification reaches no one and is lost — what a handler
/// would have done after the change (a cache invalidated, the search index queued, an address
/// generated, a plugin told) is not done — so each lost one is logged as an error, naming the
/// hook (forty-fourth review AK2).
pub(crate) async fn notify(bus: &HookBus, names: &[String], payload: &Value) {
    for name in names {
        if bus.dispatch_checked(name, payload).await.is_err() {
            bus.note_lost();
            tracing::error!(
                hook = %name,
                id = %payload.get("id").unwrap_or(&serde_json::Value::Null),
                "a change was committed after its application's hooks closed: this notification is lost"
            );
        }
    }
}

/// The after-commit notifications of one change, from the moment its commit is awaited until the
/// last is sent. Dropped before [`done`](Self::done) — the task was cancelled (a job's handler
/// aborted, a request dropped) while the commit was awaited or while the notifications were sent
/// — it logs that they are lost and counts them on the bus ([`HookBus::lost`]; forty-fifth review
/// AL11), as a closed bus's lost ones are. Made only by [`committing`], so no change is ever
/// committed without it (forty-seventh review AN8).
#[must_use]
pub(crate) struct Notifying {
    bus: Arc<HookBus>,
    what: &'static str,
    id: Uuid,
    /// The commit was answered: the change is stored. Until then only the database knows.
    committed: bool,
    done: bool,
}

/// Await `commit`, the commit of a change (`what`) of entity `id`, under the guard of its
/// notifications: created before the commit is awaited, so a task cancelled inside it — when the
/// database may have stored the change already — leaves a trace too; a commit that failed has
/// nothing to notify.
pub(crate) async fn committing(
    bus: &Arc<HookBus>,
    what: &'static str,
    id: Uuid,
    commit: impl Future<Output = Result<()>>,
) -> Result<Notifying> {
    let mut notifying = Notifying {
        bus: Arc::clone(bus),
        what,
        id,
        committed: false,
        done: false,
    };
    match commit.await {
        Ok(()) => {
            notifying.committed = true;
            Ok(notifying)
        }
        Err(error) => {
            notifying.done();
            Err(error)
        }
    }
}

impl Notifying {
    /// Every notification was sent (or there is none to send).
    pub(crate) fn done(mut self) {
        self.done = true;
    }
}

impl Drop for Notifying {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        self.bus.note_lost();
        if self.committed {
            tracing::error!(
                id = %self.id,
                change = self.what,
                "a change was committed but its task was cancelled before every after-commit notification was sent: the rest are lost"
            );
        } else {
            tracing::error!(
                id = %self.id,
                change = self.what,
                "a task was cancelled while its change was being committed: whether the change is stored is not known here, and if it is, its after-commit notifications are lost"
            );
        }
    }
}

/// Call every handler of every hook in `names` with the same payload and return their
/// replies; the first handler error is returned instead, and so is a closed bus.
pub(crate) async fn collect(
    bus: &HookBus,
    names: &[String],
    payload: &Value,
) -> Result<Vec<Value>> {
    // A closed bus has lost its handlers: collecting nothing would let a restricted query or
    // an unvalidated save through, so it fails closed instead — checked for each scope after
    // its handlers were copied, so a bus closing between two scopes is caught too (forty-fifth
    // review AL9).
    let mut replies = Vec::new();
    for name in names {
        for outcome in bus.dispatch_checked(name, payload).await? {
            replies.push(outcome.result?);
        }
    }
    Ok(replies)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use corlith_core::handler_fn;
    use serde_json::json;

    use super::*;

    fn name(s: &str) -> Identifier {
        Identifier::new(s).expect("valid")
    }

    #[tokio::test]
    async fn a_closed_bus_vetoes_instead_of_collecting_nothing() {
        let bus = HookBus::new();
        let names = vec!["entity.restrict_query".to_owned()];
        assert!(
            collect(&bus, &names, &json!({}))
                .await
                .expect("open")
                .is_empty()
        );
        bus.close();
        assert!(collect(&bus, &names, &json!({})).await.is_err());
        assert!(filter_veto(&bus, &names, json!({})).await.is_err());
    }

    #[test]
    fn names_follow_one_scheme_and_never_collide() {
        let (t, b, f) = (name("content"), name("article"), name("body"));
        let mut seen = BTreeSet::new();
        for hook in EntityHook::ALL {
            let [general, by_type, by_subtype] = hook.scoped(&t, &b);
            assert_eq!(general, format!("entity.{}", hook.event()));
            assert_eq!(by_type, format!("entity.content.{}", hook.event()));
            assert_eq!(
                by_subtype,
                format!("entity.content.article.{}", hook.event())
            );
            for each in [general, by_type, by_subtype] {
                assert!(seen.insert(each));
            }
        }
        for hook in SubtypeHook::ALL {
            let [general, by_type, by_subtype] = hook.scoped(&t, &b);
            assert_eq!(general, format!("subtype.{}", hook.event()));
            assert_eq!(by_type, format!("subtype.content.{}", hook.event()));
            assert_eq!(
                by_subtype,
                format!("subtype.content.article.{}", hook.event())
            );
            for each in [general, by_type, by_subtype] {
                assert!(seen.insert(each));
            }
        }
        for hook in FieldHook::ALL {
            let [general, by_type, by_subtype] = hook.scoped(&t, &b);
            assert_eq!(general, format!("field.{}", hook.event()));
            assert_eq!(by_type, format!("field.content.{}", hook.event()));
            assert_eq!(
                by_subtype,
                format!("field.content.article.{}", hook.event())
            );
            for each in [general, by_type, by_subtype] {
                assert!(seen.insert(each));
            }
        }
        assert_eq!(
            EntityHook::NormalizeField.for_field(&t, &b, &f),
            "entity.content.article.body.normalize_field"
        );
        assert_eq!(
            EntityHook::NormalizeField.for_field_type(&name("text")),
            "field_type.text.normalize_field"
        );
        assert_eq!(crate::HOOK_BEFORE_SAVE, EntityHook::BeforeSave.name());
        assert_eq!(crate::HOOK_SAVED, EntityHook::Saved.name());
        assert_eq!(crate::HOOK_DELETED, EntityHook::Deleted.name());
    }

    #[test]
    fn veto_and_placement_flags_match_the_table() {
        let vetoing: Vec<&str> = EntityHook::ALL
            .iter()
            .filter(|hook| hook.vetoes())
            .map(|hook| hook.event())
            .collect();
        assert_eq!(
            vetoing,
            ["before_save", "validate", "before_delete", "restrict_query"]
        );
        let after: Vec<&str> = EntityHook::ALL
            .iter()
            .filter(|hook| hook.after_commit())
            .map(|hook| hook.event())
            .collect();
        assert_eq!(
            after,
            [
                "inserted",
                "updated",
                "saved",
                "revision_created",
                "revision_reverted",
                "deleted"
            ]
        );
        assert!(
            EntityHook::ALL
                .iter()
                .all(|hook| !(hook.vetoes() && hook.after_commit()))
        );
    }

    #[tokio::test]
    async fn depth_is_bounded_and_scoped_to_the_task() {
        assert_eq!(hook_depth(), 0);
        fn dive(levels: u32) -> std::pin::Pin<Box<dyn Future<Output = Result<u32>> + Send>> {
            Box::pin(nested(async move {
                if levels == 0 {
                    Ok(hook_depth())
                } else {
                    dive(levels - 1).await
                }
            }))
        }
        assert_eq!(
            dive(MAX_HOOK_DEPTH - 1).await.expect("within"),
            MAX_HOOK_DEPTH
        );
        assert!(matches!(dive(MAX_HOOK_DEPTH).await, Err(Error::Plugin(_))));
        assert_eq!(hook_depth(), 0);
    }

    #[tokio::test]
    async fn runners_veto_isolate_and_collect() {
        let bus = HookBus::new();
        bus.register(
            "a",
            "ok",
            0,
            handler_fn(|v: Value| async move { Ok(json!(v.as_i64().unwrap_or(0) + 1)) }),
        );
        bus.register(
            "b",
            "broken",
            0,
            handler_fn(|_| async { Err(Error::plugin("no")) }),
        );
        let both = ["a".to_owned(), "b".to_owned()];
        assert!(filter_veto(&bus, &both, json!(1)).await.is_err());
        assert_eq!(
            filter_veto(&bus, &both[..1], json!(1)).await.expect("ok"),
            json!(2)
        );
        assert!(collect(&bus, &both, &json!(1)).await.is_err());
        assert_eq!(
            collect(&bus, &both[..1], &json!(1)).await.expect("ok"),
            [json!(2)]
        );
        notify(&bus, &both, &json!(1)).await;
    }
}
