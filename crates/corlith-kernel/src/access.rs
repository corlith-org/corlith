//! Entity access: the single place that decides whether a principal may view, create,
//! update or delete an entity, and that keeps the per-subtype permissions (and the role
//! grants of them) in step with the subtypes that exist.
//!
//! # Permissions
//!
//! For every entity type: `<type>.view_published`, `<type>.view_unpublished`. For every
//! subtype: `<type>.<subtype>.create`, `.edit_own`, `.edit_any`, `.delete_own`,
//! `.delete_any`, `.translate_own`, `.translate_any`. They are declared by provider
//! [`PERMISSION_PROVIDER`], at boot and
//! whenever a subtype is created, renamed or deleted (a deleted subtype's grants are
//! revoked; a renamed subtype's grants move with it).
//!
//! # One rule, two forms
//!
//! [`Grants`] holds the rule. For one entity it answers yes or no
//! ([`Grants::permitted`]); for a list it produces the equivalent [`Restriction`]
//! ([`Grants::view_restriction`]), which the kernel's handler of `entity.restrict_query`
//! ANDs onto every query that carries a principal ([`query_context`]). So the admin lists,
//! the public site and anything else that lists entities for a principal are filtered in
//! the database, by the same rule, and the reported totals count exactly the visible rows.
//! A query with no (or an unrecognised) context matches nothing: forgetting the context
//! fails closed. Plugin `entity-query` calls carry [`plugin_context`]: the plugin's
//! `entity:read:<type>` capability is its access (documented in the plugin guide), but
//! every other restriction handler (multi-tenancy, a plugin's own) still applies.
//!
//! # Decision on one entity
//!
//! Always on the entity *as stored* ([`EntityService::get_raw`]), never on a copy a `load`
//! handler has altered. Role permissions first; then, for viewing, the restricted query
//! must still return the entity (so a `restrict_query` handler hides it from detail pages
//! as well as from lists); then the access hooks ([`access_hooks`]) run, *deny wins*:
//! every handler is called, and a reply with `allowed: false` or a failing handler denies.
//! No handler can turn a refusal into an allow.
//!
//! # Translations: decided on the original as well
//!
//! A translation is a version of an item, not an item of its own (thirteenth review D1, D2,
//! D3, D5, D23). Every decision on a translation is made on its original as well as on the
//! translation, for the same principal, and a refusal on either wins:
//!
//! * the principal must be able to **view the original** — role permissions, the restricted
//!   query and the access hooks, exactly as for the original itself — whatever is done to the
//!   translation. So a translation is never visible, editable or completed where its original
//!   is not: unpublishing (or deleting) an original takes its translations out of public view
//!   at once, and a translator sees nothing of an unpublished original, its translations
//!   included, unless they may view unpublished items (`<type>.view_unpublished`, or edit or
//!   delete rights on the original). Sites whose translators work before publication grant
//!   them `<type>.view_unpublished`.
//! * changing, adding or deleting a translation is **a change of the item**: the original's
//!   own `update` access hooks are asked (deny wins), as well as the hooks for the translation.
//! * the access hooks of a translation receive `original` (the original as stored) besides
//!   `entity` (the translation as stored, with its `language`), so a module keyed on an item's
//!   id or its shared values can decide.
//! * "own" (`edit_own`, `delete_own`, `translate_own`) is decided by the **original's current
//!   owner**, never by the owner copied into the translation when it was made.
//! * only someone who may **edit the original** may publish a translation of an unpublished
//!   original (a translation published that way shows once the original is published).
//! * in lists, a translation row is returned only when its original passes the same
//!   restrictions ([`corlith_entity::Restriction`]).
//!
//! # Deleting
//!
//! Deletes pass the principal's context ([`query_context`]) to `before_delete`, and the
//! kernel's `before_delete` handler authorizes the deletion of *every* entity removed,
//! including those removed by a `cascade` reference. `set_null` referrers are saved without
//! the reference even when the principal could not edit them: clearing a reference to an
//! entity the principal may delete changes nothing else, and requiring edit rights would
//! let any author block deletions by referencing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::boxed::Boxed;
use crate::governance::{Actor, Governance, STRUCTURE_ADMINISTER, Target as AuditTarget};
use crate::plugins::Plugins;
use corlith_auth::Principal;
use corlith_core::{
    Error, HookBus, Identifier, Opaque, Permission, PermissionRegistry, Result, Text,
    ValidationErrors, handler_fn, msg,
};
use corlith_display::Presentation;
use corlith_entity::{
    Entity, EntityData, EntityHook, EntityQuery, EntityService, EntityTypeDef, Group, GroupBy,
    Grouping, NewEntity, Page, Restriction, Subtype, SubtypeStore,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::{OnceLock, Weak};
use uuid::Uuid;

/// Broad access hook (compiled-in modules only; plugins subscribe to the typed forms of
/// [`access_hooks`]). Payload: `{ operation, entity_type, subtype, entity (as stored, or
/// null on create), account (or null), roles, allowed: true }`. Reply `allowed: false`
/// (or fail) to deny; anything else is ignored.
pub const HOOK_ENTITY_ACCESS: &str = "entity.access";
/// The event name of the access hooks (`entity.<type>.access`, `entity.<type>.<subtype>.access`).
pub const ACCESS_EVENT: &str = "access";
/// Provider of the dynamic entity permissions.
pub const PERMISSION_PROVIDER: &str = "entity_access";
/// Most items of one kind that are decided on one by one for the references that lead to them
/// ([`EntityAccess::reach`]).
pub const MAX_REACHED: u32 = corlith_entity::MAX_LIMIT;
/// Hook provider of the kernel's own entity handlers.
pub const HOOK_PROVIDER: &str = crate::module::KERNEL_PROVIDER;

/// The one answer for an entity that is not there and for one the principal may not view:
/// the same error, naming neither the id nor the type, from every door (twenty-third review
/// P2: a hidden item and a missing id were told apart by their messages).
pub fn unseen() -> Error {
    Error::not_found("entity")
}

/// The access hooks for an entity of `subtype`, broad to narrow.
pub fn access_hooks(entity_type: &Identifier, subtype: &Identifier) -> [String; 3] {
    [
        HOOK_ENTITY_ACCESS.to_owned(),
        format!("entity.{entity_type}.{ACCESS_EVENT}"),
        format!("entity.{entity_type}.{subtype}.{ACCESS_EVENT}"),
    ]
}

tokio::task_local! {
    /// The decisions already made in this request ([`EntityAccess::deciding_once`]).
    static DECIDED: std::cell::RefCell<Vec<(Decided, bool)>>;
}

/// One question decided in a request, keyed by everything the decision reads from its caller:
/// who asked, which decision, the target's facts as given (type, subtype, owner, published) and
/// the entity itself, every field of it, as given — so a copy that differs in anything (its
/// status, fields, subtype, dates, pending version) is another question, decided again
/// (twenty-fifth review R1: a `status = false` copy of a published row was answered from the
/// row's decision). What a decision reads outside its input — the time, other tables, plugin
/// state — is read once per request.
#[derive(Debug, PartialEq)]
struct Decided {
    principal: Principal,
    what: &'static str,
    operation: Operation,
    entity_type: Identifier,
    subtype: Identifier,
    owner: Option<Uuid>,
    published: bool,
    language: String,
    entity: Entity,
}

impl Decided {
    /// The question `what` about `entity`, as `target` presents it.
    fn of(
        principal: &Principal,
        what: &'static str,
        operation: Operation,
        target: &Target<'_>,
        entity: &Entity,
        language: &str,
    ) -> Self {
        Self {
            principal: principal.clone(),
            what,
            operation,
            entity_type: target.entity_type.clone(),
            subtype: target.subtype.clone(),
            owner: target.owner,
            published: target.published,
            language: language.to_owned(),
            entity: entity.clone(),
        }
    }
}

/// `decide`, or its answer if exactly the same question was decided before in this request
/// (inside [`EntityAccess::deciding_once`] only; elsewhere always decided). An item never
/// saved (a nil id: no stored row it could be the same as) is always decided.
async fn once<F>(key: impl FnOnce() -> Decided, decide: F) -> Result<bool>
where
    F: std::future::Future<Output = Result<bool>>,
{
    let key = asked(key);
    if let Some(answer) = key.as_ref().and_then(recalled) {
        return Ok(answer);
    }
    let answer = decide.await?;
    remember(key, answer);
    Ok(answer)
}

/// The question `key` makes, where answers are kept for it (see [`once`]).
fn asked(key: impl FnOnce() -> Decided) -> Option<Decided> {
    DECIDED.try_with(|_| ()).ok()?;
    Some(key()).filter(|key| !key.entity.id.is_nil())
}

/// The answer this request has to exactly the question `key`.
fn recalled(key: &Decided) -> Option<bool> {
    DECIDED
        .try_with(|decided| {
            let decided = decided.borrow();
            let found = decided.iter().find(|(asked, _)| asked == key);
            found.map(|(_, answer)| *answer)
        })
        .ok()
        .flatten()
}

/// Keep `answer` to the question `key`, if there is one, for the rest of the request.
fn remember(key: Option<Decided>, answer: bool) {
    if let Some(key) = key {
        let _ = DECIDED.try_with(|decided| decided.borrow_mut().push((key, answer)));
    }
}

/// What is being done to an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    View,
    Create,
    Update,
    Delete,
}

/// Per-subtype actions, in declaration order.
pub const SUBTYPE_ACTIONS: [&str; 7] = [
    "create",
    "edit_own",
    "edit_any",
    "delete_own",
    "delete_any",
    "translate_own",
    "translate_any",
];

/// `language.<key>.translate`: translating into the language `language` (with a subtype's
/// `translate_own` / `translate_any`). The key is the code with `-` as `_` (codes are lower
/// case and never contain `_`, so the key names one code).
pub fn translate_permission(language: &str) -> String {
    format!(
        "{}.{}.translate",
        crate::language::PERMISSION_PREFIX,
        crate::language::code::key(language)
    )
}

/// The language a [`translate_permission`] names, if `permission` is one.
pub fn translated_language(permission: &str) -> Option<String> {
    permission
        .strip_prefix(crate::language::PERMISSION_PREFIX)?
        .strip_prefix('.')?
        .strip_suffix(".translate")
        .filter(|key| !key.is_empty() && !key.contains('.'))
        .map(|key| key.replace('_', "-"))
}

/// `<type>.<subtype>.<action>`.
pub fn subtype_permission(entity_type: &str, subtype: &str, action: &str) -> String {
    format!("{entity_type}.{subtype}.{action}")
}

/// `<type>.view_published` or `<type>.view_unpublished`.
pub fn view_permission(entity_type: &str, published: bool) -> String {
    let which = if published {
        "published"
    } else {
        "unpublished"
    };
    format!("{entity_type}.view_{which}")
}

/// The refusal of a change of `original`'s versions in `language` ([`EntityAccess::authorize_versions`]).
fn refused_versions(
    principal: &Principal,
    original: &Entity,
    language: &str,
    operation: Operation,
) -> Error {
    if !principal.is_authenticated() {
        return Error::Unauthenticated;
    }
    let subtype = original.subtype.as_str();
    Error::access_denied(
        Text::from(match operation {
            Operation::Delete => msg!("kernel-access-refused-delete", subtype = subtype),
            _ => msg!(
                "kernel-access-refused-translate",
                subtype = subtype,
                language = language
            ),
        })
        .current(),
    )
}

/// Why publishing a translation of an unpublished item is refused, in the language of the
/// request.
fn publish_translation_refused() -> String {
    Text::from(msg!("kernel-access-publish-translation")).current()
}

/// The permissions declared for an entity type (none for account cards: no grant reaches
/// them, see [`Grants::permitted`]).
pub fn type_permissions(def: &EntityTypeDef) -> Vec<Permission> {
    if corlith_core::is_closed_entity_type(def.name.as_str()) {
        return Vec::new();
    }
    vec![
        Permission::new(
            PERMISSION_PROVIDER,
            view_permission(def.name.as_str(), true),
            msg!("kernel-access-view-published", label = def.label.as_str()),
        ),
        Permission::new(
            PERMISSION_PROVIDER,
            view_permission(def.name.as_str(), false),
            msg!("kernel-access-view-unpublished", label = def.label.as_str()),
        )
        .description(msg!("kernel-access-view-unpublished-description")),
    ]
}

/// The permissions declared for a subtype (none for the account card's).
pub fn subtype_permissions(subtype: &Subtype) -> Vec<Permission> {
    if corlith_core::is_closed_entity_type(subtype.entity_type.as_str()) {
        return Vec::new();
    }
    let label = subtype.label.as_str();
    let titles = [
        msg!("kernel-access-subtype-create", subtype = label),
        msg!("kernel-access-subtype-edit-own", subtype = label),
        msg!("kernel-access-subtype-edit-any", subtype = label),
        msg!("kernel-access-subtype-delete-own", subtype = label),
        msg!("kernel-access-subtype-delete-any", subtype = label),
        msg!("kernel-access-subtype-translate-own", subtype = label),
        msg!("kernel-access-subtype-translate-any", subtype = label),
    ];
    SUBTYPE_ACTIONS
        .iter()
        .zip(titles)
        .map(|(action, title)| {
            Permission::new(
                PERMISSION_PROVIDER,
                subtype_permission(subtype.entity_type.as_str(), subtype.name.as_str(), action),
                title,
            )
        })
        .collect()
}

/// The facts an access decision needs about the target.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub entity_type: &'a Identifier,
    pub subtype: &'a Identifier,
    pub owner: Option<Uuid>,
    pub published: bool,
    /// The entity itself, as stored (absent on create).
    pub entity: Option<&'a Entity>,
}

impl<'a> Target<'a> {
    pub fn entity(entity: &'a Entity) -> Self {
        Self {
            entity_type: &entity.entity_type,
            subtype: &entity.subtype,
            owner: entity.owner_id,
            published: entity.status,
            entity: Some(entity),
        }
    }

    pub fn new_entity(entity_type: &'a Identifier, subtype: &'a Identifier) -> Self {
        Self {
            entity_type,
            subtype,
            owner: None,
            published: false,
            entity: None,
        }
    }
}

/// `context` of a query run for `principal` on `entity_type`: what the kernel's
/// `restrict_query` handler needs (the account, roles and the principal's permissions on
/// this entity type only). Handlers of other modules and plugins see it too.
pub fn query_context(principal: &Principal, entity_type: &Identifier) -> Value {
    let prefix = format!("{entity_type}.");
    // The languages one may translate into decide which translations one may see too.
    let permissions: Vec<&String> = principal
        .permissions
        .iter()
        .filter(|permission| {
            permission.starts_with(&prefix) || translated_language(permission).is_some()
        })
        .collect();
    json!({
        "kind": "principal",
        "account": principal.user_id(),
        "roles": principal.roles,
        "admin": principal.is_admin,
        // Whoever may open the administration: nothing a plugin's gate closes is closed to them.
        "backstage": principal.can("admin.access"),
        "permissions": permissions,
    })
}

/// `context` of a plugin's `entity-query` call: its capability is its access.
pub fn plugin_context(plugin: &Identifier) -> Value {
    json!({ "kind": "plugin", "plugin": plugin })
}

/// Have a delete with `context` (a [`query_context`]) made through `plugin`: every entity it
/// removes must also be of a type the plugin may write.
pub(crate) fn through_plugin(context: &mut Value, plugin: &Identifier) {
    if let Value::Object(context) = context {
        context.insert("through".to_owned(), json!(plugin));
    }
}

/// What a principal holds, as far as entity access is concerned: the one access rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Grants {
    pub account: Option<Uuid>,
    pub admin: bool,
    pub permissions: BTreeSet<String>,
}

impl Grants {
    pub fn of(principal: &Principal) -> Self {
        Self {
            account: principal.user_id(),
            admin: principal.is_admin,
            permissions: principal.permissions.clone(),
        }
    }

    /// From a [`query_context`]; `None` unless it is one (fail closed).
    pub fn from_context(context: &Value) -> Option<Self> {
        if context.get("kind")?.as_str()? != "principal" {
            return None;
        }
        let account = match context.get("account")? {
            Value::Null => None,
            Value::String(id) => Some(Uuid::parse_str(id).ok()?),
            _ => return None,
        };
        let permissions = context
            .get("permissions")?
            .as_array()?
            .iter()
            .map(|permission| permission.as_str().map(str::to_owned))
            .collect::<Option<BTreeSet<String>>>()?;
        Some(Self {
            account,
            admin: context.get("admin")?.as_bool()?,
            permissions,
        })
    }

    pub fn can(&self, permission: &str) -> bool {
        self.admin || self.permissions.contains(permission)
    }

    /// Whether role permissions allow `operation` on `target`.
    ///
    /// A translation (a row whose `translation_of` names an original) is the item in one
    /// language: whoever may edit or delete the item may edit or delete it, and so may a
    /// translator of that language ([`can_translate`](Self::can_translate)), who may also see
    /// it. A translator never gains anything on the original.
    pub fn permitted(&self, operation: Operation, target: &Target<'_>) -> bool {
        let (entity_type, subtype) = (target.entity_type.as_str(), target.subtype.as_str());
        // Account cards are read and written by their own module only, by its own rules
        // (`crate::cards`): no grant reaches them, the administrator flag included.
        if corlith_core::is_closed_entity_type(entity_type) {
            return false;
        }
        let can = |action: &str| self.can(&subtype_permission(entity_type, subtype, action));
        let own = self.account.is_some() && self.account == target.owner;
        let translator = target.entity.is_some_and(|entity| {
            entity.is_translation()
                && self.can_translate(
                    target.entity_type,
                    target.subtype,
                    target.owner,
                    &entity.language,
                )
        });
        match operation {
            Operation::Create => can("create"),
            Operation::Update => can("edit_any") || (own && can("edit_own")) || translator,
            Operation::Delete => can("delete_any") || (own && can("delete_own")) || translator,
            // Whoever may edit or delete an item may also see it (so it can be listed).
            Operation::View => {
                self.can(&view_permission(entity_type, false))
                    || (target.published && self.can(&view_permission(entity_type, true)))
                    || can("edit_any")
                    || can("delete_any")
                    || (own && (can("edit_own") || can("delete_own")))
                    || translator
            }
        }
    }

    /// Whether these grants translate items of `subtype` owned by `owner` into `language`: the
    /// subtype's `translate_any` (or `translate_own` for one's own items) and the language's
    /// [`translate_permission`].
    pub fn can_translate(
        &self,
        entity_type: &Identifier,
        subtype: &Identifier,
        owner: Option<Uuid>,
        language: &str,
    ) -> bool {
        let can = |action: &str| {
            self.can(&subtype_permission(
                entity_type.as_str(),
                subtype.as_str(),
                action,
            ))
        };
        let own = self.account.is_some() && self.account == owner;
        (can("translate_any") || (own && can("translate_own")))
            && self.can(&translate_permission(language))
    }

    /// The languages these grants translate into (from the held [`translate_permission`]s).
    fn translated_languages(&self) -> Vec<String> {
        self.permissions
            .iter()
            .filter_map(|permission| translated_language(permission))
            .collect()
    }

    /// The set form of [`permitted`](Self::permitted) for viewing entities of
    /// `entity_type` in `subtypes` (every stored subtype of the type): `None` when every
    /// entity is visible, otherwise a restriction matching exactly the visible ones.
    pub fn view_restriction(
        &self,
        entity_type: &Identifier,
        subtypes: &[Identifier],
    ) -> Option<Restriction> {
        let entity_type = entity_type.as_str();
        // No principal lists account cards (see `permitted`).
        if corlith_core::is_closed_entity_type(entity_type) {
            return Some(Restriction::AnyOf(Vec::new()));
        }
        if self.can(&view_permission(entity_type, false)) {
            return None;
        }
        let mut visible = Vec::new();
        if self.can(&view_permission(entity_type, true)) {
            visible.push(Restriction::Status(true));
        }
        for subtype in subtypes {
            let can =
                |action: &str| self.can(&subtype_permission(entity_type, subtype.as_str(), action));
            if can("edit_any") || can("delete_any") {
                visible.push(Restriction::Subtypes(vec![subtype.clone()]));
                continue;
            } else if let Some(account) = self.account
                && (can("edit_own") || can("delete_own"))
            {
                // "Own" is the item's current owner: an original's own, a translation's
                // original's (its stored owner is the one it was added under; thirteenth review
                // D23, the list form: fourteenth review E12).
                visible.push(Restriction::AllOf(vec![
                    Restriction::Subtypes(vec![subtype.clone()]),
                    Restriction::AnyOf(vec![
                        Restriction::AllOf(vec![
                            Restriction::Translation(false),
                            Restriction::Owner(account),
                        ]),
                        Restriction::Original(Box::new(Restriction::Owner(account))),
                    ]),
                ]));
            }
            // A translator sees the translations into their languages (`permitted`'s set form;
            // the original must be visible as well, which the entity query adds).
            let languages = self.translated_languages();
            if self.admin || languages.is_empty() {
                continue;
            }
            let translations = vec![
                Restriction::Subtypes(vec![subtype.clone()]),
                Restriction::Translation(true),
                Restriction::Languages(languages),
            ];
            if can("translate_any") {
                visible.push(Restriction::AllOf(translations));
            } else if let Some(account) = self.account
                && can("translate_own")
            {
                // "Own" is the original's current owner (thirteenth review D23).
                let mut own = translations;
                own.push(Restriction::Original(Box::new(Restriction::Owner(account))));
                visible.push(Restriction::AllOf(own));
            }
        }
        // An empty `any_of` matches nothing.
        Some(Restriction::AnyOf(visible))
    }
}

/// The kernel's `entity.restrict_query` reply for `payload`.
async fn restrict_reply(subtypes: &SubtypeStore, payload: &Value) -> Result<Value> {
    let nothing = || json!({ "restrictions": [Restriction::AnyOf(Vec::new())] });
    let context = payload.get("context").unwrap_or(&Value::Null);
    if context.get("kind").and_then(Value::as_str) == Some("plugin") {
        return Ok(json!({ "restrictions": [] }));
    }
    let Some(grants) = Grants::from_context(context) else {
        return Ok(nothing());
    };
    let Some(entity_type) = payload
        .get("entity_type")
        .and_then(Value::as_str)
        .and_then(|name| Identifier::new(name).ok())
    else {
        return Ok(nothing());
    };
    let names: Vec<Identifier> = subtypes
        .list(&entity_type)
        .await?
        .into_iter()
        .map(|subtype| subtype.name)
        .collect();
    let restrictions: Vec<Restriction> = grants
        .view_restriction(&entity_type, &names)
        .into_iter()
        .collect();
    Ok(json!({ "restrictions": restrictions }))
}

/// What a principal changes when updating an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityEdit {
    pub title: String,
    pub published: bool,
    pub fields: serde_json::Map<String, Value>,
}

/// Permission-checked entity operations and the subtype lifecycle.
#[derive(Debug, Clone)]
pub struct EntityAccess {
    inner: Opaque<Inner>,
}

#[derive(Debug)]
struct Inner {
    hooks: Arc<HookBus>,
    registry: Arc<PermissionRegistry>,
    governance: Governance,
    entities: EntityService,
    /// Serializes permission (re)declaration so concurrent subtype changes cannot interleave.
    sync: Arc<tokio::sync::Mutex<()>>,
    /// The plugins whose capabilities authorize plugin deletes ([`Self::attach_plugins`]).
    plugins: OnceLock<Weak<Plugins>>,
    /// The site's languages: new items are written in the site language
    /// ([`Self::attach_languages`]).
    languages: OnceLock<crate::language::LanguageService>,
    /// The entry forms: a revert writes only what the form offers ([`Self::attach_display`]).
    display: OnceLock<crate::display::DisplayService>,
    /// The review stages: saves of staged content types go through them
    /// ([`Self::attach_stages`]).
    stages: OnceLock<crate::stages::StageService>,
}

/// How a new item is made ([`EntityAccess::create_made`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Made<'a> {
    /// The log of its first revision, which says a date or an owner given to it.
    pub log: &'a str,
    /// When it was made, if not now.
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub owner: Option<Uuid>,
    /// Its id, when it is brought from a preview of this site; else a new one.
    pub id: Option<Uuid>,
}

impl EntityAccess {
    pub fn new(
        hooks: Arc<HookBus>,
        registry: Arc<PermissionRegistry>,
        governance: Governance,
        entities: EntityService,
    ) -> Self {
        Self {
            inner: Opaque::new(Inner {
                hooks,
                registry,
                governance,
                entities,
                sync: Arc::new(tokio::sync::Mutex::new(())),
                plugins: OnceLock::new(),
                languages: OnceLock::new(),
                display: OnceLock::new(),
                stages: OnceLock::new(),
            }),
        }
    }

    fn subtypes(&self) -> &SubtypeStore {
        self.inner.entities.subtypes()
    }

    pub(crate) fn registry(&self) -> &Arc<PermissionRegistry> {
        &self.inner.registry
    }

    /// Serializes permission (re)declaration with subtype changes.
    pub(crate) async fn sync_guard(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.sync.lock().await
    }

    /// Register the kernel's entity handlers: `entity.restrict_query` (the list form of
    /// the access rule) and `entity.before_delete` (every entity a principal's delete removes,
    /// cascaded ones included, must be deletable by that principal).
    ///
    /// The handlers hold this service, which holds the bus they are registered on; the
    /// application context closes the bus when it is dropped, which breaks that cycle (see
    /// [`AppContext`](crate::AppContext)).
    pub fn register_hooks(&self) {
        let access = self.clone();
        self.inner.hooks.register(
            EntityHook::RestrictQuery.name(),
            HOOK_PROVIDER,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let access = access.clone();
                async move { restrict_reply(access.subtypes(), &payload).await }
            }),
        );
        let access = self.clone();
        self.inner.hooks.register(
            EntityHook::BeforeDelete.name(),
            HOOK_PROVIDER,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let access = access.clone();
                async move {
                    access.authorize_cascade(&payload).await?;
                    Ok(payload)
                }
            }),
        );
    }

    /// Authorize plugin deletes against the plugins' capabilities (set once, when the
    /// application is built; held weakly: the plugins hold the hook bus these handlers are
    /// on).
    pub(crate) fn attach_plugins(&self, plugins: &Arc<Plugins>) {
        let _ = self.inner.plugins.set(Arc::downgrade(plugins));
    }

    /// Write new items in the site language of `languages` (set once, when the application is
    /// built; without it new items are `und`).
    pub(crate) fn attach_languages(&self, languages: crate::language::LanguageService) {
        let _ = self.inner.languages.set(languages);
    }

    /// Hold reverts to the entry form's offer (set once, when the application is built).
    pub(crate) fn attach_display(&self, display: crate::display::DisplayService) {
        let _ = self.inner.display.set(display);
    }

    /// Save items of staged content types through their stages (set once, when the
    /// application is built).
    pub(crate) fn attach_stages(&self, stages: crate::stages::StageService) {
        let _ = self.inner.stages.set(stages);
    }

    /// The review stages, once attached.
    pub(crate) fn stages(&self) -> Option<&crate::stages::StageService> {
        self.inner.stages.get()
    }

    /// The unchecked entity service.
    pub(crate) fn entity_service(&self) -> &EntityService {
        &self.inner.entities
    }

    /// The authority gate (audit records).
    pub(crate) fn governance(&self) -> &Governance {
        &self.inner.governance
    }

    /// Whether a view decision on items of `entity_type` may run access hooks (any handler,
    /// in process or a plugin's, on the type's broad or per-type access hook; a per-subtype
    /// handler counts too), or `restrict_query` handlers other than the kernel's own (every
    /// view decision asks them about its one item: seventeenth review H4). Unknown — the bus is
    /// closed, its handlers gone (forty-seventh review AN1) —: yes.
    pub fn access_hooked(&self, entity_type: &Identifier) -> bool {
        let scope = format!("entity.{entity_type}.");
        let event = format!(".{ACCESS_EVENT}");
        let restrict = EntityHook::RestrictQuery;
        let restrict_scoped = format!(".{}", restrict.event());
        self.inner
            .hooks
            .registrations_matching(|name| {
                name == HOOK_ENTITY_ACCESS
                    || name == restrict.name()
                    || (name.starts_with(&scope)
                        && (name.ends_with(&event) || name.ends_with(&restrict_scoped)))
            })
            .map_or(true, |found| {
                found.into_iter().any(|(name, provider)| {
                    let restricts = name == restrict.name() || name.ends_with(&restrict_scoped);
                    !restricts || provider != HOOK_PROVIDER
                })
            })
    }

    /// The stage set of content type `subtype` of `entity_type`, if it has one.
    /// The stage set of `entity_type` / `subtype`, if its items move through review stages.
    pub(crate) async fn staged_type(
        &self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<crate::stages::StageSet>> {
        self.staged(entity_type, subtype).await
    }

    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn staged<'a>(
        &'a self,
        entity_type: &'a Identifier,
        subtype: &'a Identifier,
    ) -> Boxed<'a, Result<Option<crate::stages::StageSet>>> {
        Box::pin(self.staged_now(entity_type, subtype))
    }

    async fn staged_now(
        &self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<crate::stages::StageSet>> {
        match self.stages() {
            Some(stages) => stages.for_subtype(entity_type, subtype).await,
            None => Ok(None),
        }
    }

    /// The stage set of stored item `entity`. An item with a pending version is staged
    /// whatever its content type is called now: when no set covers its type, nothing may
    /// treat it as unstaged (sixteenth review G1: a naming gap fails closed).
    pub(crate) async fn staged_item(
        &self,
        entity: &Entity,
    ) -> Result<Option<crate::stages::StageSet>> {
        let set = self.staged(&entity.entity_type, &entity.subtype).await?;
        if set.is_none() && entity.pending.is_some() {
            return Err(Error::conflict(
                crate::stages::no_set_for_pending().current(),
            ));
        }
        Ok(set)
    }

    /// Whether plugin `plugin` runs with `entity:write:<entity_type>` granted.
    async fn plugin_may_write(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
    ) -> Result<bool> {
        let Some(plugins) = self.inner.plugins.get().and_then(Weak::upgrade) else {
            return Ok(false);
        };
        let write = corlith_plugin::Capability::EntityWrite(entity_type.clone());
        Ok(plugins.manager().list().await?.iter().any(|installed| {
            &installed.id == plugin
                && installed.active
                && installed.status == corlith_plugin::PluginStatus::Enabled
                && installed.granted.contains(&write)
        }))
    }

    /// The kernel's `before_delete` check: a principal's delete is authorized for every entity
    /// it removes as that principal; a plugin's (context [`plugin_context`]) against the
    /// plugin's capabilities, per entity type (review L3: a cascade must not reach a type
    /// the plugin may not write). A delete without a context is compiled-in code's own
    /// (`AppContext::entities` is the unchecked service; native modules are trusted).
    async fn authorize_cascade(&self, payload: &Value) -> Result<()> {
        let context = payload.get("context").unwrap_or(&Value::Null);
        if context.is_null() {
            return Ok(());
        }
        if context.get("kind").and_then(Value::as_str) == Some("plugin") {
            let plugin = context
                .get("plugin")
                .and_then(Value::as_str)
                .and_then(|plugin| Identifier::new(plugin).ok())
                .ok_or_else(|| Error::access_denied("delete by an unidentified plugin"))?;
            let id = payload
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or_else(|| Error::access_denied("delete of an unidentified entity"))?;
            let entity = self.inner.entities.get_raw(id).await?;
            if self.plugin_may_write(&plugin, &entity.entity_type).await? {
                return Ok(());
            }
            return Err(Error::access_denied(format!(
                "plugin {plugin} may not delete \u{201c}{}\u{201d}: it holds no \
                 entity:write:{} capability",
                entity.title, entity.entity_type
            )));
        }
        let grants = Grants::from_context(context)
            .ok_or_else(|| Error::access_denied("delete without a recognised principal"))?;
        let id = payload
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
            .ok_or_else(|| Error::access_denied("delete of an unidentified entity"))?;
        let entity = self.inner.entities.get_raw(id).await?;
        if let Some(through) = context.get("through") {
            let plugin = through.as_str().and_then(|id| Identifier::new(id).ok());
            let may = match &plugin {
                Some(plugin) => self.plugin_may_write(plugin, &entity.entity_type).await?,
                None => false,
            };
            if !may {
                return Err(Error::access_denied(format!(
                    "the plugin may not delete a `{}` entity",
                    entity.entity_type
                )));
            }
        }
        let mut target = Target::entity(&entity);
        // A translation's "own" is its original's owner (thirteenth review D23).
        let original = match entity.translation_of {
            Some(original) => match self.inner.entities.get_raw(original).await {
                Ok(original) => Some(original),
                Err(Error::NotFound(_)) => None,
                Err(error) => return Err(error),
            },
            None => None,
        };
        if let Some(original) = &original {
            target.owner = original.owner_id;
        }
        let class = context_class(context);
        // Deleting a version of an item is a change of the item: its original's `update` hooks
        // are asked, as for a direct delete of the version (thirteenth review D5; the cascade
        // path, fourteenth review E12).
        let item_consents = match &original {
            Some(original) => {
                self.hooks_allow(Operation::Update, &Target::entity(original), None, class)
                    .await?
            }
            None => true,
        };
        if item_consents
            && grants.permitted(Operation::Delete, &target)
            && self
                .hooks_allow(Operation::Delete, &target, original.as_ref(), class)
                .await?
        {
            return Ok(());
        }
        Err(Error::access_denied(
            Text::from(msg!(
                "kernel-access-delete-also",
                title = entity.title.as_str()
            ))
            .current(),
        ))
    }

    /// Re-declare the permissions of every entity type and stored subtype.
    pub async fn sync_permissions(&self) -> Result<()> {
        let _guard = self.inner.sync.lock().await;
        self.declare_all().await
    }

    /// Re-declare every entity permission (callers hold the [`sync_guard`](Self::sync_guard)).
    pub(crate) async fn declare_all(&self) -> Result<()> {
        let mut permissions = Vec::new();
        for def in self.subtypes().entity_types().all() {
            permissions.extend(type_permissions(&def));
        }
        for subtype in self.subtypes().list_all().await? {
            if self
                .subtypes()
                .entity_types()
                .get(subtype.entity_type.as_str())
                .is_some()
            {
                permissions.extend(subtype_permissions(&subtype));
            }
        }
        self.inner.registry.remove_provider(PERMISSION_PROVIDER);
        for permission in permissions {
            self.inner.registry.register(permission)?;
        }
        Ok(())
    }

    /// Store a new subtype and declare its permissions: a structure change, under the
    /// authority gate (`actor` needs `structure.administer` or full authority), audited as
    /// `subtype.create` in the subtype's own transaction.
    pub async fn create_subtype(&self, actor: &Actor, subtype: Subtype) -> Result<Subtype> {
        self.change_subtype(
            actor,
            crate::governance::actions::SUBTYPE_CREATE,
            subtype,
            None,
            None,
        )
        .await
    }

    /// [`create_subtype`](Self::create_subtype) with the presentation it starts with, in one
    /// transaction: both stand, or neither. Audited as each is by itself.
    pub(crate) async fn create_presented(
        &self,
        actor: &Actor,
        subtype: Subtype,
        page: &Presentation,
    ) -> Result<Subtype> {
        self.change_subtype(
            actor,
            crate::governance::actions::SUBTYPE_CREATE,
            subtype,
            None,
            Some(page),
        )
        .await
    }

    /// Replace a subtype's label, description and fields (permission titles follow the
    /// label), as [`create_subtype`](Self::create_subtype): `subtype.update`.
    pub async fn update_subtype(&self, actor: &Actor, subtype: Subtype) -> Result<Subtype> {
        self.change_subtype(
            actor,
            crate::governance::actions::SUBTYPE_UPDATE,
            subtype,
            Some(None),
            None,
        )
        .await
    }

    /// [`update_subtype`](Self::update_subtype) of the type as the caller read it (`base`): a
    /// conflict when it was changed since, so a change of one field cannot undo another's.
    pub(crate) async fn update_subtype_over(
        &self,
        actor: &Actor,
        base: &Subtype,
        subtype: Subtype,
    ) -> Result<Subtype> {
        self.change_subtype(
            actor,
            crate::governance::actions::SUBTYPE_UPDATE,
            subtype,
            Some(Some(base)),
            None,
        )
        .await
    }

    async fn change_subtype(
        &self,
        actor: &Actor,
        action: crate::governance::AuditAction,
        subtype: Subtype,
        // `Some` for an update; within it, the type the update was made on, if it says one.
        update: Option<Option<&Subtype>>,
        page: Option<&Presentation>,
    ) -> Result<Subtype> {
        let _guard = self.inner.sync.lock().await;
        // An update may delete fields plugin restrictions depend on: read under the lock with
        // the plugin state this process holds being the stored one (sixth review W7).
        let plugins = match update {
            Some(_) => self.inner.plugins.get().and_then(Weak::upgrade),
            None => None,
        };
        // The gate, the structure store and the audit each run deep chains of database
        // futures; boxed at these seams so this state machine (and every caller's: the system
        // module's install creates subtypes) stays within the compiler's query depth in
        // optimised builds, where layouts are computed through every nested future.
        let lock = match &plugins {
            Some(plugins) => Box::pin(plugins.lock_gate(&self.inner.governance)).await?,
            None => Box::pin(self.inner.governance.lock()).await?,
        };
        Box::pin(lock.require(actor, STRUCTURE_ADMINISTER)).await?;
        let subtypes = self.subtypes().on(lock.db());
        let before = match update {
            Some(_) => Some(Box::pin(subtypes.get(&subtype.entity_type, &subtype.name)).await?),
            None => None,
        };
        if let (Some(Some(base)), Some(before)) = (update, &before)
            && base != before
        {
            return Err(Error::conflict(
                "the content type was changed meanwhile: look at it again",
            ));
        }
        // Deleting a field a plugin's restriction may branch on is refused while a plugin
        // restricting the subtype (at type level or by name) runs, and recorded against those
        // installed but not running (sixth review W7).
        let mut warnings = Vec::new();
        let mut noted = None;
        if let (Some(plugins), Some(before)) = (&plugins, &before) {
            let deleted: Vec<&Identifier> = before
                .fields
                .iter()
                .map(|field| &field.name)
                .filter(|name| !subtype.fields.iter().any(|kept| &kept.name == *name))
                .collect();
            let mut changes = Vec::new();
            for field in deleted {
                warnings.extend(
                    plugins
                        .refuse_while_bound(
                            &subtype.entity_type,
                            &subtype.name,
                            &format!("deleting the field `{field}` of"),
                        )
                        .await?,
                );
                changes.push((
                    subtype.entity_type.clone(),
                    subtype.name.clone(),
                    format!(
                        "the field `{field}` of the subtype `{}.{}` was deleted",
                        subtype.entity_type, subtype.name
                    ),
                ));
            }
            if !changes.is_empty() {
                noted = Some(Box::pin(plugins.note_while_dormant(lock.db(), &changes)).await?);
            }
        }
        let stored = match update {
            Some(_) => Box::pin(subtypes.update(subtype)).await?,
            None => Box::pin(subtypes.create(subtype)).await?,
        };
        drop(subtypes);
        let mut summary = json!({ "before": before, "after": stored });
        if !warnings.is_empty() {
            summary["warnings"] = json!(warnings);
        }
        Box::pin(lock.record(
            actor,
            action,
            AuditTarget::subtype(stored.entity_type.as_str(), stored.name.as_str()),
            summary,
        ))
        .await?;
        if let Some(page) = page {
            let document = page.document_name();
            let value = serde_json::to_value(page).map_err(Error::internal)?;
            let subtypes = self.subtypes().on(lock.db());
            Box::pin(subtypes.config().set(&document, &value)).await?;
            drop(subtypes);
            Box::pin(lock.record(
                actor,
                crate::display::PRESENTATION_UPDATE,
                AuditTarget::config(&document),
                json!({ "before": null, "after": value }),
            ))
            .await?;
        }
        Box::pin(lock.release()).await?;
        drop(noted);
        for permission in subtype_permissions(&stored) {
            self.inner.registry.register(permission)?;
        }
        Ok(stored)
    }

    /// Delete a subtype (refused while it has entities), drop its permissions and revoke
    /// every role's grants of them — the subtype and the grants in one transaction, under
    /// the authority gate (`actor` is audited as having retired the grants).
    pub async fn delete_subtype(
        &self,
        actor: &Actor,
        entity_type: &Identifier,
        name: &Identifier,
    ) -> Result<()> {
        let _guard = self.inner.sync.lock().await;
        // Boxed at the same seams as `change_subtype`, for the same reason.
        let outcome = async {
            // Under the lock with the plugin state this process holds being the stored one
            // (fifth review V2): plugins bound to the subtype by name are read as they are now.
            let plugins = self.inner.plugins.get().and_then(Weak::upgrade);
            let lock = match &plugins {
                Some(plugins) => Box::pin(plugins.lock_gate(&self.inner.governance)).await?,
                None => Box::pin(self.inner.governance.lock()).await?,
            };
            Box::pin(lock.require(actor, STRUCTURE_ADMINISTER)).await?;
            let subtypes = self.subtypes().on(lock.db());
            let before = Box::pin(subtypes.get(entity_type, name)).await?;
            // Plugin hooks bind to the literal subtype name: deleting the subtype silently lifts
            // every restriction a plugin applies to it. Refused (a conflict naming them).
            let warnings = match &plugins {
                Some(plugins) => {
                    Box::pin(plugins.refuse_while_bound(entity_type, name, "deleting")).await?
                }
                None => Vec::new(),
            };
            // Plugins installed but not running that would restrict it: recorded, so enabling
            // or approving them afterwards needs the deletion acknowledged (sixth review W7).
            let noted = match &plugins {
                Some(plugins) => Some(
                    Box::pin(plugins.note_while_dormant(
                        lock.db(),
                        &[(
                            entity_type.clone(),
                            name.clone(),
                            format!("the subtype `{entity_type}.{name}` was deleted"),
                        )],
                    ))
                    .await?,
                ),
                None => None,
            };
            Box::pin(subtypes.delete(entity_type, name)).await?;
            drop(subtypes);
            // Its presentations and entry forms go with it, in this transaction.
            Box::pin(crate::display::delete_documents(
                self.inner.entities.subtypes().on(lock.db()).config(),
                entity_type,
                name,
            ))
            .await?;
            Box::pin(lock.record(
                actor,
                crate::governance::actions::SUBTYPE_DELETE,
                AuditTarget::subtype(entity_type.as_str(), name.as_str()),
                json!({ "before": before, "warnings": warnings }),
            ))
            .await?;
            let removed: BTreeSet<String> = SUBTYPE_ACTIONS
                .iter()
                .map(|action| subtype_permission(entity_type.as_str(), name.as_str(), action))
                .collect();
            Box::pin(lock.revoke_retired(
                actor,
                |permission| removed.contains(permission),
                &format!("subtype {entity_type}.{name} deleted"),
            ))
            .await?;
            Box::pin(lock.release()).await?;
            drop(noted);
            Ok::<(), Error>(())
        }
        .await;
        // Re-declared whether or not the deletion committed.
        let declared = self.declare_all().await;
        outcome?;
        declared
    }

    /// Whether role permissions allow `operation` (no hooks).
    pub fn permitted(
        &self,
        principal: &Principal,
        operation: Operation,
        target: &Target<'_>,
    ) -> bool {
        Grants::of(principal).permitted(operation, target)
    }

    /// The access hooks, deny wins: every handler of every scope runs; a reply with
    /// `allowed: false` or a failure denies. A closed bus is no decision at all: its handlers
    /// are gone, so the question fails with an error (forty-fourth review AK1, AK2) — whether the
    /// bus was closed before it was asked or closes between two scopes — and background work
    /// meeting it fails, to be tried again, instead of acting on an ordinary "no". The payload
    /// names the operation and the entity, never the visitor (the account and roles are not
    /// sent); for a translation (or a new one) also its `original`, as stored.
    async fn hooks_allow(
        &self,
        operation: Operation,
        target: &Target<'_>,
        original: Option<&Entity>,
        principal_class: &str,
    ) -> Result<bool> {
        let names = access_hooks(target.entity_type, target.subtype);
        if self.inner.hooks.idle(names.iter().map(String::as_str))? {
            return Ok(true);
        }
        let payload = json!({
            "operation": operation,
            "entity_type": target.entity_type,
            "subtype": target.subtype,
            "entity": target.entity,
            "original": original,
            // Who asks, as a class only (never an identity): the plugin crate budgets calls
            // per class, so anonymous traffic cannot exhaust what administrators need.
            "principal_class": principal_class,
            "allowed": true,
        });
        for name in &names {
            for outcome in self.inner.hooks.dispatch_checked(name, &payload).await? {
                match outcome.result {
                    Ok(reply) if reply.get("allowed") == Some(&Value::Bool(false)) => {
                        return Ok(false);
                    }
                    Ok(_) => {}
                    Err(_) => return Ok(false),
                }
            }
        }
        Ok(true)
    }

    /// Whether the principal's restricted query still returns `entity` (so every
    /// `restrict_query` handler, not only the kernel's, decides detail pages too). Asked with
    /// exactly the query a batch of ids is asked with ([`Self::restricted_visible_ids`]), so no
    /// handler can tell one decision from a batched one and answer them differently
    /// (twenty-fourth review Q9).
    async fn restricted_visible(&self, principal: &Principal, entity: &Entity) -> Result<bool> {
        Ok(self
            .restricted_visible_ids(principal, &entity.entity_type, &[entity.id])
            .await?
            .contains(&entity.id))
    }

    /// The full decision: permissions, for viewing the restricted query, then the
    /// deny-wins access hooks. `target.entity` must be the stored entity. A translation is
    /// decided on its original as well (see the module documentation).
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn allows<'a>(
        &'a self,
        principal: &'a Principal,
        operation: Operation,
        target: &'a Target<'a>,
    ) -> Boxed<'a, Result<bool>> {
        Box::pin(self.allows_now(principal, operation, target))
    }

    async fn allows_now(
        &self,
        principal: &Principal,
        operation: Operation,
        target: &Target<'_>,
    ) -> Result<bool> {
        if let Some(entity) = target.entity
            && let Some(original) = entity.translation_of
        {
            return self
                .allows_version(principal, operation, entity, original)
                .await;
        }
        self.allows_item(principal, operation, target).await
    }

    /// [`allows`](Self::allows) on a translation `translation` of item `original_id`: the
    /// original must be viewable by the principal; any change of the version is a change of
    /// the item (the original's `update` hooks are asked); "own" is the original's owner; then
    /// the decision on the translation itself.
    async fn allows_version(
        &self,
        principal: &Principal,
        operation: Operation,
        translation: &Entity,
        original_id: Uuid,
    ) -> Result<bool> {
        let original = match self.inner.entities.get_raw(original_id).await {
            Ok(original) => original,
            Err(Error::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        let item = Target::entity(&original);
        if !self.allows_item(principal, Operation::View, &item).await? {
            return Ok(false);
        }
        let class = principal_class(principal);
        if operation != Operation::View && !self.versions_hooks_allow(principal, &original).await? {
            return Ok(false);
        }
        let mut target = Target::entity(translation);
        target.owner = original.owner_id;
        if !self.permitted(principal, operation, &target) {
            return Ok(false);
        }
        if operation == Operation::View && !self.restricted_visible(principal, translation).await? {
            return Ok(false);
        }
        self.hooks_allow(operation, &target, Some(&original), class)
            .await
    }

    /// The decision on an item that is not a translation (or a new one); made once per
    /// request for a stored one ([`Self::deciding_once`]).
    async fn allows_item(
        &self,
        principal: &Principal,
        operation: Operation,
        target: &Target<'_>,
    ) -> Result<bool> {
        let Some(entity) = target.entity else {
            return self.decide_item(principal, operation, target).await;
        };
        once(
            || Decided::of(principal, "item", operation, target, entity, ""),
            self.decide_item(principal, operation, target),
        )
        .await
    }

    /// [`Self::allows_item`], decided now.
    async fn decide_item(
        &self,
        principal: &Principal,
        operation: Operation,
        target: &Target<'_>,
    ) -> Result<bool> {
        if !self.permitted(principal, operation, target) {
            return Ok(false);
        }
        if operation == Operation::View
            && let Some(entity) = target.entity
            && !self.restricted_visible(principal, entity).await?
        {
            return Ok(false);
        }
        self.hooks_allow(operation, target, None, principal_class(principal))
            .await
    }

    /// The ids among `entities` (stored rows, all of `entity_type`) that the principal's
    /// restricted query still returns: [`restricted_visible`](Self::restricted_visible) for a
    /// set, a statement or two per [`corlith_entity::MAX_LIMIT`] rows.
    async fn restricted_visible_ids(
        &self,
        principal: &Principal,
        entity_type: &Identifier,
        ids: &[Uuid],
    ) -> Result<BTreeSet<Uuid>> {
        let mut visible = BTreeSet::new();
        for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
            let query = EntityQuery::new(entity_type.clone())
                .every_row()
                .restrict(Restriction::Ids(chunk.to_vec()))
                .limit(corlith_entity::MAX_LIMIT)
                .with_context(query_context(principal, entity_type));
            visible.extend(
                self.inner
                    .entities
                    .query(&query)
                    .await?
                    .items
                    .into_iter()
                    .map(|entity| entity.id),
            );
        }
        Ok(visible)
    }

    /// The ids among `rows` (stored rows, items and translations alike) that `principal` may
    /// view, each decided exactly as [`allows`](Self::allows) decides `View` on it, with the
    /// statements shared by the whole set: a list of items costs the same however many it
    /// shows. (The access hooks are asked for each row, as they are for one.)
    pub async fn viewable_ids(
        &self,
        principal: &Principal,
        rows: &[Entity],
    ) -> Result<BTreeSet<Uuid>> {
        let mut out = BTreeSet::new();
        // One row is the single decision, with the answer this request may have already.
        if let [row] = rows {
            if self
                .allows(principal, Operation::View, &Target::entity(row))
                .await?
            {
                out.insert(row.id);
            }
            return Ok(out);
        }
        let (versions, items): (Vec<&Entity>, Vec<&Entity>) =
            rows.iter().partition(|row| row.is_translation());
        let viewable = self.viewable_items(principal, items).await?;
        out.extend(viewable.iter().map(|item| item.id));
        if versions.is_empty() {
            return Ok(out);
        }
        let originals: BTreeSet<Uuid> = versions
            .iter()
            .filter_map(|version| version.translation_of)
            .collect();
        let originals = self
            .inner
            .entities
            .get_many_raw(&originals.into_iter().collect::<Vec<_>>())
            .await?;
        let translations: Boxed<'_, Result<Vec<Entity>>> =
            Box::pin(self.viewable_translations(principal, &originals));
        let decided: std::collections::BTreeMap<Uuid, Entity> = translations
            .await?
            .into_iter()
            .map(|version| (version.id, version))
            .collect();
        for version in versions {
            let viewable = match decided.get(&version.id) {
                None => false,
                Some(stored) if stored == version => true,
                // Changed since the caller read it: decided on the row the caller holds.
                Some(_) => {
                    self.allows(principal, Operation::View, &Target::entity(version))
                        .await?
                }
            };
            if viewable {
                out.insert(version.id);
            }
        }
        Ok(out)
    }

    /// Those of `items` (not translations) that `principal` may view: [`Self::allows_item`] for a
    /// set. An answer this request has is used for exactly the row it was given for, and each new
    /// one is kept (seventy-ninth review BT18).
    async fn viewable_items<'a>(
        &self,
        principal: &Principal,
        items: Vec<&'a Entity>,
    ) -> Result<Vec<&'a Entity>> {
        type Undecided<'a> = (&'a Entity, Option<Decided>);

        let class = principal_class(principal);
        let mut viewable = Vec::new();
        let mut by_type: std::collections::BTreeMap<&Identifier, Vec<Undecided<'a>>> =
            std::collections::BTreeMap::new();
        for item in items {
            let target = Target::entity(item);
            let key = asked(|| Decided::of(principal, "item", Operation::View, &target, item, ""));
            match key.as_ref().and_then(recalled) {
                Some(true) => viewable.push(item),
                Some(false) => {}
                None if self.permitted(principal, Operation::View, &target) => {
                    let group = by_type.entry(&item.entity_type).or_default();
                    group.push((item, key));
                }
                None => remember(key, false),
            }
        }
        for (entity_type, group) in by_type {
            let ids: Vec<Uuid> = group.iter().map(|(item, _)| item.id).collect();
            // Boxed: lists of pages are deep work already (`crate::boxed`).
            let restricted: Boxed<'_, Result<BTreeSet<Uuid>>> =
                Box::pin(self.restricted_visible_ids(principal, entity_type, &ids));
            let restricted = restricted.await?;
            for (item, key) in group {
                let answer = restricted.contains(&item.id)
                    && self
                        .hooks_allow(Operation::View, &Target::entity(item), None, class)
                        .await?;
                if answer {
                    viewable.push(item);
                }
                remember(key, answer);
            }
        }
        Ok(viewable)
    }

    /// The stored translations of `originals` (stored items that are not translations) that
    /// `principal` may view, each decided exactly as [`allows`](Self::allows) decides `View` on
    /// it — its original viewable, the grants, the restricted query, the access hooks — but
    /// with the statements shared by the whole set: what a page of items costs no longer
    /// grows with the site's languages (twenty-first review M3).
    pub async fn viewable_translations(
        &self,
        principal: &Principal,
        originals: &[Entity],
    ) -> Result<Vec<Entity>> {
        // One original has at most one translation per configured language, so a query for
        // this many originals' translations always fits one page.
        let per_query =
            (corlith_entity::MAX_LIMIT as usize / crate::language::MAX_LANGUAGES).max(1);
        let class = principal_class(principal);
        let mut by_type: std::collections::BTreeMap<&Identifier, Vec<&Entity>> =
            std::collections::BTreeMap::new();
        for original in originals.iter().filter(|entity| !entity.is_translation()) {
            by_type
                .entry(&original.entity_type)
                .or_default()
                .push(original);
        }
        let mut out = Vec::new();
        for (entity_type, group) in by_type {
            let ids: Vec<Uuid> = group.iter().map(|original| original.id).collect();
            let mut translations = Vec::new();
            for chunk in ids.chunks(per_query) {
                translations.extend(
                    self.inner
                        .entities
                        .storage()
                        .query(
                            &EntityQuery::new(entity_type.clone())
                                .translations_of(chunk.iter().copied())
                                .limit(corlith_entity::MAX_LIMIT),
                        )
                        .await?
                        .items,
                );
            }
            if translations.is_empty() {
                continue;
            }
            // Each original that has a translation: viewable as an item (`allows_item`).
            let translated: BTreeSet<Uuid> = translations
                .iter()
                .filter_map(|translation| translation.translation_of)
                .collect();
            let translated = group
                .into_iter()
                .filter(|original| translated.contains(&original.id))
                .collect();
            let viewable_originals: std::collections::BTreeMap<Uuid, &Entity> = self
                .viewable_items(principal, translated)
                .await?
                .into_iter()
                .map(|original| (original.id, original))
                .collect();
            let candidates: Vec<Uuid> = translations
                .iter()
                .filter(|translation| {
                    translation
                        .translation_of
                        .is_some_and(|original| viewable_originals.contains_key(&original))
                })
                .map(|translation| translation.id)
                .collect();
            let restricted = self
                .restricted_visible_ids(principal, entity_type, &candidates)
                .await?;
            for translation in translations {
                let Some(original) = translation
                    .translation_of
                    .and_then(|id| viewable_originals.get(&id))
                else {
                    continue;
                };
                let visible = {
                    let mut target = Target::entity(&translation);
                    target.owner = original.owner_id;
                    self.permitted(principal, Operation::View, &target)
                        && restricted.contains(&translation.id)
                        && self
                            .hooks_allow(Operation::View, &target, Some(original), class)
                            .await?
                };
                if visible {
                    out.push(translation);
                }
            }
        }
        Ok(out)
    }

    /// Refuse to publish translation `stored` (now unpublished) while its original is
    /// unpublished, unless `principal` may edit the original: whoever may not publish the
    /// item may not publish its shared values in another language either (thirteenth review
    /// D1). Nothing to check for an original, or when nothing is published.
    pub(crate) async fn check_version_publish(
        &self,
        principal: &Principal,
        stored: &Entity,
        publishes: bool,
    ) -> Result<()> {
        let Some(original) = stored.translation_of else {
            return Ok(());
        };
        if !publishes || stored.status {
            return Ok(());
        }
        let original = self.inner.entities.get_raw(original).await?;
        if original.status
            || self
                .allows_item(principal, Operation::Update, &Target::entity(&original))
                .await?
        {
            return Ok(());
        }
        Err(Error::access_denied(publish_translation_refused()))
    }

    /// `Ok` when allowed. A refused view is reported as not found ([`unseen`]: existence is
    /// not revealed), and so is any refusal on an entity the principal may not view either;
    /// other refusals as the principal's usual error (login for anonymous visitors, access
    /// denied for users).
    pub async fn authorize(
        &self,
        principal: &Principal,
        operation: Operation,
        target: &Target<'_>,
    ) -> Result<()> {
        if self.allows(principal, operation, target).await? {
            return Ok(());
        }
        if operation != Operation::View
            && target.entity.is_some()
            && !self.allows(principal, Operation::View, target).await?
        {
            return Err(unseen());
        }
        Err(match operation {
            Operation::View => unseen(),
            _ if principal.is_authenticated() => Error::access_denied(
                Text::from(match operation {
                    Operation::Create => {
                        msg!(
                            "kernel-access-refused-create",
                            subtype = target.subtype.as_str()
                        )
                    }
                    Operation::Update => {
                        msg!(
                            "kernel-access-refused-edit",
                            subtype = target.subtype.as_str()
                        )
                    }
                    _ => msg!(
                        "kernel-access-refused-delete",
                        subtype = target.subtype.as_str()
                    ),
                })
                .current(),
            ),
            _ => Error::Unauthenticated,
        })
    }

    /// Entity `id` as stored; a missing one is [`unseen`], as a hidden one is to
    /// [`authorize`](Self::authorize).
    async fn stored(&self, id: Uuid) -> Result<Entity> {
        match self.inner.entities.get_raw(id).await {
            Err(Error::NotFound(_)) => Err(unseen()),
            found => found,
        }
    }

    /// Entity `id` as stored, if `principal` may view it; otherwise [`unseen`], exactly as when
    /// there is no such entity (twenty-third review P2).
    pub async fn viewable(&self, principal: &Principal, id: Uuid) -> Result<Entity> {
        let stored = self.stored(id).await?;
        self.authorize(principal, Operation::View, &Target::entity(&stored))
            .await?;
        Ok(stored)
    }

    /// Load an entity and authorize `operation` on it, deciding on the stored entity.
    /// Returns the entity for display (after `load` handlers) when viewing, and as stored
    /// otherwise (the base of an edit form).
    pub async fn load(
        &self,
        principal: &Principal,
        id: Uuid,
        operation: Operation,
    ) -> Result<Entity> {
        let stored = self.stored(id).await?;
        self.authorize(principal, operation, &Target::entity(&stored))
            .await?;
        if operation == Operation::View {
            self.inner.entities.get(id).await
        } else {
            Ok(stored)
        }
    }

    /// `query` as the principal may see it: restricted in the database (see the module
    /// documentation), so `total` counts exactly the visible rows.
    pub async fn query(&self, principal: &Principal, query: EntityQuery) -> Result<Page<Entity>> {
        let context = query_context(principal, query.entity_type());
        self.inner
            .entities
            .query(&query.with_context(context))
            .await
    }

    /// The groups the entities matching `query` that the principal may view fall into. What
    /// `query` and `grouping` ask of referenced items is to be settled first
    /// ([`reach`](Self::reach)): until then no item is one a reference leads to.
    pub async fn grouped(
        &self,
        principal: &Principal,
        query: EntityQuery,
        grouping: &Grouping,
    ) -> Result<Vec<Group>> {
        let context = query_context(principal, query.entity_type());
        self.inner
            .entities
            .grouped(&query.with_context(context), grouping)
            .await
    }

    /// Whether access hooks may decide on items of one of `subtypes` one by one (a closed bus
    /// counts as yes): the database's restriction is then not the whole decision.
    pub(crate) fn decided_one_by_one<'a>(
        &self,
        entity_type: &Identifier,
        subtypes: impl IntoIterator<Item = &'a Identifier>,
    ) -> bool {
        subtypes.into_iter().any(|subtype| {
            let names = access_hooks(entity_type, subtype);
            !matches!(
                self.inner.hooks.idle(names.iter().map(String::as_str)),
                Ok(true)
            )
        })
    }

    /// Those of `found` — items a restricted query ([`Self::query`]) gave `principal` — that they
    /// may view by the whole decision, access hooks included, as the items' own pages take it. One
    /// decision for the list ([`Self::viewable_ids`]); where no hook decides on such items the
    /// query was the whole decision, and nothing is read.
    pub async fn settled(&self, principal: &Principal, found: Vec<Entity>) -> Result<Vec<Entity>> {
        let kinds: BTreeSet<(&Identifier, &Identifier)> = found
            .iter()
            .map(|item| (&item.entity_type, &item.subtype))
            .collect();
        if !kinds
            .into_iter()
            .any(|(entity_type, subtype)| self.decided_one_by_one(entity_type, [subtype]))
        {
            return Ok(found);
        }
        let ids: Vec<Uuid> = found.iter().map(|item| item.id).collect();
        // Decided on the rows as stored: a load handler may have changed the items given.
        let stored = self.inner.entities.get_many_raw(&ids).await?;
        let viewable = self.viewable_ids(principal, &stored).await?;
        Ok(found
            .into_iter()
            .filter(|item| viewable.contains(&item.id))
            .collect())
    }

    /// Settle for whom the queries over referenced items ([`corlith_entity::Through`]) in
    /// `query`, and the one `grouping` groups by, are asked: `principal`, by the same decision as the items' own pages. **An item
    /// they may not view is as good as not referenced**, in a condition, a sort key and a group
    /// alike.
    ///
    /// The database restricts them like any list. Where access hooks decide on such items one
    /// by one, the newest [`MAX_REACHED`] the database leaves are decided on here and the rest
    /// count as not referenced: which are looked at depends on nothing that is asked of them, so
    /// what a hidden one holds shows nowhere. Answers whether all there are were looked at.
    pub(crate) async fn reach(
        &self,
        principal: &Principal,
        query: &mut EntityQuery,
        mut grouping: Option<&mut Grouping>,
    ) -> Result<bool> {
        type Kind = (Identifier, Vec<Identifier>);

        let mut each = |visit: &mut dyn FnMut(&mut EntityQuery)| {
            query.each_through(visit);
            if let Some(GroupBy::Reference(through)) =
                grouping.as_deref_mut().map(|grouping| &mut grouping.by)
            {
                through.query.each_through(visit);
                visit(&mut through.query);
            }
        };

        let kind = |query: &EntityQuery| -> Kind {
            (query.entity_type().clone(), query.subtype_filter().to_vec())
        };
        let mut kinds: std::collections::BTreeMap<Kind, Option<Vec<Uuid>>> =
            std::collections::BTreeMap::new();
        each(&mut |inner| {
            kinds.insert(kind(inner), None);
        });
        let mut complete = true;
        for ((entity_type, subtypes), decided) in &mut kinds {
            // A query that names no subtype is one over all of them.
            let hooked = if subtypes.is_empty() {
                self.access_hooked(entity_type)
            } else {
                self.decided_one_by_one(entity_type, subtypes.iter())
            };
            if !hooked {
                continue;
            }
            let found = self
                .query(
                    principal,
                    EntityQuery::new(entity_type.clone())
                        .subtypes(subtypes.iter().cloned())
                        .limit(MAX_REACHED),
                )
                .await?;
            complete &= found.total <= u64::from(MAX_REACHED);
            let ids: Vec<Uuid> = found.items.iter().map(|item| item.id).collect();
            let stored = self.inner.entities.get_many_raw(&ids).await?;
            let viewable = self.viewable_ids(principal, &stored).await?;
            *decided = Some(viewable.into_iter().collect());
        }
        each(&mut |inner| {
            let decided = kinds.get(&kind(inner)).cloned();
            let mut settled = inner
                .clone()
                .with_context(query_context(principal, inner.entity_type()));
            if let Some(ids) = decided.unwrap_or_else(|| Some(Vec::new())) {
                settled = settled.restrict(Restriction::Ids(ids));
            }
            *inner = settled;
        });
        Ok(complete)
    }

    /// How many entities matching `query` that the principal may view refer to each of `targets`
    /// through one of `fields` (subtype, field): one question for all of them.
    pub async fn count_referring(
        &self,
        principal: &Principal,
        query: EntityQuery,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>> {
        let context = query_context(principal, query.entity_type());
        self.inner
            .entities
            .count_referring(&query.with_context(context), fields, targets)
            .await
    }

    /// One page of the entities matching `query` that the principal may view;
    /// `status` filters by published state.
    pub async fn list(
        &self,
        principal: &Principal,
        query: EntityQuery,
        status: Option<bool>,
        offset: u64,
        limit: u32,
    ) -> Result<Page<Entity>> {
        let query = match status {
            Some(published) => query.status(published),
            None => query,
        };
        self.query(principal, query.offset(offset).limit(limit))
            .await
    }

    /// Create an entity owned by the principal. An item of a staged content type is created in
    /// its set's starting stage, not published ([`create_moving`](Self::create_moving) makes a
    /// move as it creates one).
    pub async fn create(
        &self,
        principal: &Principal,
        entity_type: Identifier,
        subtype: Identifier,
        edit: EntityEdit,
    ) -> Result<Entity> {
        self.create_moving(principal, entity_type, subtype, edit, None)
            .await
    }

    /// [`create`](Self::create), making move `request` too (an item of a staged content type).
    pub async fn create_moving(
        &self,
        principal: &Principal,
        entity_type: Identifier,
        subtype: Identifier,
        edit: EntityEdit,
        request: Option<&crate::stages::items::MoveRequest>,
    ) -> Result<Entity> {
        self.create_logged(principal, entity_type, subtype, edit, request, "Created")
            .await
    }

    /// [`create_moving`](Self::create_moving) with `log` as its revision's log message (a tool
    /// that sets the item's key says so there, where the revision's hash covers it).
    pub(crate) async fn create_logged(
        &self,
        principal: &Principal,
        entity_type: Identifier,
        subtype: Identifier,
        edit: EntityEdit,
        request: Option<&crate::stages::items::MoveRequest>,
        log: &str,
    ) -> Result<Entity> {
        let made = Made {
            log,
            created_at: None,
            owner: principal.user_id(),
            id: None,
        };
        self.create_made(principal, entity_type, subtype, edit, request, made)
            .await
    }

    /// [`create_logged`](Self::create_logged) for an item with a date and an owner of its own (an
    /// import's; the caller has checked that `principal` may give them, and says so in the log).
    pub(crate) async fn create_made(
        &self,
        principal: &Principal,
        entity_type: Identifier,
        subtype: Identifier,
        edit: EntityEdit,
        request: Option<&crate::stages::items::MoveRequest>,
        made: Made<'_>,
    ) -> Result<Entity> {
        let Made {
            log,
            created_at,
            owner,
            id,
        } = made;
        self.authorize(
            principal,
            Operation::Create,
            &Target::new_entity(&entity_type, &subtype),
        )
        .await?;
        // A field the principal may not see is not theirs to set (field access; eleventh
        // review B5): it is left out, whatever the caller passed.
        let hidden = match self.subtypes().get(&entity_type, &subtype).await {
            Ok(definition) => {
                let unsaved = crate::display::unsaved_item(&definition, principal);
                self.hidden_fields(principal, &unsaved, &definition).await?
            }
            // The save reports the unknown subtype.
            Err(Error::NotFound(_)) => std::collections::BTreeSet::new(),
            Err(error) => return Err(error),
        };
        let mut fields = edit.fields;
        fields.retain(|name, _| !hidden.contains(name));
        let language = match self.inner.languages.get() {
            Some(languages) => languages.settings().await?.default,
            None => corlith_entity::DEFAULT_LANGUAGE.to_owned(),
        };
        let data = EntityData {
            title: edit.title,
            status: edit.published,
            owner_id: owner,
            language,
            fields,
        };
        if let Some(set) = self.staged(&entity_type, &subtype).await? {
            return self
                .stage_create(
                    principal,
                    &set,
                    NewEntity::new(entity_type, subtype, data)
                        .made_at(created_at)
                        .with_id(id),
                    request,
                    log,
                )
                .await;
        }
        if request.is_some() {
            return Err(Error::invalid("move", msg!("kernel-access-no-stages")));
        }
        // The principal is the author of its formatted text (checked on `entity.validate`).
        crate::text::as_author(
            principal,
            self.inner.entities.create(
                NewEntity::new(entity_type, subtype, data)
                    .made_at(created_at)
                    .with_id(id),
                crate::revisions::meta(principal, log),
            ),
        )
        .await
    }

    /// Add a translation of item `original_id` into `language` as `principal`: who may see the
    /// original and either edit it or translate it into that language
    /// ([`Grants::can_translate`]), with the access hooks' consent for a new item of the
    /// subtype (deny wins). The translation holds the title, published state and the
    /// per-language fields of `edit` (a shared field in it is refused by the save: a
    /// translation cannot carry one); fields the principal may not see are left out. Its
    /// owner is the original's, and the principal is the author of its values, held to every
    /// author rule (formats, files, compositions) exactly as any save.
    pub async fn create_translation(
        &self,
        principal: &Principal,
        original_id: Uuid,
        language: &str,
        edit: EntityEdit,
    ) -> Result<Entity> {
        let log = format!("Translated into {language}");
        self.create_translation_logged(principal, original_id, language, edit, &log)
            .await
    }

    /// [`create_translation`](Self::create_translation) with `log` as its revision's log message
    /// (an import says there what it brought).
    pub(crate) async fn create_translation_logged(
        &self,
        principal: &Principal,
        original_id: Uuid,
        language: &str,
        edit: EntityEdit,
        log: &str,
    ) -> Result<Entity> {
        let original = self.inner.entities.get_raw(original_id).await?;
        self.authorize_translation(principal, &original, language)
            .await?;
        let target = Target::entity(&original);
        if edit.published
            && !original.status
            && !self
                .allows_item(principal, Operation::Update, &target)
                .await?
        {
            return Err(Error::access_denied(publish_translation_refused()));
        }
        let subtype = self
            .subtypes()
            .get(&original.entity_type, &original.subtype)
            .await?;
        let mut unsaved = crate::display::unsaved_item(&subtype, principal);
        unsaved.translation_of = Some(original.id);
        unsaved.language = language.to_owned();
        unsaved.owner_id = original.owner_id;
        let hidden = self.hidden_fields(principal, &unsaved, &subtype).await?;
        let mut fields = edit.fields;
        fields.retain(|name, _| !hidden.contains(name));
        let data = EntityData {
            title: edit.title,
            status: edit.published,
            owner_id: original.owner_id,
            language: language.to_owned(),
            fields,
        };
        // A translation of a staged item carries its own stage: it begins in the starting one.
        if let Some(set) = self.staged_item(&original).await? {
            return self
                .stage_create(
                    principal,
                    &set,
                    NewEntity::new(original.entity_type.clone(), original.subtype.clone(), data)
                        .translating(original.id),
                    None,
                    log,
                )
                .await;
        }
        crate::text::as_author(
            principal,
            self.inner.entities.create(
                NewEntity::new(original.entity_type.clone(), original.subtype.clone(), data)
                    .translating(original.id),
                crate::revisions::meta(principal, log),
            ),
        )
        .await
    }

    /// Whether `principal` may add a translation of `original` (as stored) into `language`,
    /// decided on the original alone — never on a stored translation, so whether one is there,
    /// and whether the principal may view it, changes nothing in the answer (twenty-first
    /// review M1, M2): whoever may change its versions in that language
    /// ([`authorize_versions`](Self::authorize_versions) for `Update`), with the consent of the
    /// hooks for a new item of the subtype, told which item it is a version of (deny wins).
    /// `Ok` when allowed; else access denied (login for an anonymous visitor). Publishing is
    /// decided on the edit, by [`create_translation`](Self::create_translation).
    pub async fn authorize_translation(
        &self,
        principal: &Principal,
        original: &Entity,
        language: &str,
    ) -> Result<()> {
        self.authorize_versions(principal, original, language, Operation::Update)
            .await?;
        // The hooks for a new item of the subtype are told which item it is a version of
        // (thirteenth review D5).
        let mut new = Target::new_entity(&original.entity_type, &original.subtype);
        new.owner = original.owner_id;
        let consents = once(
            || {
                Decided::of(
                    principal,
                    "add",
                    Operation::Create,
                    &new,
                    original,
                    language,
                )
            },
            async {
                self.hooks_allow(
                    Operation::Create,
                    &new,
                    Some(original),
                    principal_class(principal),
                )
                .await
            },
        )
        .await?;
        if !consents {
            return Err(refused_versions(
                principal,
                original,
                language,
                Operation::Update,
            ));
        }
        Ok(())
    }

    /// Whether `principal` may change (`Update`: edit or add) or delete (`Delete`) versions of
    /// `original` (as stored, an item) in `language`, decided on the original alone, before any
    /// stored translation is looked at (twenty-third review P1: a caller refused here causes no
    /// decision and no hook call on a translation it may not see): who may see the original
    /// (else [`unseen`]) and whose grants allow the operation on a translation of it into that
    /// language — the item's own edit or delete grants, or translating it into that language
    /// ([`Grants::can_translate`]) — with the original's `update` hooks' consent (any change of
    /// a version is a change of the item). Necessary, not sufficient: the decision on the
    /// translation itself ([`allows`](Self::allows)) follows. Refused: access denied (login for
    /// an anonymous visitor).
    pub async fn authorize_versions(
        &self,
        principal: &Principal,
        original: &Entity,
        language: &str,
        operation: Operation,
    ) -> Result<()> {
        if original.is_translation() {
            return Err(unseen());
        }
        let target = Target::entity(original);
        self.authorize(principal, Operation::View, &target).await?;
        let grants = Grants::of(principal);
        let may = matches!(operation, Operation::Update | Operation::Delete)
            && (grants.permitted(operation, &target)
                || grants.can_translate(
                    &original.entity_type,
                    &original.subtype,
                    original.owner_id,
                    language,
                ));
        if !may || !self.versions_hooks_allow(principal, original).await? {
            return Err(refused_versions(principal, original, language, operation));
        }
        Ok(())
    }

    /// Whether the `update` hooks of `original` (stored, an item) consent to a change of its
    /// versions — any change of a version is a change of the item; asked once per request
    /// ([`Self::deciding_once`]).
    async fn versions_hooks_allow(&self, principal: &Principal, original: &Entity) -> Result<bool> {
        let target = Target::entity(original);
        once(
            || {
                Decided::of(
                    principal,
                    "versions",
                    Operation::Update,
                    &target,
                    original,
                    "",
                )
            },
            async {
                self.hooks_allow(Operation::Update, &target, None, principal_class(principal))
                    .await
            },
        )
        .await
    }

    /// Run `work` (one request, one task) deciding each question once: an item's own decision
    /// (`allows` on a stored item, exactly as given), the consent of its `update` hooks to a change
    /// of its versions, and the consent of the hooks for a new version in a language — so an
    /// add through the web API asks each hook once, not once per layer it passes (twenty-fourth
    /// review Q8). Inside another such run it is that run. A decision is reused only for
    /// exactly the question it answered (see `Decided`), never for another principal, and never
    /// in a task `work` spawns (the run is the task's own). Crate-only: each door that adopts
    /// it is one request (twenty-fifth review R1).
    pub(crate) async fn deciding_once<F: std::future::Future>(work: F) -> F::Output {
        if DECIDED.try_with(|_| ()).is_ok() {
            work.await
        } else {
            DECIDED.scope(std::cell::RefCell::default(), work).await
        }
    }

    /// Run `work` remembering its decisions apart from those of the request around it: it asks
    /// under other rules (`plugin_visitors::gate`: as if nothing were closed).
    pub(crate) async fn deciding_apart<F: std::future::Future>(work: F) -> F::Output {
        DECIDED.scope(std::cell::RefCell::default(), work).await
    }

    /// [`Self::deciding_once`], for tests outside the crate (the `testing` feature only).
    #[cfg(feature = "testing")]
    pub async fn deciding_once_for_tests<F: std::future::Future>(work: F) -> F::Output {
        Self::deciding_once(work).await
    }

    /// Update an entity the principal may edit, starting from its stored data (owner and
    /// language are never taken from a `load`-altered copy). `expected_revision` is the
    /// revision the principal edited (optimistic concurrency; a stale one is a conflict).
    pub async fn update(
        &self,
        principal: &Principal,
        id: Uuid,
        expected_revision: Uuid,
        edit: EntityEdit,
    ) -> Result<Entity> {
        self.update_logged(principal, id, expected_revision, edit, "Updated")
            .await
    }

    /// [`update`](Self::update) with `log` as the new revision's log message (a scheduled
    /// change records which schedule made it, in the same write).
    pub async fn update_logged(
        &self,
        principal: &Principal,
        id: Uuid,
        expected_revision: Uuid,
        edit: EntityEdit,
        log: &str,
    ) -> Result<Entity> {
        self.update_moving_logged(principal, id, expected_revision, edit, None, log)
            .await
    }

    /// [`update`](Self::update) of an item of a staged content type, making move `request` too.
    /// For such an item `expected_revision` is its latest revision (the pending one when there
    /// is one), the edit applies to its latest version and `edit.published` is not read: the
    /// stage decides (see [`crate::stages::items`]).
    pub async fn update_moving(
        &self,
        principal: &Principal,
        id: Uuid,
        expected_revision: Uuid,
        edit: EntityEdit,
        request: Option<&crate::stages::items::MoveRequest>,
    ) -> Result<Entity> {
        self.update_moving_logged(principal, id, expected_revision, edit, request, "Updated")
            .await
    }

    pub(crate) async fn update_moving_logged(
        &self,
        principal: &Principal,
        id: Uuid,
        expected_revision: Uuid,
        edit: EntityEdit,
        request: Option<&crate::stages::items::MoveRequest>,
        log: &str,
    ) -> Result<Entity> {
        let stored = self.load(principal, id, Operation::Update).await?;
        if let Some(set) = self.staged_item(&stored).await? {
            return self
                .stage_save(
                    principal,
                    stored,
                    &set,
                    expected_revision,
                    edit,
                    request,
                    log,
                )
                .await;
        }
        if request.is_some() {
            return Err(Error::invalid("move", msg!("kernel-access-no-stages")));
        }
        self.check_version_publish(principal, &stored, edit.published)
            .await?;
        // A field the principal may not see keeps its stored value, whatever the caller
        // passed (field access; eleventh review B5).
        let subtype = self
            .subtypes()
            .get(&stored.entity_type, &stored.subtype)
            .await?;
        let hidden = self.hidden_fields(principal, &stored, &subtype).await?;
        crate::text::as_author(
            principal,
            self.inner.entities.edit(
                id,
                expected_revision,
                crate::revisions::meta(principal, log),
                move |data| {
                    merge_edit(data, edit, &hidden);
                    Ok(())
                },
            ),
        )
        .await
    }

    /// The fields of `subtype` that `principal` may not see on `entity` (as stored).
    pub(crate) async fn hidden_fields(
        &self,
        principal: &Principal,
        entity: &Entity,
        subtype: &corlith_entity::Subtype,
    ) -> Result<std::collections::BTreeSet<String>> {
        let visible = crate::display::visible_fields(
            &self.inner.hooks,
            &self.inner.entities,
            principal,
            entity,
            subtype,
        )
        .await?;
        Ok(subtype
            .fields
            .iter()
            .map(|field| field.name.to_string())
            .filter(|name| !visible.contains(name))
            .collect())
    }

    /// Delete an entity the principal may delete (and, through the kernel's `before_delete`
    /// handler, every entity a `cascade` reference removes with it); returns it as it was.
    ///
    /// Each item it deletes is recorded in the audit log, with how many revisions went and the
    /// newest one's hash (`content.delete`; written in the deletion's own transaction and carried
    /// into the log after it: [`crate::revisions`]).
    pub async fn delete(&self, principal: &Principal, id: Uuid) -> Result<Entity> {
        self.delete_against(principal, id, None).await
    }

    /// [`delete`](Self::delete) held, when given, to revision `expected` of the item (its latest
    /// version's), compared inside the deletion's own transaction with the rows locked: a save
    /// made since is a conflict (forty-fourth review AK9).
    pub async fn delete_against(
        &self,
        principal: &Principal,
        id: Uuid,
        expected: Option<Uuid>,
    ) -> Result<Entity> {
        let entity = self.load(principal, id, Operation::Delete).await?;
        let context = query_context(principal, &entity.entity_type);
        let entities = &self.inner.entities;
        crate::revisions::recording(&crate::governance::author_of(principal), async {
            match expected {
                Some(expected) => entities.delete_expecting(id, context, expected).await,
                None => entities.delete_with_context(id, context).await,
            }
        })
        .await?;
        Ok(entity)
    }

    /// [`delete`](Self::delete) held to the whole set the caller listed — what goes with the item
    /// and what loses a reference to it, each at its revision —, compared inside the deletion's
    /// own transaction with the rows locked (forty-seventh review AN4;
    /// [`EntityService::delete_exactly`]): the new revision of each item it rewrote.
    pub(crate) async fn delete_exactly(
        &self,
        principal: &Principal,
        id: Uuid,
        held: &corlith_entity::DeletionHold,
    ) -> Result<std::collections::BTreeMap<Uuid, Uuid>> {
        let entity = self.load(principal, id, Operation::Delete).await?;
        let context = query_context(principal, &entity.entity_type);
        crate::revisions::recording(
            &crate::governance::author_of(principal),
            self.inner.entities.delete_exactly(id, context, held),
        )
        .await
    }

    /// Restore an earlier revision of an entity the principal may edit. A field the principal
    /// may not see keeps its current value (field access; twelfth review C3), and so does a
    /// field the entry form does not offer them (thirteenth review D14): a revert is a write
    /// like any other, and no write by a principal changes a field the form and the API would
    /// refuse them.
    ///
    /// An item of a staged content type keeps its stage and published state: the restored
    /// values are saved as its latest version (a pending one while it is published), never
    /// published or unpublished by the revert ([`crate::stages::items`]).
    pub async fn revert(&self, principal: &Principal, id: Uuid, revision: Uuid) -> Result<Entity> {
        self.revert_against(principal, id, revision, None, false)
            .await
    }

    /// [`revert`](Self::revert) made, when given, against revision `expected` of the item (its
    /// latest version for a staged one) — a change made since is a conflict — and, when
    /// `keep_status`, keeping the published state the item has as the restore is written: what
    /// a tool's plan read is what its commit restores over (forty-third review AJ8). The two are
    /// separate decisions (forty-fourth review AK9).
    pub async fn revert_against(
        &self,
        principal: &Principal,
        id: Uuid,
        revision: Uuid,
        expected: Option<Uuid>,
        keep_status: bool,
    ) -> Result<Entity> {
        let stored = self.load(principal, id, Operation::Update).await?;
        if let Some(set) = self.staged_item(&stored).await? {
            return self
                .stage_revert(principal, stored, &set, revision, expected)
                .await;
        }
        let restored = self.inner.entities.get_revision(revision).await?;
        // A version saved for review and never published (a pending version, replaced or
        // left when the type lost its stages) is not restored into the row: what review held
        // back would go out without it (seventeenth review H8). Saved under stages and never
        // published is all the history tells, so a draft of an item that was never published
        // is refused too.
        if restored.entity_id == stored.id && restored.stage.is_some() && !restored.status {
            return Err(Error::invalid(
                "revision",
                msg!("kernel-revert-unreviewed-version"),
            ));
        }
        if stored.is_translation() {
            self.check_version_publish(principal, &stored, restored.status)
                .await?;
        }
        let subtype = self
            .subtypes()
            .get(&stored.entity_type, &stored.subtype)
            .await?;
        let hidden = self.hidden_fields(principal, &stored, &subtype).await?;
        let display = self
            .inner
            .display
            .get()
            .ok_or_else(|| Error::internal("reverts need the entry forms"))?;
        let offered = display
            .offer(
                principal,
                &subtype,
                Some(&stored),
                corlith_display::DEFAULT_FORM,
            )
            .await?
            .fields();
        let mut kept = hidden.clone();
        kept.extend(
            subtype
                .fields
                .iter()
                .map(|field| field.name.to_string())
                .filter(|name| !offered.contains(name)),
        );
        // Restoring text is writing it: the reverting principal must be allowed its formats.
        crate::text::as_author(
            principal,
            self.inner.entities.revert_keeping(
                id,
                revision,
                crate::revisions::meta(principal, ""),
                &kept,
                corlith_entity::Restore {
                    expected,
                    keep_status,
                },
            ),
        )
        .await
    }

    /// [`revert`](Self::revert) of an item of a staged content type: the revision's title and
    /// the fields the principal may see and the entry form offers, over the latest version.
    async fn stage_revert(
        &self,
        principal: &Principal,
        stored: Entity,
        set: &crate::stages::StageSet,
        revision: Uuid,
        expected: Option<Uuid>,
    ) -> Result<Entity> {
        let restored = self.inner.entities.get_revision(revision).await?;
        if restored.entity_id != stored.id {
            return Err(Error::not_found(format!(
                "revision {revision} of entity {}",
                stored.id
            )));
        }
        // A revision of a pending version the principal may not see is not theirs to restore.
        let revisions = self.inner.entities.revisions(stored.id).await?;
        if self
            .hidden_revisions(principal, &stored, &revisions)
            .await?
            .contains(&revision)
        {
            return Err(Error::not_found(format!(
                "revision {revision} of entity {}",
                stored.id
            )));
        }
        let latest = self.inner.entities.latest(&stored).await?;
        let subtype = self
            .subtypes()
            .get(&stored.entity_type, &stored.subtype)
            .await?;
        let display = self
            .inner
            .display
            .get()
            .ok_or_else(|| Error::internal("reverts need the entry forms"))?;
        let offered = display
            .offer(
                principal,
                &subtype,
                Some(&stored),
                corlith_display::DEFAULT_FORM,
            )
            .await?
            .fields();
        let mut fields = restored.fields.clone();
        for field in &subtype.fields {
            let name = field.name.to_string();
            if offered.contains(&name) {
                continue;
            }
            match latest.fields.get(&name) {
                Some(value) => fields.insert(name, value.clone()),
                None => fields.remove(&name),
            };
        }
        let edit = EntityEdit {
            title: restored.title.clone(),
            published: latest.status,
            fields,
        };
        let expected = expected.unwrap_or_else(|| stored.latest_revision_id());
        // A restore: a file the revision named that was purged since is restored naming
        // nothing (thirty-second review Y1).
        corlith_entity::restoring(self.stage_save(
            principal,
            stored,
            set,
            expected,
            edit,
            None,
            &format!("Reverted to revision {revision}"),
        ))
        .await
    }

    /// Update several entities the principal may edit, all or nothing (one transaction:
    /// [`EntityService::update_many`]), each as [`update`](Self::update) would (from its stored
    /// data; hidden fields keep their stored values; the principal is the author). `changes`
    /// are `(id, the revision edited, the edit)`; `log` is every new revision's log message.
    pub async fn update_many(
        &self,
        principal: &Principal,
        changes: Vec<(Uuid, Uuid, EntityEdit)>,
        log: &str,
    ) -> Result<Vec<Entity>> {
        let mut planned = Vec::with_capacity(changes.len());
        for (id, expected_revision, edit) in changes {
            let stored = self.load(principal, id, Operation::Update).await?;
            self.check_version_publish(principal, &stored, edit.published)
                .await?;
            let subtype = self
                .subtypes()
                .get(&stored.entity_type, &stored.subtype)
                .await?;
            let hidden = self.hidden_fields(principal, &stored, &subtype).await?;
            let mut data = stored.data();
            merge_edit(&mut data, edit, &hidden);
            planned.push((id, expected_revision, data));
        }
        crate::text::as_author(
            principal,
            self.inner
                .entities
                .update_many(planned, crate::revisions::meta(principal, log)),
        )
        .await
    }

    /// The problems a save of `draft` (an unsaved edit of `stored`, or of a new item of
    /// `subtype` when `None`) by `principal` would meet: the same checks as the save, run with
    /// the principal as the author (formats, files, compositions, references), but without
    /// the `required` rules ([`EntityService::check_draft`]). Hidden fields are kept as stored,
    /// as on save. Nothing is written. What is stored, restored or rendered from unsaved data
    /// passes this first (twelfth review C1).
    pub async fn check_draft(
        &self,
        principal: &Principal,
        subtype: &corlith_entity::Subtype,
        stored: Option<&Entity>,
        edit: EntityEdit,
    ) -> Result<ValidationErrors> {
        let mut entity = match stored {
            Some(stored) => stored.clone(),
            None => crate::display::unsaved_item(subtype, principal),
        };
        let hidden = self.hidden_fields(principal, &entity, subtype).await?;
        // The draft's values over the stored ones (`null` empties a field), as the form's
        // save builds them.
        for (name, value) in edit.fields {
            if hidden.contains(&name) {
                continue;
            }
            if value.is_null() {
                entity.fields.remove(&name);
            } else {
                entity.fields.insert(name, value);
            }
        }
        entity.title = edit.title;
        entity.status = edit.published;
        crate::text::as_author(principal, self.inner.entities.check_draft(entity, stored)).await
    }
}

/// `data` (stored) with `edit` applied, except that the fields in `hidden` keep their stored
/// values (or stay empty) whatever the edit says (field access; eleventh review B5).
pub(crate) fn merge_edit(data: &mut EntityData, edit: EntityEdit, hidden: &BTreeSet<String>) {
    let kept = std::mem::replace(&mut data.fields, edit.fields);
    for name in hidden {
        match kept.get(name) {
            Some(value) => {
                data.fields.insert(name.clone(), value.clone());
            }
            None => {
                data.fields.remove(name);
            }
        }
    }
    data.title = edit.title;
    data.status = edit.published;
}

/// The admission class of `principal` (`corlith_plugin::admission::PrincipalClass`).
pub fn principal_class(principal: &Principal) -> &'static str {
    if principal.is_admin {
        "administrator"
    } else if principal.is_authenticated() {
        "authenticated"
    } else {
        "anonymous"
    }
}

/// The admission class of a principal `context` (as [`query_context`] builds it).
fn context_class(context: &Value) -> &'static str {
    if context.get("admin") == Some(&Value::Bool(true)) {
        "administrator"
    } else if context
        .get("account")
        .is_some_and(|account| !account.is_null())
    {
        "authenticated"
    } else {
        "anonymous"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("valid")
    }

    #[test]
    fn permission_ids_and_declarations() {
        assert_eq!(
            subtype_permission("content", "article", "create"),
            "content.article.create"
        );
        assert_eq!(view_permission("term", true), "term.view_published");
        assert_eq!(view_permission("term", false), "term.view_unpublished");
        let subtype = Subtype::new(name("content"), name("article"), "Article");
        let ids: Vec<String> = subtype_permissions(&subtype)
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(
            ids,
            [
                "content.article.create",
                "content.article.edit_own",
                "content.article.edit_any",
                "content.article.delete_own",
                "content.article.delete_any",
                "content.article.translate_own",
                "content.article.translate_any"
            ]
        );
        let def = EntityTypeDef::new(name("content"), "Content");
        let titles: Vec<String> = type_permissions(&def)
            .into_iter()
            .map(|p| p.title.to_string())
            .collect();
        assert_eq!(
            titles,
            ["Content: view published", "Content: view unpublished"]
        );
        assert_eq!(
            serde_json::to_value(Operation::Update).expect("json"),
            json!("update")
        );
        assert_eq!(
            access_hooks(&name("content"), &name("article")),
            [
                "entity.access",
                "entity.content.access",
                "entity.content.article.access"
            ]
        );
    }

    #[test]
    fn contexts_round_trip_and_fail_closed() {
        let account = Uuid::now_v7();
        let mut principal = Principal::anonymous(["content.view_published", "user.view"]);
        principal.user = Some(corlith_auth::UserSummary {
            id: account,
            username: "eve".into(),
            email: "eve@example.com".into(),
        });
        let context = query_context(&principal, &name("content"));
        // Only the permissions on this entity type are passed on.
        assert_eq!(context["permissions"], json!(["content.view_published"]));
        let grants = Grants::from_context(&context).expect("principal context");
        assert_eq!(grants.account, Some(account));
        assert!(grants.can("content.view_published"));
        assert!(!grants.can("user.view"));
        for bad in [
            Value::Null,
            json!({}),
            json!({ "kind": "system" }),
            plugin_context(&name("spy")),
            json!({ "kind": "principal", "account": "nope", "admin": false, "permissions": [] }),
            json!({ "kind": "principal", "account": null, "admin": "yes", "permissions": [] }),
            json!({ "kind": "principal", "account": null, "admin": false, "permissions": [1] }),
            json!({ "kind": "principal", "account": 5, "admin": false, "permissions": [] }),
        ] {
            assert_eq!(Grants::from_context(&bad), None, "{bad}");
        }
    }

    /// The restriction is exactly the set form of `permitted(View)`: checked for every
    /// combination of view and subtype permissions, ownership and status.
    #[test]
    fn view_restriction_matches_the_single_entity_rule() {
        let content = name("content");
        let subtypes = [name("article"), name("page")];
        let me = Uuid::now_v7();
        let other = Uuid::now_v7();
        let candidates: Vec<String> = ["content.view_published", "content.view_unpublished"]
            .into_iter()
            .map(str::to_owned)
            .chain(
                SUBTYPE_ACTIONS[1..]
                    .iter()
                    .map(|action| subtype_permission("content", "article", action)),
            )
            .collect();
        for mask in 0u32..(1 << candidates.len()) {
            for account in [None, Some(me)] {
                let grants = Grants {
                    account,
                    admin: false,
                    permissions: candidates
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, p)| p.clone())
                        .collect(),
                };
                let restriction = grants.view_restriction(&content, &subtypes);
                for subtype in &subtypes {
                    for owner in [None, Some(me), Some(other)] {
                        for published in [true, false] {
                            let target = Target {
                                entity_type: &content,
                                subtype,
                                owner,
                                published,
                                entity: None,
                            };
                            let expected = grants.permitted(Operation::View, &target);
                            let matched = restriction
                                .as_ref()
                                .is_none_or(|r| matches(r, subtype, owner, published));
                            assert_eq!(
                                matched, expected,
                                "{grants:?} {subtype} {owner:?} {published}"
                            );
                        }
                    }
                }
            }
        }
        let admin = Grants {
            admin: true,
            ..Grants::default()
        };
        assert_eq!(admin.view_restriction(&content, &subtypes), None);
    }

    /// A translator's rights reach the translations into their languages, of the subtypes they
    /// translate, and nothing of the originals; the set form agrees with the single rule.
    #[test]
    fn translators_reach_translations_into_their_languages_only() {
        let content = name("content");
        let article = name("article");
        let me = Uuid::now_v7();
        let entity = |language: &str, translation: bool, owner: Option<Uuid>| Entity {
            id: Uuid::now_v7(),
            entity_type: content.clone(),
            subtype: article.clone(),
            title: "t".into(),
            status: false,
            owner_id: owner,
            language: language.into(),
            fields: serde_json::Map::new(),
            revision_id: Uuid::now_v7(),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            translation_of: translation.then(Uuid::now_v7),
            stage: None,
            pending: None,
        };
        for (action, owned_only) in [("translate_any", false), ("translate_own", true)] {
            let grants = Grants {
                account: Some(me),
                admin: false,
                permissions: [
                    subtype_permission("content", "article", action),
                    translate_permission("fr"),
                ]
                .into_iter()
                .collect(),
            };
            for (language, translation, owner, expected) in [
                ("fr", true, Some(me), true),
                ("fr", true, None, !owned_only),
                ("de", true, Some(me), false),
                ("fr", false, Some(me), false),
            ] {
                let row = entity(language, translation, owner);
                let target = Target::entity(&row);
                for operation in [Operation::View, Operation::Update, Operation::Delete] {
                    assert_eq!(
                        grants.permitted(operation, &target),
                        expected,
                        "{action} {operation:?} {language} {translation} {owner:?}"
                    );
                }
                assert!(!grants.permitted(Operation::Create, &target));
            }
            let Some(Restriction::AnyOf(visible)) =
                grants.view_restriction(&content, std::slice::from_ref(&article))
            else {
                panic!("a restriction");
            };
            let mut expected = vec![
                Restriction::Subtypes(vec![article.clone()]),
                Restriction::Translation(true),
                Restriction::Languages(vec!["fr".into()]),
            ];
            if owned_only {
                // The original's owner decides (thirteenth review D23).
                expected.push(Restriction::Original(Box::new(Restriction::Owner(me))));
            }
            assert_eq!(visible, [Restriction::AllOf(expected)]);
        }
        // The language permission alone, or the subtype's alone, gives nothing.
        for permissions in [
            vec![translate_permission("fr")],
            vec![subtype_permission("content", "article", "translate_any")],
        ] {
            let grants = Grants {
                account: Some(me),
                admin: false,
                permissions: permissions.into_iter().collect(),
            };
            let row = entity("fr", true, Some(me));
            assert!(!grants.permitted(Operation::Update, &Target::entity(&row)));
        }
    }

    fn matches(
        restriction: &Restriction,
        subtype: &Identifier,
        owner: Option<Uuid>,
        published: bool,
    ) -> bool {
        match restriction {
            Restriction::Status(status) => *status == published,
            Restriction::Owner(id) => owner == Some(*id),
            Restriction::Subtypes(list) => list.contains(subtype),
            Restriction::AllOf(list) => list.iter().all(|r| matches(r, subtype, owner, published)),
            Restriction::AnyOf(list) => list.iter().any(|r| matches(r, subtype, owner, published)),
            Restriction::Not(inner) => !matches(inner, subtype, owner, published),
            // The rows this decides on are originals (the single-entity rule's targets): not a
            // translation, so no original of theirs matches anything.
            Restriction::Translation(translation) => !*translation,
            Restriction::Original(_) => false,
            other => panic!("unexpected restriction {other:?}"),
        }
    }
}
