//! **The site's tools** (ARCHITECTURE "Tools"): the operations declared once with
//! [`corlith_tools`] and the one executor every front calls — the `corlith` command, the web
//! API (`/api/v1/tools/<name>`) and the agent interface (`/api/v1/agent`, [`crate::api`]).
//!
//! A front establishes who calls ([`Invoker`]) and nothing else. The checks are the
//! executor's ([`corlith_tools::Registry::run`]): the invoker's permissions (a web caller's
//! narrowed to its token's scope), that a person is present for what destroys something or
//! changes authority (never an API token), confirmation of a destructive tool, the step-up of
//! a tool that changes authority — for a dry run as for the real call —, the input's type.
//!
//! The tool's body is never handed the site's context ([`AppContext`]). Its plan gets a view
//! that reads only ([`Reads`]), as the invoker bound to reading; its commit gets a handle
//! whose every write goes through the authority gate as the invoker's [`Actor`] ([`Writes`]):
//! narrowed to the request's permissions (a token's scope) for every authority the gate reads,
//! and bound to the tool's definition (no change of authority unless it declares one, no write
//! for a read). So the gate's own checks, its audit record and its attribution (who, through
//! which front, with which token: [`Source`], [`crate::governance::Origin`]) are the same
//! whichever front called, and a body neither writes around the gate nor acts as anyone else
//! (thirty-eighth review AE3, AE4; a syntax-tree scan holds `defs.rs` to it). The tools are
//! private to this module: [`run`] is the only way to run one.

mod accounts;
mod agents;
mod approvals;
mod content;
mod defs;
mod describe;
mod files;
mod imports;
mod library;
mod menus;
mod operate;
mod operations;
mod preview;
mod renditions;
#[cfg(test)]
mod scan;
mod share;
mod site;
mod structure;
mod translations;
mod undo;

pub(crate) use crate::governance::accounts::Change;
/// What a tool asks the audit log and is answered: data, nothing that acts.
pub(crate) use crate::governance::{AuditEntry, AuditQuery, Source};
use crate::principal::BegunOn;
pub use site::{AccountFacts, ItemChangeRequest, NewItemRequest, Reads, Writes};

pub use defs::{PASSWORD_ENV, SITE_STATUS};
pub use operations::{DEPLOY_RUN, DOCTOR, doctor_stopped};

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use corlith_auth::Principal;
use corlith_core::{Error, Result};
use corlith_db::schema::Migration;
pub use corlith_tools::{
    CliShape, Definition, Described, Effect, Files, Flags, Front, Ran, Stability,
};

use crate::context::AppContext;
use crate::governance::Actor;
use crate::module::Module;

/// The command-line operator's capability (thirty-seventh review AD9, thirty-eighth review
/// AE9): what [`Invoker::operator`] and [`Actor::operator`] take. The `corlith` binary claims it
/// once, first thing; no other code in the process can claim it after that, and nothing else
/// makes one (but the `testing` feature's [`testing`](Self::testing), which only tests enable,
/// and which a release build cannot contain: `cargo xtask release-features`). A host that
/// embeds the kernel without the binary's entry must claim it itself before running any other
/// code: whoever claims first holds it.
#[derive(Debug)]
pub struct OperatorKey(());

/// Whether the [`OperatorKey`] of this process has been claimed.
static OPERATOR_CLAIMED: AtomicBool = AtomicBool::new(false);

impl OperatorKey {
    /// The key, the first time this process asks; `None` ever after.
    pub fn claim() -> Option<Self> {
        (!OPERATOR_CLAIMED.swap(true, Ordering::SeqCst)).then_some(Self(()))
    }

    /// A key for tests (`testing` feature only).
    #[cfg(feature = "testing")]
    pub fn testing() -> Self {
        Self(())
    }
}

/// Who calls a tool, as its front established it.
#[derive(Debug, Clone)]
pub struct Invoker {
    principal: Principal,
    actor: Actor,
    front: Front,
    /// The session whose request began this work, when it goes on after the request
    /// ([`roll_back_import`], a plan of the site assistant): it ends with that session's
    /// credentials, and when somebody ends it.
    begun_on: Option<BegunOn>,
    /// Set when the answer goes to a language model and not to the person.
    model: Option<ToldModel>,
}

/// What a model may be told that reads on a person's behalf (the site assistant).
#[derive(Debug, Clone, Copy)]
struct ToldModel {
    /// The names of private files: they may say something of a person.
    private_files: bool,
}

impl Invoker {
    /// The command-line operator: every permission (no account), full authority, recorded as
    /// the command line. Only the holder of the process's [`OperatorKey`] can make one.
    pub fn operator(key: &OperatorKey) -> Self {
        Self {
            principal: Principal {
                is_admin: true,
                ..Principal::default()
            },
            actor: Actor::operator(key),
            front: Front::Cli,
            begun_on: None,
            model: None,
        }
    }

    /// The operator, for this crate's own unit tests: in no build but theirs.
    #[cfg(test)]
    pub(crate) fn operator_in_unit_tests() -> Self {
        Self::operator(&OperatorKey(()))
    }

    /// The caller of a web request through `front` (the web API or the agent interface): its
    /// principal as the request resolved it — for a token, the owner's narrowed to the
    /// token's scope — and the request's own actor ([`crate::api::Caller::actor`]: its origin,
    /// token and ceiling), recorded as that front.
    pub(crate) fn caller(caller: &crate::api::Caller, front: Front) -> Self {
        let source = match front {
            Front::Agent => Source::Agent,
            Front::Api | Front::Cli => Source::Api,
        };
        Self::made(caller.principal.clone(), caller.actor(source), front)
    }

    /// An invoker made of its parts: tests that drive several fronts with one principal
    /// (`testing` feature only). Its actor is narrowed to the principal, as a caller's is.
    #[cfg(feature = "testing")]
    pub fn of(principal: Principal, actor: Actor, front: Front) -> Self {
        Self::made(principal, actor, front)
    }

    /// An invoker whose actor can never do more than its principal holds: unless the principal
    /// is an administrator's own, every authority the gate reads for the actor is narrowed to
    /// the principal's permissions (a token's scope; thirty-seventh review AD1).
    fn made(principal: Principal, actor: Actor, front: Front) -> Self {
        let actor = if principal.is_admin {
            actor
        } else {
            actor.within(&principal.permissions)
        };
        Self {
            principal,
            actor,
            front,
            begun_on: None,
            model: None,
        }
    }

    /// The person signed in to the administration, as the request resolved them: for the pages
    /// that run a tool on their behalf (the approval inbox). Its front is the web's.
    pub fn signed_in(principal: &crate::Principal) -> Self {
        Self {
            begun_on: principal.begun_on(),
            ..Self::made(principal.0.clone(), principal.actor(), Front::Api)
        }
    }

    /// Whoever looks at the site without signing in, `visitor`: for reading what everybody may
    /// read on behalf of someone who may read more (the site assistant).
    pub(crate) fn visiting(visitor: &Principal) -> Self {
        Self::looking_as(visitor.clone())
    }

    /// The same invoker, reading for a language model: of the library's files it is told the
    /// person's own only, and private ones only if `private_files`.
    pub(crate) fn telling_a_model(&self, private_files: bool) -> Self {
        Self {
            model: Some(ToldModel { private_files }),
            ..self.clone()
        }
    }

    /// The same invoker, carrying out a step of the site assistant's plan run `id`.
    pub(crate) fn for_assistant_plan(&self, id: uuid::Uuid) -> Self {
        Self {
            actor: self.actor.clone().for_assistant_plan(id),
            ..self.clone()
        }
    }

    /// Whoever asks for a call that a person makes, as the web API would let them in now: bound
    /// to reading, here where it is made, so that nothing it is handed to can write as it (the
    /// gate and every content write refuse it, and the executor finds no person present).
    pub(crate) fn asking(caller: &crate::api::Caller) -> Self {
        let actor = caller.actor(Source::Api).bound_to(false, false);
        Self::made(caller.principal.clone(), actor, Front::Api)
    }

    /// An account nobody is signed in to at the moment, asked what it may see: bound to reading,
    /// like [`asking`](Self::asking).
    pub(crate) fn looking_as(principal: Principal) -> Self {
        let actor = Actor::only_reading(&principal);
        Self::made(principal, actor, Front::Api)
    }

    /// The same invoker, making the one call that approval request `id` asked for.
    pub(crate) fn approving(&self, id: uuid::Uuid) -> Self {
        Self {
            actor: self.actor.clone().for_approval(id),
            ..self.clone()
        }
    }

    /// The same invoker, never able to do more than `other` holds too: its permissions and roles
    /// are those both have, and it is nobody's administrator.
    pub(crate) fn within_both(&self, other: &Principal) -> Self {
        let mut principal = self.principal.clone();
        principal.permissions = other
            .permissions
            .iter()
            .filter(|permission| self.principal.can(permission))
            .cloned()
            .collect();
        principal.roles.retain(|role| other.roles.contains(role));
        principal.is_admin = false;
        Self::made(principal, self.actor.clone(), self.front)
    }

    /// The same invoker acting as `actor`, an actor its own was turned into for one call
    /// (`Site::prepare`): never a wider one, since the site makes it from this invoker's.
    pub(super) fn acting_as(&self, actor: Actor) -> Self {
        Self {
            actor,
            ..self.clone()
        }
    }

    /// The same invoker with `principal`, its account as it stands now, narrowed to what the
    /// actor may do at most.
    pub(crate) fn standing_as(&self, principal: Principal) -> Self {
        Self {
            principal: self.actor.narrowed_principal(principal),
            ..self.clone()
        }
    }

    /// The invoker's account as it stands now; anonymous when it was blocked or deleted, and, for
    /// work that a session began and that goes on after its request, when that session's
    /// credentials are no longer good (its sessions were ended, its password changed) or somebody
    /// ended that one session (seventy-seventh review BR4).
    pub(crate) async fn account_now(&self, ctx: &AppContext) -> Result<Principal> {
        let account = self.actor.user_id();
        let Some(begun_on) = &self.begun_on else {
            return ctx.access.principal_for(account).await;
        };
        // Sessions kept in memory have no table that says so, and none is ended by itself.
        if ctx.sessions_in_database
            && corlith_http::session::was_ended(&ctx.db, &begun_on.key).await?
        {
            return Ok(Principal::default());
        }
        ctx.access
            .principal_for_session(account, begun_on.epoch)
            .await
    }

    /// The actor the tool acts as through the authority gate.
    pub fn actor(&self) -> &Actor {
        &self.actor
    }

    pub fn principal(&self) -> &Principal {
        &self.principal
    }
}

impl corlith_tools::Invoker for Invoker {
    fn front(&self) -> Front {
        self.front
    }

    fn holds(&self, permission: &str) -> bool {
        self.principal.can(permission)
    }

    /// An allow-list (thirty-ninth review AF3): the command line's operator, and a signed-in
    /// session acting for the principal's own account. A token, a job's or a schedule's actor
    /// (unattended) and an actor that states nothing are no one; so is any origin added later
    /// until it is listed here.
    fn person_present(&self) -> bool {
        use crate::governance::Bearer;
        if self.actor.is_operator() {
            return true;
        }
        match self.actor.origin().bearer() {
            Bearer::Session => {
                self.principal.user_id().is_some()
                    && self.principal.user_id() == self.actor.user_id()
            }
            Bearer::Unstated | Bearer::Token | Bearer::Unattended => false,
        }
    }

    fn may_change_authority(&self) -> Result<()> {
        crate::governance::require_step_up(&self.actor)
    }

    /// Bound to the definition, and acting for the tool: a revision a commit saves records the
    /// tool's name (the record of a content save).
    fn bound(&self, definition: &'static Definition) -> Self {
        Self {
            actor: self
                .actor
                .clone()
                .bound_to(definition.authority, definition.effect != Effect::Read)
                .for_tool(definition.name),
            ..self.clone()
        }
    }

    fn planning(&self, definition: &'static Definition) -> Self {
        Self {
            actor: self
                .actor
                .clone()
                .bound_to(definition.authority, false)
                .for_tool(definition.name),
            ..self.clone()
        }
    }
}

/// The site's tools.
pub type Tools = corlith_tools::Registry<AppContext, Invoker>;

/// Every tool of the site (built once).
pub fn registry() -> Result<&'static Tools> {
    static TOOLS: OnceLock<std::result::Result<Tools, String>> = OnceLock::new();
    TOOLS
        .get_or_init(|| defs::registry().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| Error::internal(error.clone()))
}

/// Run tool `name` for `invoker` (the one executor; see the module documentation).
pub async fn run(
    ctx: &AppContext,
    invoker: &Invoker,
    name: &str,
    input: serde_json::Value,
    flags: Flags,
) -> Result<Ran> {
    registry()?.run(ctx, invoker, name, input, flags).await
}

/// The SHA-256 of `text`, in hex.
pub(crate) fn digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Tool `name`'s plan alone, for `invoker` (`testing` feature only): the test that every
/// tool's plan changes nothing.
#[cfg(feature = "testing")]
pub async fn plan_only(
    ctx: &AppContext,
    invoker: &Invoker,
    name: &str,
    input: serde_json::Value,
) -> Result<()> {
    registry()?.plan_only(ctx, invoker, name, input).await
}

/// One route the application's modules declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredRoute {
    pub method: String,
    pub path: String,
    pub module: &'static str,
}

/// What the application was built from, for the tools that report on the site.
#[derive(Debug, Clone, Default)]
pub struct SiteFacts {
    /// Every migration of every module, in order.
    pub migrations: Vec<Migration>,
    /// Every route the modules declared (the web API's are described by its own table).
    pub routes: Vec<DeclaredRoute>,
}

impl SiteFacts {
    pub(crate) fn of(modules: &[std::sync::Arc<dyn Module>], migrations: &[Migration]) -> Self {
        Self {
            migrations: migrations.to_vec(),
            routes: modules
                .iter()
                .flat_map(|module| {
                    module
                        .routes()
                        .declared()
                        .into_iter()
                        .map(|(method, path)| DeclaredRoute {
                            method: method.to_string(),
                            path,
                            module: module.name(),
                        })
                })
                .collect(),
        }
    }
}

/// Begin to roll import `id` back as the signed-in `principal`, who confirmed a moment ago that it
/// is them, and leave the rest to a task of this server: a rollback takes minutes. Refused when
/// an import over the same site works. Each deletion is made with the rights the account has at
/// that moment, and what stays is among the run's messages. It ends early when the account loses
/// the right or is blocked, and when the credentials of the session that began it are no longer
/// good: its sessions were ended, all or that one, or its password changed. Signing out in the one
/// browser changes no credentials, and the work goes on (seventy-sixth review BQ2). What the
/// administration's page of imports calls: the tool `import.rollback` is on the command line only.
pub async fn roll_back_import(
    ctx: &AppContext,
    principal: &crate::principal::Principal,
    id: uuid::Uuid,
) -> Result<()> {
    let actor = principal.actor();
    crate::governance::require_step_up(&actor)?;
    let invoker = Invoker {
        begun_on: Some(principal.begun_on().ok_or_else(|| {
            Error::access_denied("only a person signed in rolls an import back here")
        })?),
        ..Invoker::made((**principal).clone(), actor, Front::Api)
    };
    let invoker = corlith_tools::Invoker::bound(&invoker, &imports::ROLLBACK_TOOL);
    let lease = Writes::rolling_back(ctx, &invoker)
        .begin_import_rollback(id)
        .await?;
    let ctx = ctx.clone();
    tokio::spawn(crate::governance::agents::carried(async move {
        let site = Writes::rolling_back(&ctx, &invoker);
        if let Err(error) = Box::pin(imports::carry_out(&site, lease)).await {
            tracing::error!(%error, run = %id, "the rollback of an import ended early; it can be begun again");
        }
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use corlith_auth::{Principal, UserSummary};
    use corlith_tools::{Front, Invoker as _};
    use uuid::Uuid;

    use super::{Invoker, OperatorKey};
    use crate::governance::{Actor, Bearer, Origin};

    /// Thirty-ninth review AF3: a person is present for the operator and for a signed-in
    /// session, and for nothing else — not a token, not a job's or a schedule's actor
    /// (unattended), not an actor that states nothing — on every front.
    #[test]
    fn a_person_is_present_only_for_a_session_or_the_operator() {
        let id = Uuid::now_v7();
        let signed_in = Principal {
            user: Some(UserSummary {
                id,
                username: "ada".to_owned(),
                email: "ada@example.com".to_owned(),
            }),
            is_admin: true,
            ..Principal::default()
        };
        // The account's actor with each origin in turn.
        let with = |bearer| Actor::unattended(id).from_origin(Origin::testing(bearer, false));
        for front in Front::ALL {
            let present =
                |actor: Actor| Invoker::of(signed_in.clone(), actor, front).person_present();
            assert!(present(with(Bearer::Session)), "{front:?}: a session");
            assert!(!present(with(Bearer::Token)), "{front:?}: a token");
            assert!(!present(with(Bearer::Unattended)), "{front:?}: unattended");
            assert!(!present(Actor::unattended(id)), "{front:?}: unattended");
            assert!(!present(with(Bearer::Unstated)), "{front:?}: unstated");
            // A session whose principal is no one signed in is no one.
            let anonymous = Invoker::of(Principal::default(), with(Bearer::Session), front);
            assert!(!anonymous.person_present(), "{front:?}: no one signed in");
        }
        let operator = Invoker::operator(&OperatorKey::testing());
        assert!(operator.person_present(), "the operator");
    }

    /// The record of a content save: an invoker bound to a tool (its plan's and its commit's)
    /// acts for that tool, and is attributed as the invoker it was made from — the operator
    /// through the command line here —, never from anything the call sent.
    #[test]
    fn a_bound_invoker_is_attributed_with_its_tool() {
        let definition = super::registry()
            .expect("tools")
            .get("cache.clear")
            .expect("a tool")
            .definition;
        let operator = Invoker::operator(&OperatorKey::testing());
        for invoker in [operator.bound(definition), operator.planning(definition)] {
            let by = invoker.actor().attribution();
            assert_eq!(by.tool.as_deref(), Some("cache.clear"));
            assert_eq!(
                (by.kind.as_str(), by.front.as_deref(), by.source.as_str()),
                ("operator", Some("cli"), "cli")
            );
        }
        assert_eq!(
            operator.actor().attribution().tool,
            None,
            "unbound: no tool"
        );
    }

    /// Thirty-seventh review AD9: the operator's key is had once per process; whoever asks after
    /// the `corlith` binary's entry claimed it gets nothing.
    #[test]
    fn the_operators_key_is_claimed_once_per_process() {
        assert!(OperatorKey::claim().is_some());
        for _ in 0..3 {
            assert!(OperatorKey::claim().is_none());
        }
    }

    /// Exploit: a full administrator approves what a narrow token asked for. The call has what
    /// both hold and is nobody's administrator.
    #[test]
    fn an_approved_call_has_only_what_both_hold() {
        let holding = |permissions: &[&str], is_admin| Principal {
            permissions: permissions.iter().map(|id| (*id).to_owned()).collect(),
            is_admin,
            ..Principal::default()
        };
        let approver = Invoker::operator(&OperatorKey(()));
        let both = approver.within_both(&holding(&["a.one"], true));
        assert!(!both.principal.is_admin);
        assert!(both.principal.can("a.one") && !both.principal.can("b.two"));

        let approver = Invoker {
            principal: holding(&["b.two"], false),
            ..approver
        };
        let both = approver.within_both(&holding(&["a.one", "b.two"], false));
        assert!(both.principal.can("b.two") && !both.principal.can("a.one"));
    }
}
