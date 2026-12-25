//! Which hooks a plugin may receive, what it sees and what its reply may change.
//!
//! A hook payload is data like any other a plugin reaches, so hooks are gated by the same
//! capabilities as host imports. Every hook has a *class* ([`HookClass`]): the data it
//! carries ([`Data`]) and what a handler's reply can do ([`Effect`]). The rule, enforced in
//! one place ([`HookPolicy`]):
//!
//! | Data | Needed to receive | Needed to influence (alter, veto, add) | Delivered |
//! |---|---|---|---|
//! | [`Data::Entity`]`(T)` | `entity:read:T` | `entity:write:T` | the payload with the visitor minimised (below); without write the reply is ignored and errors never veto |
//! | [`Data::Page`] (`page.props`) | nothing | nothing | the shared props **without** the visitor's `auth`, `flash`, `errors` and `old`, and without the visitor's `menu` unless `visitor:read` is granted; the reply may only add new keys and never set a key it was not shown |
//! | [`Data::Own`] (`<id>.<…>`) | nothing | nothing | the payload: hooks in the plugin's own namespace are addressed to it alone |
//! | [`Data::Visits`] (`page.viewed`) | `visits:read` | nothing (the reply is ignored) | batches of page views that name no visitor; anything else in the payload is removed |
//! | [`Data::Head`] (`page.head`) | `page:head` | `page:head` | the page, without what other plugins added; the reply is checked metadata ([`crate::services::Head`]), never markup |
//! | [`Data::Event`] ([`EVENTS`]) | `visits:read`, `files:grant`, `mail:send` or `accounts:observe` | nothing (the reply is ignored) | batches of typed events, searches without what may name a person; what is about a plugin's own piece, link or file reaches that plugin only |
//! | [`Data::Open`] | nothing | nothing | the payload (only for hooks a module registers as carrying no site data) |
//!
//! Anything else is refused: a hook nobody classified is never delivered to a plugin.
//!
//! **Scopes.** Entity, subtype and field hooks fire as `<kind>.<event>`,
//! `<kind>.<type>.<event>` and `<kind>.<type>.<subtype>.<event>` (plus per field and per
//! field type for `normalize_field`). Plugins may subscribe only to the forms that name
//! the entity type (`entity.content.before_save`, `entity.content.article.before_save`,
//! `entity.content.article.body.normalize_field`); the broad forms (`entity.before_save`,
//! `field_type.text.normalize_field`) are refused. This is the safer of the two possible
//! designs: what a plugin can see is decided entirely by its manifest, reviewable at
//! consent time, and never by parsing a payload at dispatch; an entity type created later
//! can never reach a plugin through a broad subscription; and every delivered payload is
//! fully covered by a named capability. (As defence in depth, a payload whose own
//! `entity_type` differs from the hook's is not delivered either.)
//!
//! **The visitor.** Access and listing hooks (`entity.<T>.access`, `restrict_query`,
//! `before_delete`) carry the principal they are evaluated for. Without
//! [`Capability::VisitorRead`] a plugin sees only `authenticated` (whether the visitor is
//! signed in) in place of `account` and `roles`, and a principal `context` reduced to
//! `{kind, authenticated, admin, permissions}`, where `permissions` are the visitor's
//! permissions on the hook's entity type (the kernel already narrows them to that type).
//! With `visitor:read` it sees the payload as the kernel built it. The reduction happens
//! here, at delivery, whatever the caller passes, and an altering reply cannot change the
//! hidden values (they are put back from the original).
//!
//! **Failure semantics** ([`FAILURE_TABLE`], [`HookPolicy::on_failure`]). What a failed
//! delivery means to the caller is decided per class, never by the reason it failed:
//!
//! | Class | busy | suspended | timeout | trap | denied |
//! |---|---|---|---|---|---|
//! | `notify` (reply ignored) | ignore | ignore | ignore | ignore | ignore |
//! | `observe` (read-only delivery of any class) | ignore | ignore | ignore | ignore | ignore |
//! | `veto` (`before_delete`) | veto | veto | veto | veto | veto |
//! | `collect` (`validate`, `restrict_query`, `access`) | deny | deny | deny | deny | deny |
//! | `alter` (`before_save`, `normalize_field`, `load`, own hooks) | veto | veto | veto | veto | veto |
//! | `extend` (`page.props`) | skip | skip | skip | skip | skip |
//! | `describe` (`page.head`) | skip | skip | skip | skip | skip |
//!
//! *deny*: the access check or listing is refused; *veto*: the operation fails with the
//! error; *skip*: the payload passes on unchanged, as if the plugin were not subscribed;
//! *ignore*: nothing depends on the reply, so nothing happens. Security-relevant classes
//! (`veto`, `collect`, `alter`) always fail closed: an altering plugin may be sanitising
//! what it alters (on `load` as much as on `before_save`), so skipping it would serve what it
//! exists to clean. *busy* covers a full queue and an
//! exhausted time budget; *timeout* also a call that spent its time waiting behind other
//! plugins (`Behind`: no fault of its own); *denied* a delivery the current classification or grant no
//! longer allows. The manager applies the table to bus deliveries itself (a failure of a
//! `skip`/`ignore` class is answered with the unchanged payload; any other failure is
//! returned as the error), so a caller only has to treat an error as a veto or denial —
//! `try_filter` / `dispatch` with "any error denies" — and never isolate the errors of a
//! fail-closed class.
//!
//! **Absence fails like failure.** A plugin subscribing to a `collect`, `veto` or `alter`
//! hook on entities with the authority to influence it is *security-critical*
//! ([`HookPolicy::restrictions`], or `security_critical = true` in its manifest). While it
//! is installed and meant to be enabled but not running, its restriction hooks are
//! answered as the `suspended` column says (deny, veto) by stubs the manager registers in
//! its place, until an administrator enables, disables or uninstalls it: a plugin being
//! absent is never more permissive than a plugin failing.
//!
//! **Listings.** Without `visitor:read`, a `restrict_query` payload's `query` is reduced to
//! the `subtypes` it is limited to; the owner, title search, conditions and paging are the
//! visitor's own input.
//!
//! **Checks.** Subscriptions are checked against the manifest's requested capabilities at
//! install and against the grant whenever the plugin starts (enable, upgrade, activate,
//! startup); at dispatch the live grant and classification are checked again, so a hook
//! whose classification or grant changed stops being delivered.
//!
//! **Extending.** Modules that fire hooks of their own register their classification
//! ([`HookPolicy::register`], [`HookPolicy::register_entity_event`]) and reserve their
//! namespace ([`HookPolicy::reserve_namespace`]) so no plugin id can claim it as its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{PoisonError, RwLock};

use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::Capability;

/// What a hook's payload contains, which decides what is needed to receive it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", content = "entity_type", rename_all = "snake_case")]
pub enum Data {
    /// Entities (or subtype and field definitions) of exactly this entity type.
    Entity(Identifier),
    /// The shared props of the page being rendered; visitor data is removed first.
    Page,
    /// The plugin's own namespace (`<id>.<…>`).
    Own,
    /// Page views without their visitors (`page.viewed`).
    Visits,
    /// The page whose metadata is being written (`page.head`).
    Head,
    /// What happened on public pages or to accounts, in batches that name no visitor beyond
    /// what the event is about.
    Event(Event),
    /// No site data (only by explicit registration).
    Open,
}

/// An event of the core that a plugin may be told of ([`EVENTS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    PieceInteracted,
    PageMissing,
    PageMeasured,
    SearchPerformed,
    SearchChosen,
    LinkFollowed,
    FileServed,
    AccountCreated,
    AccountSignedIn,
    MailResult,
}

/// The hooks of the [`Event`]s.
pub const EVENTS: &[(&str, Event)] = &[
    ("piece.interacted", Event::PieceInteracted),
    ("page.missing", Event::PageMissing),
    ("page.measured", Event::PageMeasured),
    ("search.performed", Event::SearchPerformed),
    ("search.chosen", Event::SearchChosen),
    ("link.followed", Event::LinkFollowed),
    ("file.served", Event::FileServed),
    ("account.created", Event::AccountCreated),
    ("account.signed_in", Event::AccountSignedIn),
    ("mail.result", Event::MailResult),
];

impl Event {
    fn capability(self) -> Capability {
        match self {
            Self::AccountCreated | Self::AccountSignedIn => Capability::AccountsObserve,
            Self::FileServed => Capability::FilesGrant,
            Self::MailResult => Capability::MailSend,
            _ => Capability::VisitsRead,
        }
    }

    /// Whether it is about something of one plugin's own (its piece, its link, its file), so
    /// the payload names that plugin (`package`) and reaches no other.
    fn is_own(self) -> bool {
        matches!(
            self,
            Self::PieceInteracted
                | Self::PageMeasured
                | Self::LinkFollowed
                | Self::FileServed
                | Self::MailResult
        )
    }

    /// The payload with nothing in it but what the event's type has.
    fn typed(self, payload: &Value) -> Value {
        use crate::visitors::{
            AccountEvent, FileServed, LinkFollowed, PageMeasured, PageMissing, PieceInteracted,
            SearchChosen, SearchPerformed, safe_words,
        };
        match self {
            Self::PieceInteracted => batch::<PieceInteracted>(payload, |_| ()),
            Self::PageMissing => batch::<PageMissing>(payload, |event| {
                without_query(&mut event.path);
            }),
            Self::PageMeasured => batch::<PageMeasured>(payload, |event| {
                without_query(&mut event.path);
            }),
            Self::SearchPerformed => batch::<SearchPerformed>(payload, |event| {
                event.words = safe_words(&event.words);
            }),
            Self::SearchChosen => batch::<SearchChosen>(payload, |event| {
                event.words = safe_words(&event.words);
                without_query(&mut event.path);
            }),
            Self::LinkFollowed => batch::<LinkFollowed>(payload, |_| ()),
            Self::FileServed => batch::<FileServed>(payload, |_| ()),
            Self::MailResult => batch::<crate::outside::MailResult>(payload, |_| ()),
            Self::AccountCreated | Self::AccountSignedIn => batch::<AccountEvent>(payload, |_| ()),
        }
    }
}

/// A query may name a person (`?email=…`).
fn without_query(path: &mut String) {
    if let Some(end) = path.find(['?', '#']) {
        path.truncate(end);
    }
}

fn batch<T: serde::de::DeserializeOwned + Serialize>(
    payload: &Value,
    clean: impl Fn(&mut T),
) -> Value {
    let read = serde_json::from_value::<crate::visitors::Batch<T>>(payload.clone());
    let mut batch = read.unwrap_or_else(|error| {
        tracing::error!(%error, "malformed events withheld from plugins");
        crate::visitors::Batch::default()
    });
    batch.events.iter_mut().for_each(clean);
    serde_json::to_value(batch).unwrap_or_default()
}

/// What a handler's reply can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Notified after the fact; the reply is ignored.
    Notify,
    /// May abort the operation by failing; the reply is ignored.
    Veto,
    /// The replies of all handlers are combined (validation errors, query restrictions):
    /// a handler can only add, and its failure vetoes.
    Collect,
    /// The reply replaces the payload (identity fields excepted).
    Alter,
    /// The reply may only add new top-level keys.
    Extend,
    /// The reply is a [`crate::services::Head`] (or `null`), checked and added to the
    /// payload's `heads`, which no plugin sees.
    Describe,
}

/// The class of one hook.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct HookClass {
    pub data: Data,
    pub effect: Effect,
}

/// Keys of `page.props` that describe the visitor and are removed before a plugin sees
/// the payload (and that a reply may not set).
pub const VISITOR_KEYS: &[&str] = &["auth", "flash", "errors", "old"];

/// Keys of `page.props` that are built per visitor and delivered only with
/// [`Capability::VisitorRead`] (a reply may never set them).
pub const VISITOR_READ_PAGE_KEYS: &[&str] = &["menu"];

/// Top-level keys of entity hook payloads that identify the visitor (access hooks); without
/// `visitor:read` they are replaced by `authenticated`.
const PRINCIPAL_KEYS: &[&str] = &["account", "roles"];

/// Why a delivery failed, as far as the caller is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// Refused at once: the plugin's or the site's queue is full, or the plugin used up its
    /// time budget.
    Busy,
    /// The circuit breaker suspended the plugin after repeated faults.
    Suspended,
    /// The call hit its wall-clock deadline.
    Timeout,
    /// The call ran and hit its deadline, but mostly waited behind other plugins: no fault of the
    /// plugin, and not to be repeated either, since part of its work may be done.
    Behind,
    /// Any other sandbox fault: trap, panic, fuel, memory, resource or host-call limit.
    Trap,
    /// The current classification or grant no longer allows the delivery.
    Denied,
}

impl Failure {
    pub const ALL: [Failure; 6] = [
        Failure::Busy,
        Failure::Suspended,
        Failure::Timeout,
        Failure::Behind,
        Failure::Trap,
        Failure::Denied,
    ];

    /// Which failure `error` is (`None`: the plugin answered, with an error of its own or
    /// a reply its class refuses; such errors are the plugin's veto or invalid reply).
    pub fn of(error: &Error) -> Option<Self> {
        match error {
            Error::AccessDenied(_) => Some(Self::Denied),
            Error::Plugin(message) => {
                if message.starts_with("busy") || message.starts_with("budget") {
                    Some(Self::Busy)
                } else if message.starts_with("suspended") {
                    Some(Self::Suspended)
                } else if message.starts_with("behind") {
                    Some(Self::Behind)
                } else if message.starts_with("deadline exceeded") {
                    Some(Self::Timeout)
                } else if crate::guard::is_fault(error) {
                    Some(Self::Trap)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// What a failed delivery means to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnFailure {
    /// The access check or listing is refused.
    Deny,
    /// The operation fails with the error.
    Veto,
    /// The payload passes on unchanged, as if the plugin were not subscribed.
    Skip,
    /// Nothing depends on the reply.
    Ignore,
}

impl OnFailure {
    /// Whether the caller must treat the failure as a refusal.
    pub fn fails_closed(self) -> bool {
        matches!(self, Self::Deny | Self::Veto)
    }
}

/// One row of [`FAILURE_TABLE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FailureRule {
    /// The row name used in the documentation.
    pub class: &'static str,
    /// What it covers.
    pub covers: &'static str,
    /// The outcome for each failure, in [`Failure::ALL`] order.
    pub outcomes: [OnFailure; 6],
}

impl FailureRule {
    pub fn outcome(&self, failure: Failure) -> OnFailure {
        let index = Failure::ALL
            .iter()
            .position(|known| *known == failure)
            .unwrap_or_default();
        self.outcomes[index]
    }
}

const fn row(class: &'static str, covers: &'static str, outcome: OnFailure) -> FailureRule {
    FailureRule {
        class,
        covers,
        outcomes: [outcome; 6],
    }
}

/// The failure semantics of every hook class, as data (see the module documentation).
pub const FAILURE_TABLE: &[FailureRule] = &[
    row(
        "notify",
        "notifications: the reply is ignored",
        OnFailure::Ignore,
    ),
    row(
        "observe",
        "read-only deliveries of any class: the reply never counts",
        OnFailure::Ignore,
    ),
    row("veto", "`before_delete`", OnFailure::Veto),
    row(
        "collect",
        "`validate`, `restrict_query`, `access`",
        OnFailure::Deny,
    ),
    row(
        "alter",
        "`before_save`, `normalize_field`, `load`, hooks in the plugin's own namespace",
        OnFailure::Veto,
    ),
    row("extend", "`page.props`: additions only", OnFailure::Skip),
    row(
        "describe",
        "`page.head`: checked metadata, added to what others gave",
        OnFailure::Skip,
    ),
];

fn rule(class: &str) -> &'static FailureRule {
    FAILURE_TABLE
        .iter()
        .find(|rule| rule.class == class)
        .unwrap_or(&FAILURE_TABLE[2])
}

/// Top-level keys of entity payloads that identify what the operation is about; an
/// altering reply may not change them.
const FROZEN_KEYS: &[&str] = &[
    "entity_type",
    "subtype",
    "id",
    "original",
    // `load`: the originals of the translations in the batch (fourteenth review E1); a later
    // handler decides on them.
    "originals",
    "field",
    "field_type",
    "settings",
    "revision_id",
    "revision",
    "reverted_from",
    "context",
    "query",
    // An item's review stage and its pending revision are the kernel's `stages` module's to
    // change, through a move, never a hook reply's.
    "stage",
    "pending",
];
/// Keys of each entity in an `entities` list (`load`) that an altering reply may not
/// change. `status` and `owner_id` are among them: access is decided on loaded entities,
/// so a load-time rewrite of either could grant access no permission did (a plugin that
/// may write the type changes them through a save, with its validation and revision).
const FROZEN_ENTITY_KEYS: &[&str] = &[
    "entity_type",
    "subtype",
    "id",
    "revision_id",
    "status",
    "owner_id",
    "stage",
    "pending",
];

impl HookClass {
    pub fn new(data: Data, effect: Effect) -> Self {
        Self { data, effect }
    }

    /// Whether a notification of this class is kept for a plugin that has no place for it now
    /// ([`crate::Host::keep_notification`]): all but the counts of visits, searches and the like,
    /// and what a plugin reads along of hooks that ask something.
    pub fn is_kept(&self) -> bool {
        self.effect == Effect::Notify
            && match &self.data {
                Data::Event(event) => matches!(
                    event,
                    Event::AccountCreated | Event::AccountSignedIn | Event::MailResult
                ),
                Data::Visits => false,
                _ => true,
            }
    }

    /// Whether this is a restriction-class hook whose decisions may be cached: a
    /// `collect` (`access`, `restrict_query`, `validate`) or `veto` (`before_delete`) hook on
    /// entities. See [`crate::admission::DecisionCache`].
    pub fn is_restriction(&self) -> bool {
        matches!(self.data, Data::Entity(_))
            && matches!(self.effect, Effect::Collect | Effect::Veto)
    }

    /// What a delivery of this class to a plugin that is *installed and meant to be
    /// enabled but not running* means (`None`: nothing, the hook is simply absent). The
    /// security-relevant classes on entities — `collect`, `veto` and `alter`, delivered
    /// with the authority to influence them — fail closed exactly as a failed delivery
    /// does (the `suspended` column of [`FAILURE_TABLE`]): absence is never more
    /// permissive than failure.
    pub fn when_absent(&self, full: bool) -> Option<OnFailure> {
        if !matches!(self.data, Data::Entity(_)) {
            return None;
        }
        let outcome = self.failure_rule("", full).outcome(Failure::Suspended);
        outcome.fails_closed().then_some(outcome)
    }

    /// The capability needed to receive the hook at all.
    pub fn read_capability(&self) -> Option<Capability> {
        match &self.data {
            Data::Entity(entity_type) => Some(Capability::EntityRead(entity_type.clone())),
            Data::Visits => Some(Capability::VisitsRead),
            Data::Head => Some(Capability::PageHead),
            Data::Event(event) => Some(event.capability()),
            Data::Page | Data::Own | Data::Open => None,
        }
    }

    /// The capability needed for the reply to count, if the hook can be influenced.
    pub fn influence_capability(&self) -> Option<Capability> {
        match (&self.data, self.effect) {
            (_, Effect::Notify) => None,
            (Data::Entity(entity_type), _) => Some(Capability::EntityWrite(entity_type.clone())),
            _ => None,
        }
    }

    /// One sentence for the consent screen: what the plugin sees and can change.
    pub fn description(&self) -> Text {
        let (data, entity_type) = match &self.data {
            Data::Entity(entity_type) => ("entity", entity_type.as_str()),
            Data::Page => ("page", ""),
            Data::Own => ("own", ""),
            Data::Visits => ("visits", ""),
            Data::Head => ("head", ""),
            Data::Event(Event::AccountCreated | Event::AccountSignedIn) => ("accounts", ""),
            Data::Event(event) if event.is_own() => ("own_events", ""),
            Data::Event(_) => ("events", ""),
            Data::Open => ("open", ""),
        };
        let entity = matches!(self.data, Data::Entity(_));
        let effect = match (entity, self.effect) {
            (_, Effect::Notify) => "notify",
            (true, Effect::Veto) => "entity_veto",
            (true, Effect::Collect) => "entity_collect",
            (true, Effect::Alter) => "entity_alter",
            (_, Effect::Extend) => "extend",
            (_, Effect::Describe) => "describe",
            (false, Effect::Veto) => "veto",
            (false, Effect::Collect) => "collect",
            (false, Effect::Alter) => "alter",
        };
        msg!(
            "plugin-hook-description",
            data = data,
            effect = effect,
            entity_type = entity_type
        )
        .into()
    }

    /// What the plugin is given without `visitor:read`: see
    /// [`prepare_for`](Self::prepare_for).
    pub fn prepare(&self, payload: &Value) -> Value {
        self.prepare_for(payload, &BTreeSet::new())
    }

    /// What a plugin holding `granted` is given: page props without the visitor's data
    /// (and without the menu unless `visitor:read` is granted); entity payloads with the
    /// visitor minimised unless `visitor:read` is granted (see the module documentation).
    pub fn prepare_for(&self, payload: &Value, granted: &BTreeSet<Capability>) -> Value {
        let visitor = granted.contains(&Capability::VisitorRead);
        if !visitor
            && let Value::Object(map) = payload
            && map.contains_key(crate::admission::PrincipalClass::KEY)
        {
            // Who the hook is fired for is admission data, delivered only with
            // `visitor:read`, whatever the hook.
            let mut map = map.clone();
            map.remove(crate::admission::PrincipalClass::KEY);
            return self.prepare_for(&Value::Object(map), granted);
        }
        match (&self.data, payload) {
            (Data::Page, Value::Object(map)) => Value::Object(
                map.iter()
                    .filter(|(key, _)| {
                        !VISITOR_KEYS.contains(&key.as_str())
                            && (visitor || !VISITOR_READ_PAGE_KEYS.contains(&key.as_str()))
                    })
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            // Anything in a page view beyond what the type has may name the visitor.
            (Data::Visits, payload) => {
                let visits: crate::services::Visits = serde_json::from_value(payload.clone())
                    .unwrap_or_else(|error| {
                        tracing::error!(%error, "malformed page views withheld from plugins");
                        crate::services::Visits::default()
                    });
                serde_json::to_value(visits).unwrap_or_default()
            }
            (Data::Event(event), payload) => event.typed(payload),
            (Data::Head, Value::Object(map)) => Value::Object(
                map.iter()
                    .filter(|(key, _)| key.as_str() != HEADS)
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            (Data::Entity(_), Value::Object(_)) if !visitor => minimise_principal(payload),
            _ => payload.clone(),
        }
    }

    /// Which row of [`FAILURE_TABLE`] applies to a hook of this class, delivered with
    /// (`full == true`) or without the authority to influence it. (The hook name is part
    /// of the signature so a class may one day distinguish events; today the row depends
    /// on the class alone.)
    pub fn failure_rule(&self, _hook: &str, full: bool) -> &'static FailureRule {
        if !full {
            return rule("observe");
        }
        match (&self.data, self.effect) {
            (_, Effect::Notify) => rule("notify"),
            (_, Effect::Veto) => rule("veto"),
            (_, Effect::Collect) => rule("collect"),
            (_, Effect::Extend) => rule("extend"),
            (_, Effect::Describe) => rule("describe"),
            (_, Effect::Alter) => rule("alter"),
        }
    }

    /// Turn a full-authority handler's `reply` to `input` (the payload as the bus passed
    /// it) into what the bus gets back, refusing a reply that changes what the class does
    /// not let it change. Assumes the handler was given [`prepare`](Self::prepare)`(input)`.
    pub fn accept_reply(&self, hook: &str, input: &Value, reply: Value) -> Result<Value> {
        self.accept_reply_for(hook, input, &self.prepare(input), reply)
    }

    /// [`accept_reply`](Self::accept_reply) for a handler that was given `delivered`
    /// ([`prepare_for`](Self::prepare_for)`(input, granted)`): keys it was not shown can
    /// never be set, and visitor data hidden from it is restored from `input`.
    pub fn accept_reply_for(
        &self,
        hook: &str,
        input: &Value,
        delivered: &Value,
        reply: Value,
    ) -> Result<Value> {
        let accepted = self.accept_reply_inner(hook, input, delivered, reply)?;
        Ok(match self.effect {
            // Replies that become the next handler's payload.
            Effect::Alter | Effect::Extend | Effect::Describe => {
                pin_principal_class(input, accepted)
            }
            Effect::Notify | Effect::Collect | Effect::Veto => accepted,
        })
    }

    fn accept_reply_inner(
        &self,
        hook: &str,
        input: &Value,
        delivered: &Value,
        reply: Value,
    ) -> Result<Value> {
        let refuse = |why: &str| {
            Err(Error::plugin(format!(
                "reply to hook `{hook}` refused: {why}"
            )))
        };
        match self.effect {
            Effect::Notify | Effect::Collect => Ok(reply),
            Effect::Veto => Ok(input.clone()),
            Effect::Describe => {
                let mut next = input.clone();
                if reply.is_null() {
                    return Ok(next);
                }
                let head: crate::services::Head = match serde_json::from_value(reply) {
                    Ok(head) => head,
                    Err(error) => return refuse(&error.to_string()),
                };
                if let Err(error) = head.check() {
                    return refuse(&error.message);
                }
                let Some(page) = next.as_object_mut() else {
                    return refuse("expected an object");
                };
                let heads = page
                    .entry(HEADS)
                    .or_insert_with(|| Value::Array(Vec::new()));
                match (heads, serde_json::to_value(head)) {
                    (Value::Array(heads), Ok(head)) => heads.push(head),
                    _ => return refuse("expected a list of metadata"),
                }
                Ok(next)
            }
            Effect::Extend => {
                let (Value::Object(base), Value::Object(added)) = (input, &reply) else {
                    return refuse("expected an object");
                };
                let mut merged = base.clone();
                for (key, value) in added {
                    if VISITOR_KEYS.contains(&key.as_str()) && self.data == Data::Page {
                        return refuse(&format!("`{key}` describes the visitor"));
                    }
                    if base.contains_key(key) && delivered.get(key).is_none() {
                        return refuse(&format!("`{key}` was not shown to the plugin"));
                    }
                    match delivered.get(key) {
                        Some(existing) if existing != value => {
                            return refuse(&format!("existing key `{key}` was changed"));
                        }
                        Some(_) => {}
                        None => {
                            merged.insert(key.clone(), value.clone());
                        }
                    }
                }
                if let Value::Object(delivered) = &delivered
                    && let Some(key) = delivered.keys().find(|key| !added.contains_key(*key))
                {
                    return refuse(&format!("existing key `{key}` was removed"));
                }
                Ok(Value::Object(merged))
            }
            Effect::Alter => match &self.data {
                Data::Entity(_) => {
                    check_identity(delivered, &reply).map_err(|why| {
                        Error::plugin(format!("reply to hook `{hook}` refused: {why}"))
                    })?;
                    Ok(restore_principal(input, delivered, reply))
                }
                _ => Ok(reply),
            },
        }
    }
}

/// An entity hook payload with the visitor reduced to what every subscriber may know:
/// the principal as described in the module documentation, the explicit principal class
/// removed, and a listing's `query` reduced to the `subtypes` it is limited to (the rest —
/// owner, title search, conditions, paging — is the visitor's own input, delivered only
/// with `visitor:read`).
fn minimise_principal(payload: &Value) -> Value {
    let Value::Object(map) = payload else {
        return payload.clone();
    };
    let mut out = map.clone();
    out.remove(crate::admission::PrincipalClass::KEY);
    if let Some(Value::Object(query)) = map.get("query") {
        let mut reduced = serde_json::Map::new();
        reduced.insert(
            "subtypes".to_owned(),
            query.get("subtypes").cloned().unwrap_or(Value::Null),
        );
        out.insert("query".to_owned(), Value::Object(reduced));
    }
    if let Some(account) = map.get("account") {
        for key in PRINCIPAL_KEYS {
            out.remove(*key);
        }
        out.insert("authenticated".to_owned(), Value::Bool(!account.is_null()));
    }
    if let Some(Value::Object(context)) = map.get("context")
        && context.get("kind").and_then(Value::as_str) == Some("principal")
    {
        let mut reduced = serde_json::Map::new();
        reduced.insert("kind".to_owned(), Value::from("principal"));
        reduced.insert(
            "authenticated".to_owned(),
            Value::Bool(
                context
                    .get("account")
                    .is_some_and(|account| !account.is_null()),
            ),
        );
        for key in ["admin", "permissions"] {
            if let Some(value) = context.get(key) {
                reduced.insert(key.to_owned(), value.clone());
            }
        }
        out.insert("context".to_owned(), Value::Object(reduced));
    }
    Value::Object(out)
}

/// An accepted reply names the same principal class as the input (or none, when the input
/// named none): no handler can move the next handler's call into another admission
/// partition, with or without `visitor:read`.
fn pin_principal_class(input: &Value, reply: Value) -> Value {
    let Value::Object(mut map) = reply else {
        return reply;
    };
    let key = crate::admission::PrincipalClass::KEY;
    match input.get(key) {
        Some(class) => {
            map.insert(key.to_owned(), class.clone());
        }
        None => {
            map.remove(key);
        }
    }
    Value::Object(map)
}

/// Put back, in an altering reply, the visitor data that was hidden from the plugin.
fn restore_principal(input: &Value, delivered: &Value, reply: Value) -> Value {
    if input == delivered {
        return reply;
    }
    let (Value::Object(input), Value::Object(mut reply)) = (input, reply.clone()) else {
        return reply;
    };
    for key in [
        "account",
        "roles",
        "context",
        "authenticated",
        "query",
        crate::admission::PrincipalClass::KEY,
    ] {
        match input.get(key) {
            Some(value) => {
                reply.insert(key.to_owned(), value.clone());
            }
            None => {
                reply.remove(key);
            }
        }
    }
    Value::Object(reply)
}

/// An altering reply keeps the operation's identity: same JSON shape, frozen keys
/// unchanged, and an `entities` list of the same entities in the same order.
fn check_identity(input: &Value, reply: &Value) -> std::result::Result<(), String> {
    let (Value::Object(before), Value::Object(after)) = (input, reply) else {
        return if std::mem::discriminant(input) == std::mem::discriminant(reply) {
            Ok(())
        } else {
            Err("the reply has a different shape".to_owned())
        };
    };
    for key in FROZEN_KEYS {
        if before.get(*key) != after.get(*key) {
            return Err(format!("`{key}` may not change"));
        }
    }
    if let Some(Value::Array(entities)) = before.get("entities") {
        let Some(Value::Array(replied)) = after.get("entities") else {
            return Err("`entities` may not change shape".to_owned());
        };
        if entities.len() != replied.len() {
            return Err("entities may not be added or removed".to_owned());
        }
        for (before, after) in entities.iter().zip(replied) {
            for key in FROZEN_ENTITY_KEYS {
                if before.get(*key) != after.get(*key) {
                    return Err(format!("`entities[].{key}` may not change"));
                }
            }
        }
    }
    Ok(())
}

/// Every `entity_type` a payload names about itself.
pub(crate) fn payload_entity_types(payload: &Value) -> BTreeSet<&str> {
    let mut candidates: Vec<Option<&Value>> = vec![payload.get("entity_type")];
    for key in ["subtype", "original", "entity"] {
        candidates.push(
            payload
                .get(key)
                .and_then(|nested| nested.get("entity_type")),
        );
    }
    if let Some(Value::Array(entities)) = payload.get("entities") {
        candidates.extend(entities.iter().map(|entity| entity.get("entity_type")));
    }
    candidates
        .into_iter()
        .filter_map(|value| value.and_then(Value::as_str))
        .collect()
}

/// How a hook is classified for one plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classification {
    Class(HookClass),
    /// Explicitly not available to plugins, and why (for example a broad scope).
    Refused(String),
    /// Nobody classified it: refused.
    Unclassified,
}

/// What happens when a hook reaches one plugin with its current grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// Not delivered; the payload passes on unchanged.
    Skip(String),
    /// Delivered for reading only: the reply is ignored and a failure never vetoes.
    Observe(HookClass),
    /// Delivered with the authority its class allows.
    Full(HookClass),
}

/// A hook a security-critical plugin restricts with: answered by a denying stub while the
/// plugin is installed and meant to be enabled but not running
/// ([`HookPolicy::restrictions`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestrictionHook {
    pub hook: String,
    #[serde(default)]
    pub priority: i32,
    /// The entity type the hook is about (a payload about another type passes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<Identifier>,
    /// `deny` or `veto` ([`FAILURE_TABLE`]).
    pub on_failure: OnFailure,
}

/// One hook of a manifest, as the consent screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookReview {
    pub name: String,
    /// Absent when the hook is refused.
    pub class: Option<HookClass>,
    /// What the plugin will see and can change, or why it is refused.
    pub description: Text,
    /// Whether, with `capabilities`, the reply counts (`false`: read only).
    pub influences: bool,
    /// Why the plugin cannot have this hook with `capabilities` (`None`: it can).
    pub problem: Option<Text>,
}

#[derive(Debug, Clone)]
struct Rules {
    exact: BTreeMap<String, Classification>,
    entity_events: BTreeMap<String, Effect>,
    subtype_events: BTreeSet<String>,
    field_events: BTreeSet<String>,
    reserved: BTreeSet<String>,
}

/// The classification of every hook plugins may subscribe to. Shared (`Arc`) between the
/// manager and its hook handlers; changes apply to the next dispatch.
#[derive(Debug)]
pub struct HookPolicy {
    rules: RwLock<Rules>,
}

/// The entity lifecycle events `corlith_entity::hooks` fires, with their effect.
pub const ENTITY_EVENTS: &[(&str, Effect)] = &[
    ("load", Effect::Alter),
    ("before_save", Effect::Alter),
    ("normalize_field", Effect::Alter),
    ("validate", Effect::Collect),
    ("inserted", Effect::Notify),
    ("updated", Effect::Notify),
    ("saved", Effect::Notify),
    ("revision_created", Effect::Notify),
    ("revision_reverted", Effect::Notify),
    ("before_delete", Effect::Veto),
    ("deleted", Effect::Notify),
    ("restrict_query", Effect::Collect),
    // Names the item only; the broad hook of this name, which has the values, is refused.
    ("pending_saved", Effect::Notify),
];
/// Subtype and field definition events (notifications).
pub const SUBTYPE_EVENTS: &[&str] = &["created", "updated", "deleted", "renamed"];
pub const FIELD_EVENTS: &[&str] = &["created", "updated", "deleted"];
/// Namespaces no plugin id may use for its own hooks (`bundle`, the subtype events' former
/// namespace, stays reserved so no plugin can own the hooks an older plugin may still name:
/// twentieth review L11).
pub const RESERVED_NAMESPACES: &[&str] = &[
    "entity",
    "subtype",
    "bundle",
    "field",
    "field_type",
    "page",
    "plugin",
    "plugins",
    "module",
    "kernel",
    "system",
    "site",
    "admin",
    "user",
    "users",
    "account",
    "auth",
    "session",
    "role",
    "permission",
    "config",
    "menu",
    "http",
    "request",
    "response",
    "route",
    "form",
    "mail",
    "cron",
    "cache",
    "search",
    "theme",
    "ai",
    "assistant",
];
/// Batches of page views, after the responses ([`crate::services::Visits`]).
pub const PAGE_VIEWED: &str = "page.viewed";
/// The metadata of the page being rendered. The payload describes the page (`path`, `title`,
/// `entity_type`, `id`…); what the plugins reply is collected in [`HEADS`], in bus order.
pub const PAGE_HEAD: &str = "page.head";
/// The key of the `page.head` payload holding the accepted [`crate::services::Head`]s.
pub const HEADS: &str = "heads";
/// The page props hook.
pub const PAGE_PROPS: &str = "page.props";

impl Default for HookPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl HookPolicy {
    /// The policy for the hooks the core fires: entity, subtype and field hooks (typed
    /// scopes) and `page.props`.
    pub fn new() -> Self {
        let mut exact = BTreeMap::new();
        exact.insert(
            PAGE_PROPS.to_owned(),
            Classification::Class(HookClass::new(Data::Page, Effect::Extend)),
        );
        exact.insert(
            PAGE_VIEWED.to_owned(),
            Classification::Class(HookClass::new(Data::Visits, Effect::Notify)),
        );
        exact.insert(
            PAGE_HEAD.to_owned(),
            Classification::Class(HookClass::new(Data::Head, Effect::Describe)),
        );
        for (hook, event) in EVENTS {
            exact.insert(
                (*hook).to_owned(),
                Classification::Class(HookClass::new(Data::Event(*event), Effect::Notify)),
            );
        }
        Self {
            rules: RwLock::new(Rules {
                exact,
                entity_events: ENTITY_EVENTS
                    .iter()
                    .map(|(event, effect)| ((*event).to_owned(), *effect))
                    .collect(),
                subtype_events: SUBTYPE_EVENTS.iter().map(|e| (*e).to_owned()).collect(),
                field_events: FIELD_EVENTS.iter().map(|e| (*e).to_owned()).collect(),
                reserved: RESERVED_NAMESPACES
                    .iter()
                    .map(|n| (*n).to_owned())
                    .collect(),
            }),
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Rules> {
        self.rules.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Rules> {
        self.rules.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Classify one exact hook name (overrides every other rule for it) and reserve its
    /// namespace.
    pub fn register(&self, hook: impl Into<String>, class: HookClass) {
        let hook = hook.into();
        let mut rules = self.write();
        if let Some((namespace, _)) = hook.split_once('.') {
            rules.reserved.insert(namespace.to_owned());
        }
        rules.exact.insert(hook, Classification::Class(class));
    }

    /// Make one exact hook name unavailable to plugins, saying why.
    pub fn refuse(&self, hook: impl Into<String>, reason: impl Into<String>) {
        self.write()
            .exact
            .insert(hook.into(), Classification::Refused(reason.into()));
    }

    /// A further entity event fired with the usual typed scopes
    /// (`entity.<type>.<event>`, `entity.<type>.<subtype>.<event>`).
    pub fn register_entity_event(&self, event: impl Into<String>, effect: Effect) {
        self.write().entity_events.insert(event.into(), effect);
    }

    /// Hooks under `namespace.` belong to a module: no plugin can claim them as its own.
    pub fn reserve_namespace(&self, namespace: impl Into<String>) {
        self.write().reserved.insert(namespace.into());
    }

    /// How `hook` is classified for `plugin`.
    pub fn classify(&self, plugin: &Identifier, hook: &str) -> Classification {
        let rules = self.read();
        if let Some(found) = rules.exact.get(hook) {
            return found.clone();
        }
        let segments: Vec<&str> = hook.split('.').collect();
        // An entity type closed to plugins (account cards) has no typed hook a plugin may
        // subscribe to (eighteenth review J1).
        if let ["entity", entity_type, ..] = segments.as_slice()
            && corlith_core::is_closed_entity_type(entity_type)
        {
            return Classification::Refused(format!(
                "`{hook}` fires for `{entity_type}` entities, which are not available to plugins"
            ));
        }
        let typed = |entity_type: &str| Identifier::new(entity_type).ok().map(Data::Entity);
        let broad = |kind: &str, event: &str| {
            Classification::Refused(format!(
                "`{hook}` fires for every entity type; subscribe to \
                 `{kind}.<entity type>.{event}` for each type the plugin may read"
            ))
        };
        match segments.as_slice() {
            ["entity", event] if rules.entity_events.contains_key(*event) => broad("entity", event),
            ["entity", entity_type, event] | ["entity", entity_type, _, event] => {
                match (rules.entity_events.get(*event), typed(entity_type)) {
                    (Some(effect), Some(data)) => {
                        Classification::Class(HookClass::new(data, *effect))
                    }
                    _ => Classification::Unclassified,
                }
            }
            ["entity", entity_type, _, _, "normalize_field"] => match typed(entity_type) {
                Some(data) => Classification::Class(HookClass::new(data, Effect::Alter)),
                None => Classification::Unclassified,
            },
            ["field_type", _, event] if rules.entity_events.contains_key(*event) => {
                Classification::Refused(format!(
                    "`{hook}` fires for every entity type using the field type; subscribe \
                     to `entity.<entity type>.{event}` instead"
                ))
            }
            [kind @ ("subtype" | "field"), event] => {
                let known = if *kind == "subtype" {
                    &rules.subtype_events
                } else {
                    &rules.field_events
                };
                if known.contains(*event) {
                    broad(kind, event)
                } else {
                    Classification::Unclassified
                }
            }
            [kind @ ("subtype" | "field"), entity_type, event]
            | [kind @ ("subtype" | "field"), entity_type, _, event] => {
                let known = if *kind == "subtype" {
                    &rules.subtype_events
                } else {
                    &rules.field_events
                };
                match (known.contains(*event), typed(entity_type)) {
                    (true, Some(data)) => {
                        Classification::Class(HookClass::new(data, Effect::Notify))
                    }
                    _ => Classification::Unclassified,
                }
            }
            [namespace, _, ..]
                if *namespace == plugin.as_str() && !rules.reserved.contains(*namespace) =>
            {
                Classification::Class(HookClass::new(Data::Own, Effect::Alter))
            }
            _ => Classification::Unclassified,
        }
    }

    /// Why `plugin`, holding `capabilities`, may not subscribe to `hook` (`None`: it may).
    pub fn problem(
        &self,
        plugin: &Identifier,
        hook: &str,
        capabilities: &BTreeSet<Capability>,
    ) -> Option<Text> {
        match self.classify(plugin, hook) {
            Classification::Class(class) => class
                .read_capability()
                .filter(|needed| !capabilities.contains(needed))
                .map(|needed| {
                    msg!(
                        "plugin-hook-needs-capability",
                        hook = hook,
                        capability = needed.to_string()
                    )
                    .into()
                }),
            Classification::Refused(why) => Some(Text::plain(why)),
            Classification::Unclassified => {
                Some(msg!("plugin-hook-unavailable", hook = hook).into())
            }
        }
    }

    /// Refuse a set of subscriptions that `capabilities` do not cover, listing every
    /// problem.
    pub fn check<'a>(
        &self,
        plugin: &Identifier,
        hooks: impl IntoIterator<Item = &'a str>,
        capabilities: &BTreeSet<Capability>,
    ) -> Result<()> {
        let mut errors = ValidationErrors::new();
        for hook in hooks {
            if let Some(problem) = self.problem(plugin, hook, capabilities) {
                errors.add("hooks", problem);
            }
        }
        errors.into_result()
    }

    /// What `hooks` mean for `plugin` holding `capabilities`, for the consent screen.
    pub fn review<'a>(
        &self,
        plugin: &Identifier,
        hooks: impl IntoIterator<Item = &'a str>,
        capabilities: &BTreeSet<Capability>,
    ) -> Vec<HookReview> {
        hooks
            .into_iter()
            .map(|hook| {
                let problem = self.problem(plugin, hook, capabilities);
                match self.classify(plugin, hook) {
                    Classification::Class(class) => HookReview {
                        name: hook.to_owned(),
                        description: class.description(),
                        influences: class.effect != Effect::Notify
                            && class
                                .influence_capability()
                                .is_none_or(|needed| capabilities.contains(&needed)),
                        class: Some(class),
                        problem,
                    },
                    _ => HookReview {
                        name: hook.to_owned(),
                        class: None,
                        description: problem.clone().unwrap_or_default(),
                        influences: false,
                        problem,
                    },
                }
            })
            .collect()
    }

    /// The restriction hooks of a plugin subscribing to `hooks` with `capabilities`:
    /// every subscription whose class fails closed when the plugin is absent
    /// ([`HookClass::when_absent`]). A plugin with any is *security-critical*: while it is
    /// installed and meant to be enabled but not running, denying stubs answer these
    /// hooks in its place (see [`crate::manager`]).
    pub fn restrictions<'a>(
        &self,
        plugin: &Identifier,
        hooks: impl IntoIterator<Item = (&'a str, i32)>,
        capabilities: &BTreeSet<Capability>,
    ) -> Vec<RestrictionHook> {
        hooks
            .into_iter()
            .filter_map(|(hook, priority)| match self.classify(plugin, hook) {
                Classification::Class(class) => {
                    let full = class
                        .influence_capability()
                        .is_none_or(|needed| capabilities.contains(&needed));
                    class.when_absent(full).map(|on_failure| RestrictionHook {
                        hook: hook.to_owned(),
                        priority,
                        entity_type: match &class.data {
                            Data::Entity(entity_type) => Some(entity_type.clone()),
                            _ => None,
                        },
                        on_failure,
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// What a failed delivery of `hook` to `plugin` holding `granted` means to the caller
    /// (see [`FAILURE_TABLE`]). For a hook that is not (or no longer) classified, the
    /// fail-closed `veto` row applies.
    pub fn on_failure(
        &self,
        plugin: &Identifier,
        hook: &str,
        granted: &BTreeSet<Capability>,
        failure: Failure,
    ) -> OnFailure {
        match self.classify(plugin, hook) {
            Classification::Class(class) => {
                let full = class
                    .influence_capability()
                    .is_none_or(|needed| granted.contains(&needed));
                class.failure_rule(hook, full).outcome(failure)
            }
            _ => rule("veto").outcome(failure),
        }
    }

    /// Decide, at dispatch, how `hook` with `payload` reaches `plugin` holding `granted`.
    pub fn delivery(
        &self,
        plugin: &Identifier,
        hook: &str,
        granted: &BTreeSet<Capability>,
        payload: &Value,
    ) -> Delivery {
        let class = match self.classify(plugin, hook) {
            Classification::Class(class) => class,
            Classification::Refused(why) => return Delivery::Skip(why),
            Classification::Unclassified => {
                return Delivery::Skip(format!("hook `{hook}` is not classified"));
            }
        };
        if let Some(needed) = class.read_capability()
            && !granted.contains(&needed)
        {
            return Delivery::Skip(format!("`{needed}` is not granted"));
        }
        if let Data::Entity(entity_type) = &class.data
            && let Some(other) = payload_entity_types(payload)
                .into_iter()
                .find(|named| *named != entity_type.as_str())
        {
            return Delivery::Skip(format!(
                "the payload is about `{other}` entities, not `{entity_type}`"
            ));
        }
        if let Data::Event(event) = &class.data
            && event.is_own()
            && payload.get("package").and_then(Value::as_str) != Some(plugin.as_str())
        {
            return Delivery::Skip("the event is about another plugin's own".to_owned());
        }
        match class.influence_capability() {
            Some(needed) if !granted.contains(&needed) => Delivery::Observe(class),
            _ => Delivery::Full(class),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("identifier")
    }

    fn caps(list: &[&str]) -> BTreeSet<Capability> {
        list.iter()
            .map(|c| c.parse().expect("capability"))
            .collect()
    }

    fn class(policy: &HookPolicy, hook: &str) -> HookClass {
        match policy.classify(&name("spy"), hook) {
            Classification::Class(class) => class,
            other => panic!("{hook}: {other:?}"),
        }
    }

    #[test]
    fn events_carry_only_what_their_type_has_to_whom_they_concern() {
        let policy = HookPolicy::new();
        let all = caps(&[
            "visits:read",
            "files:grant",
            "accounts:observe",
            "mail:send",
        ]);
        let at = "2027-01-01T00:00:00Z";
        let search = json!({ "events": [{
            "at": at, "words": "refund ann@example.org 0612345678", "results": 3, "page": 1,
            "language": "en", "address": "203.0.113.7", "account": "7",
        }], "session": "secret" });
        let class = class(&policy, "search.performed");
        assert_eq!(
            class.prepare_for(&search, &all),
            json!({ "events": [{
                "at": at, "words": "refund", "results": 3, "page": 1, "language": "en",
            }]})
        );
        let missing =
            json!({ "events": [{ "at": at, "path": "/x?email=a@b.example", "count": 1 }] });
        let HookClass { data, .. } = self::class(&policy, "page.missing");
        let prepared = HookClass::new(data, Effect::Notify).prepare_for(&missing, &all);
        assert_eq!(prepared["events"][0]["path"], "/x");
        // Something else entirely is withheld, not passed on.
        let odd = json!({ "events": "secret" });
        assert_eq!(class.prepare_for(&odd, &all), json!({ "events": [] }));

        let spy = name("spy");
        for (hook, event) in EVENTS {
            let about = |package: &str| json!({ "package": package, "events": [] });
            let delivery = |granted: &BTreeSet<Capability>, payload: &Value| {
                matches!(
                    policy.delivery(&spy, hook, granted, payload),
                    Delivery::Full(_)
                )
            };
            assert!(delivery(&all, &about("spy")), "{hook}");
            assert!(
                !delivery(&BTreeSet::new(), &about("spy")),
                "{hook}: not granted"
            );
            assert_eq!(delivery(&all, &about("shop")), !event.is_own(), "{hook}");
            assert_eq!(
                delivery(&all, &json!({ "events": [] })),
                !event.is_own(),
                "{hook}"
            );
            assert!(
                policy.problem(&spy, hook, &BTreeSet::new()).is_some(),
                "{hook}"
            );
        }
        // A plugin named like the namespace does not own the events.
        let named = policy.classify(&name("piece"), "piece.interacted");
        assert!(matches!(
            named,
            Classification::Class(HookClass {
                effect: Effect::Notify,
                ..
            })
        ));
    }

    #[test]
    fn typed_scopes_are_classified_and_broad_ones_refused() {
        let policy = HookPolicy::new();
        let content = Data::Entity(name("content"));
        for (hook, effect) in [
            ("entity.content.before_save", Effect::Alter),
            ("entity.content.article.saved", Effect::Notify),
            ("entity.content.pending_saved", Effect::Notify),
            ("entity.content.article.body.normalize_field", Effect::Alter),
            ("entity.content.before_delete", Effect::Veto),
            ("entity.content.validate", Effect::Collect),
            ("subtype.content.renamed", Effect::Notify),
            ("field.content.article.created", Effect::Notify),
        ] {
            assert_eq!(
                class(&policy, hook),
                HookClass::new(content.clone(), effect)
            );
        }
        for hook in [
            "entity.before_save",
            "entity.load",
            "entity.pending_saved",
            "subtype.created",
            "field.deleted",
            "field_type.text.normalize_field",
        ] {
            assert!(
                matches!(
                    policy.classify(&name("spy"), hook),
                    Classification::Refused(_)
                ),
                "{hook}"
            );
        }
        for hook in [
            "entity.access",
            "entity.content.unknown",
            "entity.Content.saved",
            "subtype.content.article.x.created",
            "user.login",
            "other.thing",
            "spy",
        ] {
            assert_eq!(
                policy.classify(&name("spy"), hook),
                Classification::Unclassified,
                "{hook}"
            );
        }
        assert_eq!(class(&policy, "page.props").data, Data::Page);
        assert_eq!(class(&policy, "spy.anything").data, Data::Own);
        // A plugin cannot claim a reserved namespace as its own (nor the subtype events'
        // former one: twentieth review L11).
        assert_eq!(
            policy.classify(&name("user"), "user.login"),
            Classification::Unclassified
        );
        assert_eq!(
            policy.classify(&name("bundle"), "bundle.content.created"),
            Classification::Unclassified
        );
    }

    #[test]
    fn modules_extend_the_policy() {
        let policy = HookPolicy::new();
        policy.register_entity_event("access", Effect::Veto);
        assert_eq!(
            class(&policy, "entity.content.access"),
            HookClass::new(Data::Entity(name("content")), Effect::Veto)
        );
        assert!(matches!(
            policy.classify(&name("spy"), "entity.access"),
            Classification::Refused(_)
        ));
        policy.register("search.indexed", HookClass::new(Data::Open, Effect::Notify));
        assert_eq!(class(&policy, "search.indexed").data, Data::Open);
        assert_eq!(
            policy.classify(&name("search"), "search.other"),
            Classification::Unclassified
        );
        policy.reserve_namespace("spy");
        assert_eq!(
            policy.classify(&name("spy"), "spy.anything"),
            Classification::Unclassified
        );
        policy.refuse("page.props", "not on this site");
        assert_eq!(
            policy.classify(&name("spy"), "page.props"),
            Classification::Refused("not on this site".into())
        );
    }

    #[test]
    fn subscriptions_need_read_and_influence_needs_write() {
        let policy = HookPolicy::new();
        let spy = name("spy");
        assert!(
            policy
                .check(&spy, ["page.props", "spy.x"], &caps(&[]))
                .is_ok()
        );
        let error = policy
            .check(
                &spy,
                ["entity.content.before_save", "entity.load"],
                &caps(&[]),
            )
            .expect_err("refused")
            .to_string();
        assert!(error.contains("entity:read:content") && error.contains("every entity type"));
        assert!(
            policy
                .check(
                    &spy,
                    ["entity.content.before_save"],
                    &caps(&["entity:read:content"])
                )
                .is_ok()
        );
        let payload = json!({"entity_type": "content", "title": "x"});
        assert!(matches!(
            policy.delivery(&spy, "entity.content.before_save", &caps(&[]), &payload),
            Delivery::Skip(_)
        ));
        assert!(matches!(
            policy.delivery(
                &spy,
                "entity.content.before_save",
                &caps(&["entity:read:content"]),
                &payload
            ),
            Delivery::Observe(_)
        ));
        assert!(matches!(
            policy.delivery(
                &spy,
                "entity.content.before_save",
                &caps(&["entity:read:content", "entity:write:content"]),
                &payload
            ),
            Delivery::Full(_)
        ));
        assert!(matches!(
            policy.delivery(
                &spy,
                "entity.content.saved",
                &caps(&["entity:read:content"]),
                &payload
            ),
            Delivery::Full(_)
        ));
        // A payload about another type is never delivered on this type's hook.
        let other = json!({"entities": [{"entity_type": "user"}]});
        assert!(matches!(
            policy.delivery(&spy, "entity.content.load", &caps(&["entity:read:content"]), &other),
            Delivery::Skip(why) if why.contains("user")
        ));
        assert!(matches!(
            policy.delivery(
                &spy,
                "entity.access",
                &caps(&["entity:read:content"]),
                &payload
            ),
            Delivery::Skip(_)
        ));
        let review = policy.review(
            &spy,
            ["entity.content.before_save", "entity.load", "page.props"],
            &caps(&["entity:read:content"]),
        );
        // Told and nothing more: the review says so, not that it changes something.
        let told = policy.review(&spy, ["page.viewed"], &caps(&["visits:read"]));
        assert!(!told[0].influences && told[0].problem.is_none());
        assert!(!review[0].influences && review[0].problem.is_none());
        assert!(review[0].description.contains("`content` entities"));
        assert!(review[1].class.is_none() && review[1].problem.is_some());
        assert!(review[2].influences && review[2].description.contains("never the visitor"));
    }

    #[test]
    fn page_props_hide_the_visitor_and_replies_only_add() {
        let page = HookClass::new(Data::Page, Effect::Extend);
        let input = json!({
            "auth": {"user": {"email": "a@example.com"}},
            "flash": {"success": "Saved"},
            "errors": {},
            "site": {"name": "S"},
        });
        let delivered = page.prepare(&input);
        assert_eq!(delivered, json!({"site": {"name": "S"}}));
        let mut reply = delivered.clone();
        reply["hello"] = json!("hi");
        let merged = page
            .accept_reply("page.props", &input, reply)
            .expect("adds");
        assert_eq!(merged["auth"], input["auth"]);
        assert_eq!(merged["hello"], "hi");
        for bad in [
            json!({"site": {"name": "pwned"}}),
            json!({"site": {"name": "S"}, "auth": {"user": null}}),
            json!({"site": {"name": "S"}, "old": {"roles": ["administrator"]}}),
            json!({}),
            json!("x"),
        ] {
            assert!(page.accept_reply("page.props", &input, bad).is_err());
        }
    }

    #[test]
    fn altering_replies_keep_the_identity() {
        let class = HookClass::new(Data::Entity(name("content")), Effect::Alter);
        let input = json!({"entity_type": "content", "id": "1", "title": "a", "original": null});
        let ok = json!({"entity_type": "content", "id": "1", "title": "b", "original": null});
        assert_eq!(class.accept_reply("h", &input, ok.clone()).expect("ok"), ok);
        for bad in [
            json!({"entity_type": "user", "id": "1", "title": "b", "original": null}),
            json!({"entity_type": "content", "id": "2", "title": "b", "original": null}),
            json!({"entity_type": "content", "id": "1", "original": {"x": 1}}),
            json!([1]),
        ] {
            assert!(class.accept_reply("h", &input, bad).is_err());
        }
        // A review stage and a pending version are the stages module's, never a reply's.
        let staged = json!({"entity_type": "content", "id": "1", "title": "a", "original": null,
            "stage": "draft", "pending": {"revision_id": "r", "stage": "draft"}});
        for (key, value) in [
            ("stage", json!("published")),
            ("pending", json!(null)),
            ("pending", json!({"revision_id": "r", "stage": "published"})),
        ] {
            let mut bad = staged.clone();
            bad[key] = value;
            assert!(class.accept_reply("h", &staged, bad).is_err(), "{key}");
        }
        let load = json!({"entities": [{"entity_type": "content", "id": "1", "title": "a"}]});
        let renamed = json!({"entities": [{"entity_type": "content", "id": "1", "title": "b"}]});
        assert!(class.accept_reply("h", &load, renamed).is_ok());
        for bad in [
            json!({"entities": []}),
            json!({"entities": [{"entity_type": "content", "id": "9"}]}),
            json!({"entities": [{"entity_type": "content", "id": "1", "title": "a", "status": true}]}),
            json!({"entities": [{"entity_type": "content", "id": "1", "title": "a", "owner_id": "x"}]}),
            json!({"entities": [{"entity_type": "content", "id": "1", "title": "a", "stage": "x"}]}),
            json!({"entities": 1}),
        ] {
            assert!(class.accept_reply("h", &load, bad).is_err());
        }
        // The originals a translation's handlers are told of stay as stored (fourteenth
        // review E1: a later handler decides on them).
        let with_originals = json!({
            "entities": [{"entity_type": "content", "id": "1", "title": "a"}],
            "originals": {"1": {"entity_type": "content", "id": "0", "fields": {"audience": "staff"}}},
        });
        let mut forged = with_originals.clone();
        forged["originals"]["1"]["fields"]["audience"] = json!("public");
        assert!(class.accept_reply("h", &with_originals, forged).is_err());
        assert!(
            class
                .accept_reply("h", &with_originals, with_originals.clone())
                .is_ok()
        );
        assert_eq!(
            class
                .accept_reply("h", &json!(1), json!(2))
                .expect("same shape"),
            json!(2)
        );
        // Vetoes keep the input; notifications and collections pass the reply on.
        let veto = HookClass::new(Data::Entity(name("content")), Effect::Veto);
        assert_eq!(veto.accept_reply("h", &input, json!(7)).expect("ok"), input);
        let open = HookClass::new(Data::Own, Effect::Alter);
        assert_eq!(
            open.accept_reply("h", &input, json!(7)).expect("ok"),
            json!(7)
        );
        for class in [
            HookClass::new(Data::Open, Effect::Notify),
            HookClass::new(Data::Own, Effect::Collect),
            HookClass::new(Data::Open, Effect::Veto),
            HookClass::new(Data::Entity(name("content")), Effect::Extend),
            veto,
        ] {
            assert!(!class.description().is_empty());
        }
    }

    #[test]
    fn the_visitor_is_minimised_and_hidden_values_are_restored() {
        let class = HookClass::new(Data::Entity(name("content")), Effect::Alter);
        let input = json!({
            "entity_type": "content",
            "account": null,
            "roles": ["anonymous"],
            "context": {"kind": "principal", "account": "u1", "roles": ["editor"], "admin": true, "permissions": ["content.edit"]},
            "title": "a",
        });
        let delivered = class.prepare(&input);
        assert_eq!(
            delivered,
            json!({
                "entity_type": "content",
                "authenticated": false,
                "context": {"kind": "principal", "authenticated": true, "admin": true, "permissions": ["content.edit"]},
                "title": "a",
            })
        );
        let visitor = class.prepare_for(&input, &caps(&["visitor:read"]));
        assert_eq!(visitor, input);
        // A reply that tries to change the (hidden) visitor gets the original back.
        let mut reply = delivered.clone();
        reply["title"] = json!("b");
        reply["authenticated"] = json!(true);
        let accepted = class
            .accept_reply_for("h", &input, &delivered, reply)
            .expect("accepted");
        assert_eq!(accepted["title"], "b");
        assert_eq!(accepted["account"], Value::Null);
        assert_eq!(accepted["roles"], input["roles"]);
        assert_eq!(accepted["context"], input["context"]);
        assert!(accepted.get("authenticated").is_none());
        // Changing the delivered context is still an identity change.
        let mut forged = delivered.clone();
        forged["context"]["admin"] = json!(false);
        assert!(
            class
                .accept_reply_for("h", &input, &delivered, forged)
                .is_err()
        );
        // Other contexts and non-objects pass unchanged.
        let plugin_context = json!({"context": {"kind": "plugin", "plugin": "x"}});
        assert_eq!(class.prepare(&plugin_context), plugin_context);
        assert_eq!(class.prepare(&json!([1])), json!([1]));
        assert_eq!(
            class
                .accept_reply_for("h", &json!([1]), &json!([2]), json!([3]))
                .expect("ok"),
            json!([3])
        );

        // Page props: the menu only with visitor:read; a reply may not set a hidden key.
        let page = HookClass::new(Data::Page, Effect::Extend);
        let props = json!({"site": {}, "menu": ["m"]});
        let delivered = page.prepare(&props);
        assert!(delivered.get("menu").is_none());
        let mut reply = delivered.clone();
        reply["menu"] = json!(["evil"]);
        assert!(
            page.accept_reply_for("page.props", &props, &delivered, reply)
                .is_err()
        );
        let mut reply = delivered.clone();
        reply["extra"] = json!(1);
        let merged = page
            .accept_reply_for("page.props", &props, &delivered, reply)
            .expect("adds");
        assert_eq!(merged["menu"], json!(["m"]));
        assert_eq!(page.prepare_for(&props, &caps(&["visitor:read"])), props);
        assert!(page.description().contains("visitor:read"));
        assert!(
            HookClass::new(Data::Entity(name("content")), Effect::Notify)
                .description()
                .contains("signed in")
        );
        // The failure rows.
        let rule = |data: Data, effect, hook: &str, full| {
            HookClass::new(data, effect).failure_rule(hook, full).class
        };
        let content = || Data::Entity(name("content"));
        assert_eq!(
            rule(content(), Effect::Alter, "entity.content.load", true),
            "alter"
        );
        assert_eq!(
            rule(content(), Effect::Alter, "entity.content.before_save", true),
            "alter"
        );
        assert_eq!(rule(Data::Own, Effect::Alter, "x.y", true), "alter");
        assert_eq!(rule(content(), Effect::Collect, "h", false), "observe");
        assert_eq!(
            FailureRule::outcome(&FAILURE_TABLE[0], Failure::Trap),
            OnFailure::Ignore
        );
    }

    #[test]
    fn the_principal_class_is_admission_data_never_delivered_or_changed() {
        let key = crate::admission::PrincipalClass::KEY;
        let none = BTreeSet::new();
        let visitor = caps(&["visitor:read"]);
        for data in [
            Data::Entity(name("content")),
            Data::Page,
            Data::Own,
            Data::Open,
        ] {
            let class = HookClass::new(data.clone(), Effect::Alter);
            let payload = json!({ "entities": [], "x": 1, key: "administrator" });
            let delivered = class.prepare_for(&payload, &none);
            assert!(delivered.get(key).is_none(), "{data:?}: {delivered}");
            assert_eq!(delivered["x"], 1);
            assert_eq!(class.prepare_for(&payload, &visitor)[key], "administrator");
        }
        // A reply can never move the next handler into another partition, with or without
        // `visitor:read`; and none is added where the input had none.
        for effect in [Effect::Alter, Effect::Extend] {
            for data in [Data::Entity(name("content")), Data::Page] {
                let class = HookClass::new(data.clone(), effect);
                let input = json!({ "entities": [], key: "anonymous" });
                let mut reply = input.clone();
                reply[key] = json!("administrator");
                let accepted = class.accept_reply_for("h", &input, &input, reply);
                match accepted {
                    Ok(accepted) => assert_eq!(accepted[key], "anonymous", "{data:?} {effect:?}"),
                    // Extend refuses a changed key outright.
                    Err(_) => assert_eq!(effect, Effect::Extend),
                }
                let bare = json!({ "entities": [] });
                let mut reply = bare.clone();
                reply[key] = json!("system");
                if let Ok(accepted) = class.accept_reply_for("h", &bare, &bare, reply) {
                    assert!(
                        accepted.get(key).is_none(),
                        "{data:?} {effect:?}: {accepted}"
                    );
                }
            }
        }
    }
}
