//! **Tools: one definition, three fronts** (ARCHITECTURE "Tools").
//!
//! A tool is one operation of the site, declared once ([`Definition`]): a stable name
//! (`area.verb`), a typed input and output (Rust types whose JSON Schema is derived, dialect
//! 2020-12), the permissions it needs, whether it changes authority (and so needs the acting
//! account's step-up), its [`Effect`] (a destructive tool needs confirmation), whether it is
//! idempotent, the audit action its changes are recorded under, and its [`Stability`].
//!
//! A tool's body is split in two ([`Tool`]): [`Tool::plan`] decides what to do and changes
//! nothing; [`Tool::commit`] does what the plan says. A real call is the plan, then its commit;
//! a dry run is the same plan, reported ([`Preview`]) — so what a dry run says and what the
//! real call does are not two pieces of code. A tool offers a dry run only by implementing
//! [`Preview`] (registered with [`Registry::with_preview`]); nothing else can declare one.
//!
//! Neither half is handed the site itself ([`Site`]): a plan gets a view that reads only
//! ([`Site::Reads`]), so a write from a plan — and so from a dry run — does not compile; a
//! commit gets a handle whose writes act as the invoker bound to the tool's definition
//! ([`Site::Writes`]), so a body cannot write around the site's authority gate or act as anyone
//! else (thirty-eighth review AE3, AE4).
//!
//! The [`Registry`] holds the tools and is **the one executor**: [`Registry::run`] makes the
//! same decision, in the same order, whichever front calls it — the command line, the web API
//! or the agent interface — and the fronts hold no authority logic of their own. The decision
//! is one function, which [`Registry::run`] enforces and [`Registry::callable`] reports, and a
//! dry run is held to it exactly as the real call is (a dry run previews what the caller may
//! do; it is never a way to learn what it may not):
//!
//! 1. the tool exists and is offered on the invoker's front ([`Definition::off`]: its own
//!    `not_on`, and no tool that destroys something or changes authority on the agent
//!    front) ([`Error::NotFound`]);
//! 2. the invoker holds every permission the tool declares ([`Error::AccessDenied`]; a web or
//!    agent caller's permissions are already narrowed to its token's scope);
//! 3. a dry run is asked only of a tool that can report honestly ([`DRY_RUN_FIELD`]);
//! 4. a tool that destroys something or changes authority is run, or previewed, only for an
//!    invoker a person is present for ([`Invoker::person_present`]): never for an API token,
//!    on any front ([`Error::AccessDenied`], [`TOKEN_NEEDS_APPROVAL`]; thirty-eighth review
//!    AE1: the credential decides, not the route it took);
//! 5. a destructive tool is confirmed ([`CONFIRM_FIELD`]) — a dry run, which changes nothing,
//!    needs no confirmation;
//! 6. a tool that changes authority is run, or previewed, only by an invoker that may change
//!    it now ([`Invoker::may_change_authority`]: the step-up);
//! 7. the input is decoded strictly into the tool's input type ([`INPUT_FIELD`]);
//! 8. the plan runs on a view that reads only, as the invoker bound to the definition and to
//!    reading ([`Invoker::planning`]); the commit runs as the invoker bound to its definition
//!    ([`Invoker::bound`]): it can change authority only if it declares `authority`, write
//!    only if it is not a read; its own operation writes the audit record and attribution
//!    through the site's authority gate (the registry writes no second record).
//!
//! What a token may not run it may have planned for a person ([`Registry::propose`]: the plan
//! and its rehearsal, never a commit); [`Registry::run_approved`] is that person's own call, held
//! to every point above and committed only while its plan is the one they approved.
//!
//! The fronts derive everything else from the definition: arguments and output formats
//! ([`render`]), routes and the OpenAPI description ([`openapi`]), the agent tool list and
//! the marking of tool output as data ([`agent`]), exit codes ([`exit_code`]).

pub mod agent;
pub mod openapi;
pub mod render;

use std::collections::BTreeMap;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Result, msg};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The error key of a destructive tool called without confirmation.
pub const CONFIRM_FIELD: &str = "confirm";
/// The error key of a dry run asked of a tool that cannot report what it would do.
pub const DRY_RUN_FIELD: &str = "dry_run";
/// The error key of an input that does not decode into the tool's input type.
pub const INPUT_FIELD: &str = "input";

/// Why no tool that destroys something or changes authority is offered on the agent front
/// (thirty-seventh review AD4): there an agent's own word would be the only approval. What an
/// agent may do is ask ([`Registry::propose`], the approval inbox): a person then makes the call.
pub const AGENT_NEEDS_APPROVAL: &str = "it destroys something or changes authority, which needs \
     a person: an agent may only ask for it through the approval inbox (`approval.ask`), where \
     the site takes requests";

/// Why an API token is refused every tool that destroys something or changes authority, on
/// every front (thirty-eighth review AE1): an agent may hold the token, and whatever it sends —
/// `confirm=true` included — is its own word, not a person's. It holds with the approval inbox
/// too: what a token asks for there is run as a call of the person who approves it.
pub const TOKEN_NEEDS_APPROVAL: &str = "it destroys something or changes authority, which needs \
     a person: an API token may only ask for it through the approval inbox (`approval.ask`), \
     where the site takes requests; sign in or use the command line";

/// What a tool does to the site.
///
/// A tool is `Destructive` when what it removes or replaces cannot be had back from the site
/// itself (a deletion, an import that replaces stored documents, an erasure); `Write` when the
/// site can be put back as it was by another call; `Read` when it changes nothing. Review owns
/// this classification; the code holds what it can: a tool declared `Read` writes nothing
/// through the gate (its bound actor is refused), and a test runs every tool and checks what it
/// changed and recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Reads only.
    Read,
    /// Changes something that can be changed back.
    Write,
    /// Removes or replaces something that cannot be had back from the site itself: it needs
    /// confirmation (`--yes`, `confirm=true`), is not offered to agents and is refused to an
    /// API token on every front.
    Destructive,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Destructive => "destructive",
        }
    }
}

/// A tool's place under the interface stability policy (`docs/plugins/interface-stability.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stability {
    /// May change or go in any release.
    Experimental,
    /// Its name, its input fields and their meaning change only as the policy's breaking
    /// changes do: announced, deprecated first.
    Stable,
}

impl Stability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Experimental => "experimental",
            Self::Stable => "stable",
        }
    }
}

/// The fronts a tool is offered through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Front {
    /// The `corlith` command.
    Cli,
    /// The web API (`/api/v1/tools/<name>`).
    Api,
    /// The agent interface (`/api/v1/agent`).
    Agent,
}

impl Front {
    pub const ALL: [Self; 3] = [Self::Cli, Self::Api, Self::Agent];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Api => "api",
            Self::Agent => "agent",
        }
    }
}

/// Files the command line exchanges for one field (the web fronts exchange the field itself:
/// never a path on the server).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    None,
    /// The input field (a map of name → document) is read from a directory of `<name>.yml`
    /// files named by the positional argument `DIR`.
    DirectoryIn(&'static str),
    /// The output field (a map of name → document) is written to a directory of `<name>.yml`
    /// files named by the positional argument `DIR`; the command prints the rest.
    DirectoryOut(&'static str),
    /// The input field (a map of relative path → text) is read from the tree of files below the
    /// directory named by the positional argument `DIR` (content files: the command line reads
    /// it, refusing links and anything outside it, and the tool checks every path again).
    TreeIn(&'static str),
    /// The output field (a map of relative path → text) is written below the directory named by
    /// the positional argument `DIR`; the command prints the rest.
    TreeOut(&'static str),
    /// The input field (a text) is read from the file named by the positional argument `FILE`
    /// (`-`: standard input).
    TextIn(&'static str),
    /// The output field (a text) is written to the file named by the positional argument `FILE`
    /// (`-`: standard output, and nothing else is printed); the command prints the rest.
    TextOut(&'static str),
}

impl Files {
    /// The field exchanged as files, if one is.
    pub fn field(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::DirectoryIn(field)
            | Self::DirectoryOut(field)
            | Self::TreeIn(field)
            | Self::TreeOut(field)
            | Self::TextIn(field)
            | Self::TextOut(field) => Some(field),
        }
    }

    /// Whether the field is read from files (an input), rather than written to them.
    pub fn is_input(self) -> bool {
        matches!(
            self,
            Self::DirectoryIn(_) | Self::TreeIn(_) | Self::TextIn(_)
        )
    }
}

/// How the command line spells a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliShape {
    /// The command's words (`["user", "block"]`).
    pub command: &'static [&'static str],
    /// Input fields taken as positional arguments, in order.
    pub positional: &'static [&'static str],
    /// Input fields whose option is spelled otherwise (`("roles", "role")`: `--role`).
    pub renamed: &'static [(&'static str, &'static str)],
    /// An input field read from standard input (`--password-stdin`) or an environment
    /// variable, never from an argument.
    pub secret: Option<(&'static str, &'static str)>,
    pub files: Files,
    /// The output field holding the rows a table shows (`None`: the output's own members).
    pub rows: Option<&'static str>,
    /// A boolean output field that says whether what was asked about is in order: when it is
    /// `false` the command prints its output as always and then exits with [`exit::FAILURE`],
    /// so a script can ask (`corlith doctor`).
    pub passes: Option<&'static str>,
}

impl CliShape {
    /// A command with no positional arguments and nothing renamed.
    pub const fn words(command: &'static [&'static str]) -> Self {
        Self {
            command,
            positional: &[],
            renamed: &[],
            secret: None,
            files: Files::None,
            rows: None,
            passes: None,
        }
    }
}

/// One tool, declared once.
#[derive(Debug, Clone, Copy)]
pub struct Definition {
    /// `area.verb`: lower-case letters and `_`, two words.
    pub name: &'static str,
    /// One line: what it does.
    pub summary: &'static str,
    /// Every permission it needs (at least one).
    pub permissions: &'static [&'static str],
    /// It changes who may do what (accounts, roles, grants, configuration): it goes through
    /// the authority gate and needs the acting account's step-up. A tool that does not say so
    /// cannot change authority: its bound invoker is refused by the gate's step-up.
    pub authority: bool,
    pub effect: Effect,
    /// Running it twice with the same input leaves the site as running it once.
    pub idempotent: bool,
    /// The audit action its changes are recorded under (a name in the kernel's action table);
    /// `None` for a tool that changes nothing, and for one whose change is recorded as a
    /// revision alone ([`revisions`](Self::revisions)).
    pub audit: Option<&'static str>,
    /// Its change is recorded as a revision of each item it saves (the record of a content
    /// save: who made it, its token, its front and this tool, in the item's hash chain) — beside
    /// its audit record, if it declares one. A tool that changes something declares an audit
    /// action, revisions, or both.
    pub revisions: bool,
    pub stability: Stability,
    pub cli: CliShape,
    /// Fronts it is deliberately not offered through, each with the reason (the parity
    /// tripwire fails for a missing front without one).
    pub not_on: &'static [(Front, &'static str)],
}

impl Definition {
    /// Why it is not offered through `front`, if it is not: its own `not_on` reason, or — on
    /// the agent front — [`AGENT_NEEDS_APPROVAL`] when it destroys something or changes
    /// authority (one rule, not an entry each such tool must remember).
    pub fn off(&self, front: Front) -> Option<&'static str> {
        if let Some((_, reason)) = self.not_on.iter().find(|(not, _)| *not == front) {
            return Some(reason);
        }
        (front == Front::Agent && needs_approval(self)).then_some(AGENT_NEEDS_APPROVAL)
    }

    /// Whether it is offered through `front`.
    pub fn on(&self, front: Front) -> bool {
        self.off(front).is_none()
    }
}

/// Who calls a tool, as the front that took the call established it.
pub trait Invoker: Send + Sync + Sized + 'static {
    /// The front the call came through.
    fn front(&self) -> Front;
    /// Whether the invoker holds `permission` now (a token's caller: within its scope).
    fn holds(&self, permission: &str) -> bool;
    /// Whether a person is present for this call, who can approve what destroys something or
    /// changes authority: a signed-in session or the command line, and nothing else — never an
    /// API token, a job or a schedule, or a caller that does not say what it is, on whatever
    /// front (thirty-eighth review AE1; an allow-list, thirty-ninth review AF3).
    fn person_present(&self) -> bool;
    /// Whether the invoker may change authority now (the acting account's step-up).
    fn may_change_authority(&self) -> Result<()>;
    /// The invoker a tool's commit acts as: this one, held to `definition` — unable to change
    /// authority unless it declares `authority`, unable to write unless it changes the site —
    /// so a definition that understates what its body does is refused by the gate, not
    /// believed.
    #[must_use]
    fn bound(&self, definition: &'static Definition) -> Self;
    /// The invoker a tool's plan acts as: [`bound`](Self::bound), and unable to write whatever
    /// the definition says (thirty-eighth review AE3), so no change through the gate can
    /// commit from a plan or a dry run.
    #[must_use]
    fn planning(&self, definition: &'static Definition) -> Self;
}

/// Made by the executor alone, once [`admit`] has decided a call (thirty-ninth review AF6): what
/// [`Site::reads`] and [`Site::writes`] take, so the handles a tool's body is given can be had
/// through the executor and nowhere else.
#[derive(Debug)]
pub struct Admitted(());

/// A half of a tool's call, as the executor runs it.
pub type Half<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the executor hands a tool's two halves in place of the site itself (thirty-eighth
/// review AE3, AE4): a view that reads only, for the plan, and a handle whose writes act as
/// the commit's bound invoker. Neither gives a body the site's raw context, and neither can be
/// had but from the executor ([`Admitted`]).
pub trait Site<I: Invoker>: Sync + 'static {
    /// What a plan is given: reads only. It has no write, so a plan — and a dry run — cannot
    /// change anything by construction.
    type Reads<'a>: Send + Sync
    where
        Self: 'a;
    /// What a commit is given: every write it offers acts as `invoker` through the site's
    /// authority gate (or an audited path), so a body neither writes around the gate nor acts
    /// as anyone but its bound invoker.
    type Writes<'a>: Send + Sync
    where
        Self: 'a;

    /// The read view, as `invoker` (the plan's: [`Invoker::planning`]).
    fn reads<'a>(&'a self, invoker: &'a I, admitted: Admitted) -> Self::Reads<'a>;

    /// The write handle, as `invoker` (the commit's: [`Invoker::bound`]).
    fn writes<'a>(&'a self, invoker: &'a I, admitted: Admitted) -> Self::Writes<'a>;

    /// Called once for each call the executor admitted, before its plan (forty-first review
    /// AH5): the site's chance to turn a proof `invoker` carries that only one check may use (a
    /// password given for this request) into a witness for this one call, so its plan and its
    /// commit are both admitted by it and nothing after them is. `Some` is the invoker both
    /// halves are made from; `None` keeps `invoker` as it is (the default). An error refuses the
    /// call before its plan. `dry_run`: nothing will be committed (a site that counts changes
    /// counts this one as none).
    fn prepare<'a>(
        &'a self,
        invoker: &'a I,
        definition: &'static Definition,
        dry_run: bool,
    ) -> Half<'a, Result<Option<I>>> {
        let _ = (invoker, definition, dry_run);
        Box::pin(async { Ok(None) })
    }

    /// Run `half` — a plan as its planning invoker, a commit as its bound one — as `invoker`:
    /// the site's chance to make `invoker` the one answer to "who acts" for whatever the half
    /// reaches (thirty-ninth review AF5: the kernel runs it in a scope of the invoker's bound
    /// actor, replacing the request's). By default, as it is.
    fn acting<'a, T: Send + 'a>(&'a self, invoker: &'a I, half: Half<'a, T>) -> Half<'a, T> {
        let _ = invoker;
        half
    }
}

/// One tool's behaviour over the site `C`, called by invokers `I`: a plan, then its commit.
#[async_trait]
pub trait Tool<C: Site<I>, I: Invoker>: Send + Sync + 'static {
    type Input: DeserializeOwned + JsonSchema + Send;
    type Output: Serialize + JsonSchema + Send;
    /// What [`plan`](Self::plan) decided, for [`commit`](Self::commit) to carry out.
    type Plan: Send + Sync;

    fn definition(&self) -> &'static Definition;

    /// Decide what to do: read the site, make every check that can be made before acting, and
    /// change nothing. It is given a view that reads only, as an invoker that cannot write
    /// through the gate (a test runs every registered tool's plan alone, as each kind of
    /// caller, and compares the site's content). A dry run is this plan, reported.
    async fn plan(&self, site: &C::Reads<'_>, input: Self::Input) -> Result<Self::Plan>;

    /// Do what `plan` decided (through the gate, which checks again under its lock).
    async fn commit(&self, site: &C::Writes<'_>, plan: Self::Plan) -> Result<Self::Output>;

    /// The output as lines for a person (the command line's default format).
    fn text(&self, output: &Self::Output) -> Vec<String>;
}

/// A tool that can report what it would do: its dry run is its [`Tool::plan`], reported here
/// and never committed. Only a tool registered with [`Registry::with_preview`] offers one.
#[async_trait]
pub trait Preview<C: Site<I>, I: Invoker>: Tool<C, I> {
    /// What the call would do, from its plan.
    fn preview(&self, plan: &Self::Plan) -> Self::Output;

    /// Make the checks a plan cannot make by reading, for a dry run alone, before it is
    /// [previewed](Self::preview): a tool whose commit is decided under a lock (a change of
    /// authority) has the site carry the change out and roll it back, so that the dry run is
    /// refused exactly when the call would be. It is given what the plan was, as the planning
    /// invoker, so it can keep nothing. Default: the plan made every check.
    async fn rehearse(&self, site: &C::Reads<'_>, plan: &Self::Plan) -> Result<()> {
        let _ = (site, plan);
        Ok(())
    }

    /// What the plan stands on, for a call that a person approves later ([`Registry::propose`]):
    /// the revision of the item it would change, a digest of the document. It is another one
    /// whenever anything the call depends on changed, also where the preview would read the same,
    /// and the commit is held to it. `None` (the default): the tool cannot be asked for.
    fn basis(&self, plan: &Self::Plan) -> Option<String> {
        let _ = plan;
        None
    }

    /// What the plan stands on, for a step of a plan that a person reads now and carries out
    /// later themselves ([`Registry::draft`]): as [`basis`](Self::basis), for the tools that no
    /// token may ask for too. Default: the basis, and nothing (an empty text) without one — the
    /// preview is then all that the step is held to.
    fn footing(&self, plan: &Self::Plan) -> String {
        self.basis(plan).unwrap_or_default()
    }

    /// What the site says of the call to the person who decides it, as the planning invoker may
    /// see it ([`Registry::describe`]): what the thing is, and everything else the call removes
    /// or changes. Refused when the invoker could not carry the whole call out. Default: the
    /// tool cannot be asked for.
    async fn describe(&self, site: &C::Reads<'_>, plan: &Self::Plan) -> Result<Description> {
        let _ = (site, plan);
        Err(cannot_be_asked_for(self.definition().name))
    }

    /// Whether a call of this tool, which destroys something, may be a step of a drafted plan
    /// ([`Registry::draft`]), where the person confirms that very step on its own. Its preview then
    /// says how much is destroyed, and its [`footing`](Self::footing) stands on what is. Default:
    /// no. Of no meaning for a tool that destroys nothing.
    fn destroys_as_a_step(&self) -> bool {
        false
    }
}

/// One thing the site says of a call: what it is, and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Fact {
    pub name: String,
    pub value: String,
}

/// A call as the site describes it to one person ([`Preview::describe`]): the site's own words,
/// with the names and titles in them bounded and cleaned by whoever made it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Description {
    /// What the call is about, by its id: never text anyone wrote.
    pub target: String,
    pub facts: Vec<Fact>,
    /// What else goes with it.
    pub removes: Vec<String>,
    /// What else is changed by it.
    pub changes: Vec<String>,
    /// What of that this person may not see, by number and kind.
    pub unseen: Vec<String>,
    /// How many things the call removes or changes, those not seen among them.
    pub touches: usize,
}

impl Description {
    /// The description as lines.
    pub fn lines(&self) -> Vec<String> {
        self.facts
            .iter()
            .map(|fact| format!("{}: {}", fact.name, fact.value))
            .chain(self.removes.iter().cloned())
            .chain(self.changes.iter().cloned())
            .chain(self.unseen.iter().cloned())
            .collect()
    }
}

/// Asked of the registry: whether to confirm and whether to only report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    /// The caller confirmed a destructive tool.
    pub confirmed: bool,
    pub dry_run: bool,
}

/// What a call returned.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    /// The output, as JSON of the tool's output type.
    pub output: Value,
    /// The output as lines for a person.
    pub text: Vec<String>,
}

/// What a call would do, as [`Registry::propose`] found it: what a person approves.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    /// The tool's preview of its plan, as JSON of its output type.
    pub output: Value,
    /// The same as lines for a person.
    pub text: Vec<String>,
    /// What the plan stands on ([`Preview::basis`]).
    pub basis: String,
}

impl Proposal {
    /// Whether `other` is the same plan on the same basis (the lines follow from the output).
    pub fn same_as(&self, other: &Self) -> bool {
        self.output == other.output && self.basis == other.basis
    }
}

/// How an approved call ended ([`Registry::run_approved`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Approved {
    Ran(Ran),
    /// Its plan is no longer the approved one: nothing was run.
    Changed(Proposal),
}

/// A tool as the fronts describe it.
#[derive(Debug, Clone)]
pub struct Described {
    pub definition: &'static Definition,
    /// It can report what it would do, through the same checks, without doing it: it was
    /// registered with a [`Preview`] of its plan.
    pub dry_run: bool,
    /// It destroys something and says that it may be a step of a drafted plan all the same
    /// ([`Preview::destroys_as_a_step`]).
    pub destroys_as_a_step: bool,
    /// The JSON Schema (2020-12, subschemas inlined) of its input.
    pub input: Value,
    /// The JSON Schema of its output.
    pub output: Value,
}

#[async_trait]
trait Erased<C: Site<I>, I: Invoker>: Send + Sync {
    fn described(&self) -> Described;
    /// Decode `input`, plan as `planner`, and then commit as `committer` — or, in a dry run,
    /// preview.
    async fn run_value(
        &self,
        site: &C,
        planner: &I,
        committer: &I,
        input: Value,
        dry_run: bool,
    ) -> Result<Ran>;
    /// Decode `input`, nothing else.
    fn check_input(&self, input: Value) -> Result<()>;
    /// Decode `input`, plan as `planner` and rehearse it: what the call would do, committed
    /// never.
    async fn propose_value(
        &self,
        site: &C,
        planner: &I,
        input: Value,
        purpose: Purpose,
    ) -> Result<Proposal>;
    /// [`propose_value`](Self::propose_value), and the same plan described.
    async fn describe_value(
        &self,
        site: &C,
        planner: &I,
        input: Value,
    ) -> Result<(Proposal, Description)>;
    /// Decode `input`, plan as `planner` and, if the plan is `approved`, commit it as
    /// `committer`.
    async fn run_approved_value(
        &self,
        site: &C,
        planner: &I,
        committer: &I,
        input: Value,
        approved: &Proposal,
        purpose: Purpose,
    ) -> Result<Approved>;
    /// Decode `input` and plan as `planner`, nothing else (the purity test).
    #[cfg(any(test, feature = "testing"))]
    async fn plan_value(&self, site: &C, planner: &I, input: Value) -> Result<()>;
}

/// The JSON Schema of `T` (2020-12, subschemas inlined, so it can be placed anywhere in a
/// larger document).
pub fn schema_of<T: JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|settings| settings.inline_subschemas = true)
        .into_generator();
    generator.into_root_schema_for::<T>().to_value()
}

fn decode<T: DeserializeOwned>(input: Value) -> Result<T> {
    serde_json::from_value(input).map_err(|error| {
        Error::invalid(
            INPUT_FIELD,
            msg!("tools-bad-input", detail = error.to_string()),
        )
    })
}

/// The output of tool `T` previewed from its plan.
type PreviewFn<C, I, T> = fn(&T, &<T as Tool<C, I>>::Plan) -> <T as Tool<C, I>>::Output;

/// Whom a proposal is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// A person who approves what a token asked for ([`Preview::basis`]).
    Approval,
    /// The person who carries it out themselves ([`Preview::footing`]).
    Draft,
}

/// What tool `T`'s plan stands on ([`Preview::basis`], [`Preview::footing`]).
type BasisFn<C, I, T> = fn(&T, &<T as Tool<C, I>>::Plan, Purpose) -> Option<String>;

fn basis<C: Site<I>, I: Invoker, T: Preview<C, I>>(
    tool: &T,
    plan: &T::Plan,
    purpose: Purpose,
) -> Option<String> {
    match purpose {
        Purpose::Approval => tool.basis(plan),
        Purpose::Draft => Some(tool.footing(plan)),
    }
}

/// The rehearsal of tool `T`'s plan ([`Preview::rehearse`]).
type RehearseFn<C, I, T> =
    for<'a> fn(&'a T, &'a C, &'a I, &'a <T as Tool<C, I>>::Plan) -> Half<'a, Result<()>>;

/// [`Preview::rehearse`] of `tool`, given the read view as `planner`.
fn rehearse<'a, C: Site<I>, I: Invoker, T: Preview<C, I>>(
    tool: &'a T,
    site: &'a C,
    planner: &'a I,
    plan: &'a T::Plan,
) -> Half<'a, Result<()>> {
    Box::pin(async move {
        tool.rehearse(&site.reads(planner, Admitted(())), plan)
            .await
    })
}

/// The description of tool `T`'s plan ([`Preview::describe`]).
type DescribeFn<C, I, T> =
    for<'a> fn(&'a T, &'a C, &'a I, &'a <T as Tool<C, I>>::Plan) -> Half<'a, Result<Description>>;

/// [`Preview::describe`] of `tool`, given the read view as `planner`.
fn describe<'a, C: Site<I>, I: Invoker, T: Preview<C, I>>(
    tool: &'a T,
    site: &'a C,
    planner: &'a I,
    plan: &'a T::Plan,
) -> Half<'a, Result<Description>> {
    Box::pin(async move {
        tool.describe(&site.reads(planner, Admitted(())), plan)
            .await
    })
}

/// How a tool that offers a dry run makes one.
struct DryRun<C: Site<I>, I: Invoker, T: Tool<C, I>> {
    describe: DescribeFn<C, I, T>,
    rehearse: RehearseFn<C, I, T>,
    preview: PreviewFn<C, I, T>,
    basis: BasisFn<C, I, T>,
    destroys_as_a_step: bool,
}

impl<C: Site<I>, I: Invoker, T: Tool<C, I>> Clone for DryRun<C, I, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: Site<I>, I: Invoker, T: Tool<C, I>> Copy for DryRun<C, I, T> {}

/// A registered tool and, if it offers one, its dry run.
struct Holder<C: Site<I>, I: Invoker, T: Tool<C, I>> {
    tool: T,
    preview: Option<DryRun<C, I, T>>,
    types: PhantomData<fn(&C, &I)>,
}

impl<C: Site<I>, I: Invoker, T: Tool<C, I>> Holder<C, I, T> {
    /// The plan of `input` as `planner`, rehearsed, and the proposal it makes.
    async fn proposed(
        &self,
        site: &C,
        planner: &I,
        input: Value,
        purpose: Purpose,
    ) -> Result<(T::Plan, Proposal)> {
        let input: T::Input = decode(input)?;
        let tool = &self.tool;
        let name = tool.definition().name;
        let Some(dry_run) = self.preview else {
            return Err(cannot_be_asked_for(name));
        };
        let plan = site
            .acting(
                planner,
                Box::pin(async move { tool.plan(&site.reads(planner, Admitted(())), input).await }),
            )
            .await?;
        site.acting(planner, (dry_run.rehearse)(tool, site, planner, &plan))
            .await?;
        let basis =
            (dry_run.basis)(tool, &plan, purpose).ok_or_else(|| cannot_be_asked_for(name))?;
        let output = (dry_run.preview)(tool, &plan);
        let proposal = Proposal {
            text: tool.text(&output),
            output: serde_json::to_value(&output).map_err(Error::internal)?,
            basis,
        };
        Ok((plan, proposal))
    }
}

fn cannot_be_asked_for(name: &str) -> Error {
    Error::access_denied(format!("the tool `{name}` cannot be asked for"))
}

#[async_trait]
impl<C, I, T> Erased<C, I> for Holder<C, I, T>
where
    C: Site<I>,
    I: Invoker,
    T: Tool<C, I>,
{
    fn described(&self) -> Described {
        Described {
            definition: self.tool.definition(),
            dry_run: self.preview.is_some(),
            destroys_as_a_step: self
                .preview
                .is_some_and(|dry_run| dry_run.destroys_as_a_step),
            input: schema_of::<T::Input>(),
            output: schema_of::<T::Output>(),
        }
    }

    async fn run_value(
        &self,
        site: &C,
        planner: &I,
        committer: &I,
        input: Value,
        dry_run: bool,
    ) -> Result<Ran> {
        let input: T::Input = decode(input)?;
        // A dry run of a tool without a preview never reaches its plan (the executor refused
        // it); should one, it is refused here rather than committed.
        let preview = match (dry_run, self.preview) {
            (true, None) => {
                return Err(Error::invalid(
                    DRY_RUN_FIELD,
                    msg!("tools-no-dry-run", tool = self.tool.definition().name),
                ));
            }
            (true, Some(preview)) => Some(preview),
            (false, _) => None,
        };
        let tool = &self.tool;
        let plan = site
            .acting(
                planner,
                Box::pin(async move { tool.plan(&site.reads(planner, Admitted(())), input).await }),
            )
            .await?;
        let output = match preview {
            Some(dry_run) => {
                site.acting(planner, (dry_run.rehearse)(tool, site, planner, &plan))
                    .await?;
                (dry_run.preview)(tool, &plan)
            }
            None => {
                site.acting(
                    committer,
                    Box::pin(async move {
                        tool.commit(&site.writes(committer, Admitted(())), plan)
                            .await
                    }),
                )
                .await?
            }
        };
        let text = self.tool.text(&output);
        let output = serde_json::to_value(&output).map_err(Error::internal)?;
        Ok(Ran { output, text })
    }

    fn check_input(&self, input: Value) -> Result<()> {
        decode::<T::Input>(input).map(drop)
    }

    async fn propose_value(
        &self,
        site: &C,
        planner: &I,
        input: Value,
        purpose: Purpose,
    ) -> Result<Proposal> {
        self.proposed(site, planner, input, purpose)
            .await
            .map(|(_, proposal)| proposal)
    }

    async fn describe_value(
        &self,
        site: &C,
        planner: &I,
        input: Value,
    ) -> Result<(Proposal, Description)> {
        let (plan, proposal) = self
            .proposed(site, planner, input, Purpose::Approval)
            .await?;
        let Some(dry_run) = self.preview else {
            return Err(cannot_be_asked_for(self.tool.definition().name));
        };
        let description = site
            .acting(
                planner,
                (dry_run.describe)(&self.tool, site, planner, &plan),
            )
            .await?;
        Ok((proposal, description))
    }

    async fn run_approved_value(
        &self,
        site: &C,
        planner: &I,
        committer: &I,
        input: Value,
        approved: &Proposal,
        purpose: Purpose,
    ) -> Result<Approved> {
        let (plan, now) = self.proposed(site, planner, input, purpose).await?;
        if !now.same_as(approved) {
            return Ok(Approved::Changed(now));
        }
        let tool = &self.tool;
        let output = site
            .acting(
                committer,
                Box::pin(async move {
                    tool.commit(&site.writes(committer, Admitted(())), plan)
                        .await
                }),
            )
            .await?;
        let text = tool.text(&output);
        let output = serde_json::to_value(&output).map_err(Error::internal)?;
        Ok(Approved::Ran(Ran { output, text }))
    }

    #[cfg(any(test, feature = "testing"))]
    async fn plan_value(&self, site: &C, planner: &I, input: Value) -> Result<()> {
        let input: T::Input = decode(input)?;
        let tool = &self.tool;
        site.acting(
            planner,
            Box::pin(async move { tool.plan(&site.reads(planner, Admitted(())), input).await }),
        )
        .await
        .map(drop)
    }
}

/// Every tool, and the one executor ([`run`](Self::run)).
pub struct Registry<C: Site<I>, I: Invoker> {
    tools: BTreeMap<&'static str, Arc<dyn Erased<C, I>>>,
}

impl<C: Site<I>, I: Invoker> std::fmt::Debug for Registry<C, I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("tools", &self.tools.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl<C: Site<I>, I: Invoker> Default for Registry<C, I> {
    fn default() -> Self {
        Self {
            tools: BTreeMap::new(),
        }
    }
}

/// Whether `name` is `area.verb` (lower-case letters and `_`).
pub fn valid_name(name: &str) -> bool {
    let word = |word: &str| {
        !word.is_empty()
            && word.starts_with(|c: char| c.is_ascii_lowercase())
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '_')
    };
    matches!(name.split_once('.'), Some((area, verb)) if word(area) && word(verb))
}

/// What is wrong with `described`, if anything: the checks [`Registry::with`] makes.
fn problems(described: &Described) -> Vec<String> {
    let definition = described.definition;
    let mut problems = Vec::new();
    if !valid_name(definition.name) {
        problems.push("its name is not `area.verb`".to_owned());
    }
    if definition.permissions.is_empty() {
        problems.push("it declares no permission".to_owned());
    }
    match (definition.effect, definition.audit, definition.revisions) {
        (Effect::Read, Some(_), _) => {
            problems.push("it reads only but declares an audit action".to_owned());
        }
        (Effect::Read, None, true) => {
            problems.push("it reads only but declares that it saves revisions".to_owned());
        }
        (Effect::Write | Effect::Destructive, None, false) => {
            problems.push(
                "it changes the site but declares no audit action and no revision".to_owned(),
            );
        }
        _ => {}
    }
    if definition.effect == Effect::Read && definition.authority {
        problems.push("it reads only but declares that it changes authority".to_owned());
    }
    if definition.cli.command.is_empty() {
        problems.push("it has no command words".to_owned());
    }
    for (schema, what) in [(&described.input, "input"), (&described.output, "output")] {
        if schema["type"] != "object" {
            problems.push(format!("its {what} is not an object"));
        }
    }
    for (front, reason) in definition.not_on {
        if reason.trim().is_empty() {
            problems.push(format!(
                "it is not on the {} front, with no reason",
                front.as_str()
            ));
        }
    }
    problems
}

fn check_dry_run(described: &Described, flags: Flags) -> Result<()> {
    if flags.dry_run && !described.dry_run {
        return Err(Error::invalid(
            DRY_RUN_FIELD,
            msg!("tools-no-dry-run", tool = described.definition.name),
        ));
    }
    Ok(())
}

fn check_confirmed(definition: &Definition, flags: Flags) -> Result<()> {
    if definition.effect == Effect::Destructive && !flags.dry_run && !flags.confirmed {
        return Err(Error::invalid(
            CONFIRM_FIELD,
            msg!("tools-confirm", tool = definition.name),
        ));
    }
    Ok(())
}

/// What [`Registry::run`] checks of `flags` alone, for a front that has something to do before
/// the call (the command line, which builds the application): a dry run the tool does not offer,
/// and a destructive tool that was not confirmed, are refused as the call would refuse them.
pub fn check_flags(described: &Described, flags: Flags) -> Result<()> {
    check_dry_run(described, flags)?;
    check_confirmed(described.definition, flags)
}

/// **The one decision** whether `invoker` may make this call of `described` with `flags`
/// (checks 1–6 of the crate documentation): what [`Registry::run`] enforces and what
/// [`Registry::callable`] reports, so the two cannot disagree. A dry run is held to the same
/// front, permission, presence and step-up as the real call; only the confirmation is not
/// asked of it.
fn admit<I: Invoker>(described: &Described, invoker: &I, flags: Flags) -> Result<()> {
    let definition = described.definition;
    let name = definition.name;
    if !definition.on(invoker.front()) {
        return Err(Error::not_found(format!("tool `{name}`")));
    }
    check_permissions(definition, invoker)?;
    check_dry_run(described, flags)?;
    if needs_approval(definition) && !invoker.person_present() {
        return Err(Error::access_denied(format!(
            "the tool `{name}`: {TOKEN_NEEDS_APPROVAL}"
        )));
    }
    check_confirmed(definition, flags)?;
    if definition.authority {
        invoker.may_change_authority()?;
    }
    Ok(())
}

fn check_permissions<I: Invoker>(definition: &Definition, invoker: &I) -> Result<()> {
    match definition
        .permissions
        .iter()
        .find(|permission| !invoker.holds(permission))
    {
        None => Ok(()),
        Some(missing) => Err(Error::access_denied(format!(
            "the tool `{}` needs the permission `{missing}`",
            definition.name
        ))),
    }
}

/// Whether `invoker` may ask a person to make this call ([`Registry::propose`]): what [`admit`]
/// asks but for the person, the confirmation and the agent front's rule, which are what is being
/// asked for. Never for a tool that changes authority, takes a secret, offers no dry run, or is
/// kept off the front for a reason of its own.
fn admit_asking<I: Invoker>(described: &Described, invoker: &I) -> Result<()> {
    let definition = described.definition;
    let kept_off = definition
        .not_on
        .iter()
        .any(|(front, _)| *front == invoker.front());
    if definition.authority || definition.cli.secret.is_some() || !described.dry_run || kept_off {
        return Err(cannot_be_asked_for(definition.name));
    }
    check_permissions(definition, invoker)
}

/// Whether a call of `described` may be a step of a drafted plan ([`Registry::draft`]): not one
/// that changes authority or takes a secret, and one that destroys something only when its tool says
/// so ([`Preview::destroys_as_a_step`]).
fn admit_draft(described: &Described) -> Result<()> {
    let definition = described.definition;
    let destroys = definition.effect == Effect::Destructive && !described.destroys_as_a_step;
    if destroys || definition.authority || definition.cli.secret.is_some() {
        return Err(Error::access_denied(format!(
            "the tool `{}` cannot be a step of a plan",
            definition.name
        )));
    }
    Ok(())
}

/// Whether `definition` destroys something or changes authority: what only a person may
/// approve (the agent front's rule and the token's, [`Definition::off`] and [`admit`]).
pub fn needs_approval(definition: &Definition) -> bool {
    definition.authority || definition.effect == Effect::Destructive
}

/// What [`Registry::callable`] asks: a confirmed real call.
const CONFIRMED: Flags = Flags {
    confirmed: true,
    dry_run: false,
};

impl<C: Site<I>, I: Invoker> Registry<C, I> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `tool`, which offers no dry run: refused if its name is taken or its definition is
    /// incomplete.
    pub fn with<T: Tool<C, I>>(self, tool: T) -> Result<Self> {
        self.add(Holder {
            tool,
            preview: None,
            types: PhantomData,
        })
    }

    /// Add `tool`, whose dry run is its plan, previewed.
    pub fn with_preview<T: Preview<C, I>>(self, tool: T) -> Result<Self> {
        let destroys_as_a_step = tool.destroys_as_a_step();
        self.add(Holder {
            tool,
            preview: Some(DryRun {
                describe: describe::<C, I, T>,
                rehearse: rehearse::<C, I, T>,
                preview: <T as Preview<C, I>>::preview,
                basis: basis::<C, I, T>,
                destroys_as_a_step,
            }),
            types: PhantomData,
        })
    }

    fn add<T: Tool<C, I>>(mut self, holder: Holder<C, I, T>) -> Result<Self> {
        let described = Erased::<C, I>::described(&holder);
        let name = described.definition.name;
        let problems = problems(&described);
        if !problems.is_empty() {
            return Err(Error::config(format!(
                "tool `{name}`: {}",
                problems.join("; ")
            )));
        }
        if self.tools.contains_key(name) {
            return Err(Error::config(format!("tool `{name}` is declared twice")));
        }
        self.tools.insert(name, Arc::new(holder));
        Ok(self)
    }

    /// Every tool, by name.
    pub fn described(&self) -> Vec<Described> {
        self.tools.values().map(|tool| tool.described()).collect()
    }

    /// One tool.
    pub fn get(&self, name: &str) -> Option<Described> {
        self.tools.get(name).map(|tool| tool.described())
    }

    /// Whether `invoker` could call `described` now, once confirmed: the executor's own
    /// decision ([`admit`]), so what the web API's list says and what the agent interface
    /// offers is exactly what [`run`](Self::run) allows.
    pub fn callable(described: &Described, invoker: &I) -> bool {
        admit(described, invoker, CONFIRMED).is_ok()
    }

    /// **The one executor**: run tool `name` for `invoker` with `input` (see the crate
    /// documentation for the checks, in order).
    pub async fn run(
        &self,
        site: &C,
        invoker: &I,
        name: &str,
        input: Value,
        flags: Flags,
    ) -> Result<Ran> {
        let tool = self
            .tools
            .get(name)
            .ok_or_else(|| Error::not_found(format!("tool `{name}`")))?;
        let described = tool.described();
        admit(&described, invoker, flags)?;
        // One call, one witness: both halves are made from what the site prepared for it.
        let prepared = site
            .prepare(invoker, described.definition, flags.dry_run)
            .await?;
        let call = prepared.as_ref().unwrap_or(invoker);
        let planner = call.planning(described.definition);
        let committer = call.bound(described.definition);
        tool.run_value(site, &planner, &committer, input, flags.dry_run)
            .await
    }

    fn tool(&self, name: &str) -> Result<&Arc<dyn Erased<C, I>>> {
        self.tools
            .get(name)
            .ok_or_else(|| Error::not_found(format!("tool `{name}`")))
    }

    /// What tool `name` would do with `input` if `invoker` could call it: its plan as `invoker`,
    /// held to its permissions and unable to write, rehearsed and previewed, for a person to
    /// approve ([`run_approved`](Self::run_approved)). Nothing is run and nothing may be:
    /// that `invoker` may ask is no admission to the call.
    pub async fn propose(
        &self,
        site: &C,
        invoker: &I,
        name: &str,
        input: Value,
    ) -> Result<Proposal> {
        let tool = self.tool(name)?;
        let described = tool.described();
        admit_asking(&described, invoker)?;
        let planner = invoker.planning(described.definition);
        tool.propose_value(site, &planner, input, Purpose::Approval)
            .await
    }

    /// [`propose`](Self::propose), with the site's description of that very plan as `invoker`
    /// may see it: what a person decides by.
    pub async fn describe(
        &self,
        site: &C,
        invoker: &I,
        name: &str,
        input: Value,
    ) -> Result<(Proposal, Description)> {
        let tool = self.tool(name)?;
        let described = tool.described();
        admit_asking(&described, invoker)?;
        let planner = invoker.planning(described.definition);
        tool.describe_value(site, &planner, input).await
    }

    /// Run tool `name` for `invoker`, who confirmed `approved`, with `input`: every check of
    /// [`run`](Self::run) — a person present among them, so whoever asked for the call cannot
    /// make it here either — and the commit only if the plan made now is still the approved one.
    pub async fn run_approved(
        &self,
        site: &C,
        invoker: &I,
        name: &str,
        input: Value,
        approved: &Proposal,
    ) -> Result<Approved> {
        let tool = self.tool(name)?;
        let described = tool.described();
        admit(&described, invoker, CONFIRMED)?;
        admit_asking(&described, invoker)?;
        let prepared = site.prepare(invoker, described.definition, false).await?;
        let call = prepared.as_ref().unwrap_or(invoker);
        let planner = call.planning(described.definition);
        let committer = call.bound(described.definition);
        tool.run_approved_value(
            site,
            &planner,
            &committer,
            input,
            approved,
            Purpose::Approval,
        )
        .await
    }

    /// Whether `input` is an input of tool `name` by its form alone (the error says what is
    /// wrong in words of the input and the schema: nothing of the site is read).
    pub fn check_input(&self, name: &str, input: Value) -> Result<()> {
        self.tool(name)?.check_input(input)
    }

    /// What tool `name` would do with `input` for `invoker`, as a step of a plan that `invoker`
    /// reads and carries out themselves later ([`run_drafted`](Self::run_drafted)): its dry run,
    /// with every check of one, and what the plan stands on. Never for a tool that changes
    /// authority or takes a secret, nor for one that destroys something and does not say that it
    /// may be a step.
    pub async fn draft(&self, site: &C, invoker: &I, name: &str, input: Value) -> Result<Proposal> {
        let tool = self.tool(name)?;
        let described = tool.described();
        let flags = Flags {
            confirmed: false,
            dry_run: true,
        };
        admit(&described, invoker, flags)?;
        admit_draft(&described)?;
        let prepared = site.prepare(invoker, described.definition, true).await?;
        let planner = prepared
            .as_ref()
            .unwrap_or(invoker)
            .planning(described.definition);
        tool.propose_value(site, &planner, input, Purpose::Draft)
            .await
    }

    /// Run a drafted step: tool `name` for `invoker` with `input`, through every check of
    /// [`run`](Self::run), and the commit only if the plan made now is still the one that was
    /// `shown`. `confirmed`: the person confirmed this very step; one that destroys something is
    /// refused without it.
    pub async fn run_drafted(
        &self,
        site: &C,
        invoker: &I,
        name: &str,
        input: Value,
        shown: &Proposal,
        confirmed: bool,
    ) -> Result<Approved> {
        let tool = self.tool(name)?;
        let described = tool.described();
        let flags = Flags {
            confirmed,
            dry_run: false,
        };
        admit(&described, invoker, flags)?;
        admit_draft(&described)?;
        let prepared = site.prepare(invoker, described.definition, false).await?;
        let call = prepared.as_ref().unwrap_or(invoker);
        let planner = call.planning(described.definition);
        let committer = call.bound(described.definition);
        tool.run_approved_value(site, &planner, &committer, input, shown, Purpose::Draft)
            .await
    }

    /// Tool `name`'s plan alone, as `invoker` bound to it for planning, after the executor's
    /// decision for a confirmed call (`testing` feature only): the test that every tool's plan
    /// changes nothing.
    #[cfg(any(test, feature = "testing"))]
    pub async fn plan_only(&self, site: &C, invoker: &I, name: &str, input: Value) -> Result<()> {
        let tool = self
            .tools
            .get(name)
            .ok_or_else(|| Error::not_found(format!("tool `{name}`")))?;
        let described = tool.described();
        admit(&described, invoker, CONFIRMED)?;
        let prepared = site.prepare(invoker, described.definition, true).await?;
        let planner = prepared
            .as_ref()
            .unwrap_or(invoker)
            .planning(described.definition);
        tool.plan_value(site, &planner, input).await
    }
}

/// The command line's exit status for each outcome (stable: scripts may rely on them).
pub mod exit {
    pub const SUCCESS: u8 = 0;
    /// Anything else that failed (storage, the server, a plugin).
    pub const FAILURE: u8 = 1;
    /// The arguments did not parse.
    pub const USAGE: u8 = 2;
    pub const NOT_FOUND: u8 = 3;
    /// Not allowed: a permission, a token's scope.
    pub const DENIED: u8 = 4;
    /// The input was refused; so is a change of authority without the step-up (a refusal
    /// keyed `step_up`, which the command-line operator never meets).
    pub const INVALID: u8 = 5;
    /// It conflicts with the site's state.
    pub const CONFLICT: u8 = 6;
    /// A destructive tool was not confirmed.
    pub const UNCONFIRMED: u8 = 7;
}

/// The exit status of a tool command that failed with `error`.
pub fn exit_code(error: &Error) -> u8 {
    match error {
        Error::NotFound(_) => exit::NOT_FOUND,
        Error::Unauthenticated | Error::AccessDenied(_) => exit::DENIED,
        Error::Validation(errors) if !errors.get(CONFIRM_FIELD).is_empty() => exit::UNCONFIRMED,
        Error::Validation(_) => exit::INVALID,
        Error::Conflict(_) => exit::CONFLICT,
        Error::RateLimited { .. }
        | Error::Config(_)
        | Error::Plugin(_)
        | Error::Storage(_)
        | Error::Internal(_) => exit::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Clone)]
    struct Who {
        front: Front,
        permissions: Vec<&'static str>,
        stepped_up: bool,
        /// It holds an API token (no person is present).
        token: bool,
        /// The definition the executor bound this invoker to, if it did.
        bound_to: Option<&'static str>,
        /// The executor bound it to reading only (a plan).
        reading: bool,
        /// The site prepared it for one call ([`Site::prepare`]).
        witnessed: bool,
    }

    impl Invoker for Who {
        fn front(&self) -> Front {
            self.front
        }
        fn holds(&self, permission: &str) -> bool {
            self.permissions.contains(&permission)
        }
        fn person_present(&self) -> bool {
            !self.token
        }
        fn may_change_authority(&self) -> Result<()> {
            if self.stepped_up {
                Ok(())
            } else {
                Err(Error::invalid("step_up", "confirm it is you"))
            }
        }
        fn bound(&self, definition: &'static Definition) -> Self {
            Self {
                bound_to: Some(definition.name),
                ..self.clone()
            }
        }
        fn planning(&self, definition: &'static Definition) -> Self {
            Self {
                reading: true,
                ..self.bound(definition)
            }
        }
    }

    #[derive(Default)]
    struct Log {
        /// What was planned and committed, and as which bound invoker.
        log: Mutex<Vec<String>>,
        /// It prepares each call's invoker as a witnessed one, counting the calls.
        witnesses: Option<std::sync::atomic::AtomicUsize>,
    }

    /// What a body is handed: the log, and the invoker it acts as.
    struct Seen<'a> {
        log: &'a Log,
        who: &'a Who,
    }

    impl Seen<'_> {
        /// Notes the half, the invoker its handle acts as, and — if it runs in one — the scope
        /// the site put it in: the two must agree.
        fn note(&self, half: &str, what: &str) {
            let reading = if self.who.reading { ", reading" } else { "" };
            let witnessed = if self.who.witnessed {
                ", witnessed"
            } else {
                ""
            };
            let handle = format!("{:?}{reading}", self.who.bound_to);
            let what = format!("{what}{witnessed}");
            let scope = ACTING.try_with(Clone::clone).unwrap_or_default();
            let scoped = if scope == handle {
                ""
            } else {
                ", outside its scope"
            };
            self.log
                .log
                .lock()
                .expect("lock")
                .push(format!("{half} {what} as {handle}{scoped}"));
        }
    }

    impl Site<Who> for Log {
        type Reads<'a> = Seen<'a>;
        type Writes<'a> = Seen<'a>;

        fn reads<'a>(&'a self, who: &'a Who, _: Admitted) -> Seen<'a> {
            Seen { log: self, who }
        }

        fn writes<'a>(&'a self, who: &'a Who, _: Admitted) -> Seen<'a> {
            Seen { log: self, who }
        }

        fn prepare<'a>(
            &'a self,
            who: &'a Who,
            _: &'static Definition,
            _: bool,
        ) -> Half<'a, Result<Option<Who>>> {
            Box::pin(async move {
                Ok(self.witnesses.as_ref().map(|count| {
                    count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Who {
                        witnessed: true,
                        ..who.clone()
                    }
                }))
            })
        }

        /// Runs each half in a scope naming the invoker it was handed, as the kernel runs it in
        /// a scope of the bound actor.
        fn acting<'a, T: Send + 'a>(&'a self, who: &'a Who, half: Half<'a, T>) -> Half<'a, T> {
            let reading = if who.reading { ", reading" } else { "" };
            Box::pin(ACTING.scope(format!("{:?}{reading}", who.bound_to), half))
        }
    }

    tokio::task_local! {
        /// Whom the half running now was scoped to ([`Site::acting`]).
        static ACTING: String;
    }

    #[derive(Debug, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Named {
        name: String,
    }

    #[derive(Debug, Serialize, JsonSchema)]
    struct Done {
        done: bool,
    }

    /// A tool of `definition` that notes its plan and commit; a preview says it is not done.
    struct Fake(&'static Definition);

    #[async_trait]
    impl Tool<Log, Who> for Fake {
        type Input = Named;
        type Output = Done;
        type Plan = String;

        fn definition(&self) -> &'static Definition {
            self.0
        }

        async fn plan(&self, site: &Seen<'_>, input: Named) -> Result<String> {
            site.note("plan", &input.name);
            Ok(input.name)
        }

        async fn commit(&self, site: &Seen<'_>, plan: String) -> Result<Done> {
            site.note("commit", &plan);
            Ok(Done { done: true })
        }

        fn text(&self, output: &Done) -> Vec<String> {
            vec![format!("done: {}", output.done)]
        }
    }

    #[async_trait]
    impl Preview<Log, Who> for Fake {
        fn preview(&self, _: &String) -> Done {
            Done { done: false }
        }

        /// Refuses what only the commit could find out.
        async fn rehearse(&self, site: &Seen<'_>, plan: &String) -> Result<()> {
            if plan == "late" {
                site.note("rehearse", plan);
                return Err(Error::conflict("found out late"));
            }
            Ok(())
        }

        /// The one that changes authority says so too: it is no step for that.
        fn destroys_as_a_step(&self) -> bool {
            [WIPE.name, CLEAR.name].contains(&self.0.name)
        }

        fn basis(&self, plan: &String) -> Option<String> {
            // What the tests change between the asking and the approval.
            (plan != "baseless").then(|| format!("basis of {plan}"))
        }
    }

    const WIPE: Definition = Definition {
        name: "thing.wipe",
        summary: "Wipe a thing.",
        permissions: &["thing.administer"],
        authority: true,
        effect: Effect::Destructive,
        idempotent: true,
        audit: Some("thing.wipe"),
        revisions: false,
        stability: Stability::Experimental,
        cli: CliShape::words(&["thing", "wipe"]),
        not_on: &[],
    };

    /// Destructive, but not a change of authority (AD4's case).
    const PRUNE: Definition = Definition {
        name: "thing.prune",
        summary: "Prune things.",
        authority: false,
        cli: CliShape::words(&["thing", "prune"]),
        ..WIPE
    };

    /// Destructive, no change of authority, with a dry run: what a token may ask for.
    const TRIM: Definition = Definition {
        name: "thing.trim",
        cli: CliShape::words(&["thing", "trim"]),
        ..PRUNE
    };

    /// Destructive, and says that it may be a step of a plan.
    const CLEAR: Definition = Definition {
        name: "thing.clear",
        cli: CliShape::words(&["thing", "clear"]),
        ..PRUNE
    };

    /// A write that the command line does not offer.
    const NOTE: Definition = Definition {
        name: "thing.note",
        summary: "Note a thing.",
        authority: false,
        effect: Effect::Write,
        cli: CliShape::words(&["thing", "note"]),
        not_on: &[(Front::Cli, "only for scripts")],
        ..WIPE
    };

    fn registry() -> Registry<Log, Who> {
        Registry::new()
            .with_preview(Fake(&WIPE))
            .and_then(|r| r.with(Fake(&PRUNE)))
            .and_then(|r| r.with_preview(Fake(&TRIM)))
            .and_then(|r| r.with_preview(Fake(&NOTE)))
            .and_then(|r| r.with_preview(Fake(&CLEAR)))
            .expect("valid")
    }

    fn who(front: Front, permissions: &[&'static str], stepped_up: bool) -> Who {
        Who {
            front,
            permissions: permissions.to_vec(),
            stepped_up,
            token: false,
            bound_to: None,
            reading: false,
            witnessed: false,
        }
    }

    /// An API token's holder on `front`: no person is present.
    fn token(front: Front, permissions: &[&'static str]) -> Who {
        Who {
            token: true,
            ..who(front, permissions, false)
        }
    }

    fn api(permissions: &[&'static str], stepped_up: bool) -> Who {
        who(Front::Api, permissions, stepped_up)
    }

    async fn call(who: &Who, name: &str, input: Value, flags: Flags) -> (Result<Ran>, Vec<String>) {
        let site = Log::default();
        let ran = registry().run(&site, who, name, input, flags).await;
        let log = site.log.lock().expect("lock").clone();
        (ran, log)
    }

    fn field(error: &Error) -> Vec<String> {
        match error {
            Error::Validation(errors) => errors.iter().map(|(field, _)| field.to_owned()).collect(),
            other => panic!("not a validation error: {other}"),
        }
    }

    const CONFIRM: Flags = Flags {
        confirmed: true,
        dry_run: false,
    };
    const DRY: Flags = Flags {
        confirmed: false,
        dry_run: true,
    };

    fn input() -> Value {
        serde_json::json!({ "name": "a" })
    }

    /// What a token asks for is planned and rehearsed, never committed, and only for a tool that
    /// a person's approval is all it lacks.
    #[tokio::test]
    async fn a_token_proposes_and_commits_nothing() {
        let asker = token(Front::Agent, &["thing.administer"]);
        let site = Log::default();
        let made = registry()
            .propose(&site, &asker, "thing.trim", input())
            .await
            .expect("proposed");
        assert_eq!(made.basis, "basis of a");
        let log = site.log.lock().expect("lock").clone();
        assert!(!log.iter().any(|line| line.contains("commit")), "{log:?}");
        for (name, input) in [
            // Changes authority; offers no dry run; stands on nothing.
            ("thing.wipe", input()),
            ("thing.prune", input()),
            ("thing.trim", serde_json::json!({ "name": "baseless" })),
        ] {
            let refused = registry().propose(&site, &asker, name, input).await;
            assert!(
                matches!(refused, Err(Error::AccessDenied(_))),
                "{name}: {refused:?}"
            );
        }
        let unheld = token(Front::Agent, &[]);
        let refused = registry()
            .propose(&site, &unheld, "thing.trim", input())
            .await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{refused:?}"
        );
    }

    /// Each reason not to take a request stands on its own, whatever else would refuse it later.
    #[test]
    fn a_secret_a_missing_dry_run_and_a_closed_front_each_refuse_the_asking() {
        const SECRET: Definition = Definition {
            cli: CliShape {
                secret: Some(("name", "The name.")),
                ..CliShape::words(&["thing", "trim"])
            },
            ..TRIM
        };
        let asking = |definition: &'static Definition, dry_run, front| {
            let described = Described {
                definition,
                dry_run,
                destroys_as_a_step: false,
                input: Value::Null,
                output: Value::Null,
            };
            admit_asking(&described, &token(front, &["thing.administer"]))
        };
        assert!(asking(&TRIM, true, Front::Api).is_ok());
        assert!(asking(&SECRET, true, Front::Api).is_err(), "a secret");
        assert!(asking(&TRIM, false, Front::Api).is_err(), "no dry run");
        assert!(asking(&NOTE, true, Front::Api).is_ok());
        assert!(asking(&NOTE, true, Front::Cli).is_err(), "a closed front");
    }

    /// An approved call runs for a person, and only as the plan that was approved.
    #[tokio::test]
    async fn an_approved_call_runs_for_a_person_and_only_as_approved() {
        let held = ["thing.administer"];
        let person = api(&held, false);
        let site = Log::default();
        let approved = registry()
            .propose(&site, &person, "thing.trim", input())
            .await
            .expect("proposed");
        let asker = token(Front::Api, &held);
        let refused = registry()
            .run_approved(&site, &asker, "thing.trim", input(), &approved)
            .await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{refused:?}"
        );
        let other = Proposal {
            basis: "something else".to_owned(),
            ..approved.clone()
        };
        let changed = registry()
            .run_approved(&site, &person, "thing.trim", input(), &other)
            .await
            .expect("compared");
        assert!(matches!(changed, Approved::Changed(_)), "{changed:?}");
        let log = site.log.lock().expect("lock").clone();
        assert!(!log.iter().any(|line| line.contains("commit")), "{log:?}");
        let ran = registry()
            .run_approved(&site, &person, "thing.trim", input(), &approved)
            .await
            .expect("ran");
        assert!(matches!(ran, Approved::Ran(_)), "{ran:?}");
    }

    /// A step of a plan: drafted as a dry run, never for what destroys something, changes
    /// authority or takes a secret, whoever asks and whatever they confirmed elsewhere; run only
    /// as it was shown, and only for whom the call itself would run.
    #[tokio::test]
    async fn a_drafted_step_is_a_dry_run_and_runs_only_as_shown() {
        let held = ["thing.administer"];
        let person = api(&held, true);
        let site = Log::default();
        for name in ["thing.wipe", "thing.prune", "thing.trim"] {
            let drafted = registry().draft(&site, &person, name, input()).await;
            assert!(drafted.is_err(), "{name}: {drafted:?}");
            let any = Proposal {
                output: Value::Null,
                text: vec![],
                basis: String::new(),
            };
            let ran = registry()
                .run_drafted(&site, &person, name, input(), &any, true)
                .await;
            assert!(ran.is_err(), "{name}: {ran:?}");
        }
        assert!(site.log.lock().expect("lock").is_empty());
        let shown = registry()
            .draft(&site, &person, "thing.note", input())
            .await
            .expect("drafted");
        assert_eq!(shown.output["done"], false);
        // What no token may ask for (it stands on nothing) can still be a step.
        let baseless = serde_json::json!({ "name": "baseless" });
        let drafted = registry()
            .draft(&site, &person, "thing.note", baseless)
            .await;
        assert_eq!(drafted.expect("drafted").basis, "");
        let refused = registry()
            .draft(&site, &api(&[], true), "thing.note", input())
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))));

        let other = Proposal {
            basis: "something else".to_owned(),
            ..shown.clone()
        };
        let changed = registry()
            .run_drafted(&site, &person, "thing.note", input(), &other, false)
            .await
            .expect("compared");
        assert!(matches!(changed, Approved::Changed(_)), "{changed:?}");
        let log = site.log.lock().expect("lock").clone();
        assert!(!log.iter().any(|line| line.contains("commit")), "{log:?}");
        let refused = registry()
            .run_drafted(&site, &api(&[], true), "thing.note", input(), &shown, false)
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))));
        let ran = registry()
            .run_drafted(&site, &person, "thing.note", input(), &shown, false)
            .await
            .expect("ran");
        assert!(matches!(ran, Approved::Ran(_)), "{ran:?}");
        // An input is checked by its form alone.
        assert!(registry().check_input("thing.note", input()).is_ok());
        assert!(registry().check_input("thing.note", Value::Null).is_err());
        assert!(registry().check_input("thing.gone", input()).is_err());
    }

    /// A step that destroys something runs only when the person confirmed that very step.
    #[tokio::test]
    async fn a_step_that_destroys_something_runs_only_confirmed() {
        let person = api(&["thing.administer"], false);
        let site = Log::default();
        let drafted = registry()
            .draft(&site, &person, CLEAR.name, input())
            .await
            .expect("it says that it may be a step");
        let refused = registry()
            .run_drafted(&site, &person, CLEAR.name, input(), &drafted, false)
            .await
            .expect_err("unconfirmed");
        assert_eq!(field(&refused), [CONFIRM_FIELD]);
        let log = site.log.lock().expect("lock").clone();
        assert!(!log.iter().any(|line| line.contains("commit")), "{log:?}");
        let ran = registry()
            .run_drafted(&site, &person, CLEAR.name, input(), &drafted, true)
            .await
            .expect("ran");
        assert!(matches!(ran, Approved::Ran(_)), "{ran:?}");
    }

    #[tokio::test]
    async fn the_executor_checks_in_order_and_runs_only_when_every_check_passes() {
        // No permission: refused before anything else, whatever the input.
        let (ran, log) = call(
            &api(&[], true),
            "thing.wipe",
            serde_json::json!(42),
            CONFIRM,
        )
        .await;
        assert!(matches!(ran, Err(Error::AccessDenied(_))));
        assert!(log.is_empty());
        // Not confirmed.
        let held = ["thing.administer"];
        let (ran, log) = call(&api(&held, true), "thing.wipe", input(), Flags::default()).await;
        assert_eq!(field(&ran.expect_err("unconfirmed")), [CONFIRM_FIELD]);
        assert!(log.is_empty());
        // No step-up.
        let (ran, log) = call(&api(&held, false), "thing.wipe", input(), CONFIRM).await;
        assert_eq!(field(&ran.expect_err("no step-up")), ["step_up"]);
        assert!(log.is_empty());
        // A bad input.
        let (ran, log) = call(
            &api(&held, true),
            "thing.wipe",
            serde_json::json!({ "name": "a", "more": 1 }),
            CONFIRM,
        )
        .await;
        assert_eq!(field(&ran.expect_err("bad input")), [INPUT_FIELD]);
        assert!(log.is_empty());
        // Everything passes: the plan as the invoker bound to the tool and to reading, then its
        // commit as the invoker bound to the tool.
        let (ran, log) = call(&api(&held, true), "thing.wipe", input(), CONFIRM).await;
        let ran = ran.expect("ran");
        assert_eq!(ran.output["done"], true);
        assert_eq!(ran.text, ["done: true"]);
        assert_eq!(
            log,
            [
                "plan a as Some(\"thing.wipe\"), reading",
                "commit a as Some(\"thing.wipe\")"
            ]
        );
    }

    /// Forty-first review AH5: the site prepares each admitted call once, and both halves of the
    /// call — the plan and the commit — are made from what it prepared; a call refused before
    /// that is not prepared at all.
    #[tokio::test]
    async fn both_halves_of_a_call_are_made_from_one_preparation() {
        let site = Log {
            witnesses: Some(std::sync::atomic::AtomicUsize::new(0)),
            ..Log::default()
        };
        let held = ["thing.administer"];
        let count = |site: &Log| {
            site.witnesses
                .as_ref()
                .map(|count| count.load(std::sync::atomic::Ordering::SeqCst))
        };
        let refused = registry()
            .run(&site, &api(&[], true), "thing.wipe", input(), CONFIRM)
            .await;
        assert!(matches!(refused, Err(Error::AccessDenied(_))));
        assert_eq!(count(&site), Some(0), "a refused call is not prepared");
        registry()
            .run(&site, &api(&held, true), "thing.wipe", input(), CONFIRM)
            .await
            .expect("ran");
        assert_eq!(count(&site), Some(1), "prepared once for both halves");
        assert_eq!(
            *site.log.lock().expect("lock"),
            [
                "plan a, witnessed as Some(\"thing.wipe\"), reading",
                "commit a, witnessed as Some(\"thing.wipe\")"
            ]
        );
    }

    /// Thirty-seventh review AD1/AD3: a dry run is held to the same decision as the real call
    /// (the permission and the step-up), needs no confirmation, and is the plan previewed —
    /// never committed.
    #[tokio::test]
    async fn a_dry_run_is_held_to_the_same_decision_and_never_commits() {
        let held = ["thing.administer"];
        let (ran, log) = call(&api(&[], true), "thing.wipe", input(), DRY).await;
        assert!(matches!(ran, Err(Error::AccessDenied(_))));
        assert!(log.is_empty());
        let (ran, log) = call(&api(&held, false), "thing.wipe", input(), DRY).await;
        assert_eq!(
            field(&ran.expect_err("a dry run of an authority tool needs the step-up")),
            ["step_up"]
        );
        assert!(log.is_empty());
        let (ran, log) = call(&api(&held, true), "thing.wipe", input(), DRY).await;
        assert_eq!(ran.expect("reported").output["done"], false);
        assert_eq!(
            log,
            ["plan a as Some(\"thing.wipe\"), reading"],
            "planned, not committed"
        );
        // A tool registered without a preview offers no dry run.
        let (ran, log) = call(&api(&held, true), "thing.prune", input(), DRY).await;
        assert_eq!(field(&ran.expect_err("no dry run")), [DRY_RUN_FIELD]);
        assert!(log.is_empty());
        let described = registry().described();
        let dry: Vec<(&str, bool)> = described
            .iter()
            .map(|d| (d.definition.name, d.dry_run))
            .collect();
        assert_eq!(
            dry,
            [
                ("thing.clear", true),
                ("thing.note", true),
                ("thing.prune", false),
                ("thing.trim", true),
                ("thing.wipe", true)
            ]
        );
    }

    /// A dry run makes the checks of the tool's rehearsal, as the planning invoker, and is refused
    /// by them; the call itself rehearses nothing.
    #[tokio::test]
    async fn a_dry_run_rehearses_and_the_call_does_not() {
        let who = api(&["thing.administer"], true);
        let late = || serde_json::json!({ "name": "late" });
        let (ran, log) = call(&who, "thing.wipe", late(), DRY).await;
        assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
        assert_eq!(
            log,
            [
                "plan late as Some(\"thing.wipe\"), reading",
                "rehearse late as Some(\"thing.wipe\"), reading"
            ]
        );
        let (ran, log) = call(&who, "thing.wipe", late(), CONFIRM).await;
        assert_eq!(ran.expect("ran").output["done"], true);
        assert!(
            !log.iter().any(|line| line.starts_with("rehearse")),
            "{log:?}"
        );
    }

    /// Thirty-seventh review AD4: no tool that destroys something — authority or not — nor any
    /// that changes authority is offered on the agent front, confirmed or not, as a dry run or
    /// not.
    #[tokio::test]
    async fn the_agent_front_is_offered_nothing_destructive_or_authority_changing() {
        let held = ["thing.administer"];
        let agent = who(Front::Agent, &held, true);
        for name in ["thing.prune", "thing.wipe"] {
            for flags in [CONFIRM, DRY, Flags::default()] {
                let (ran, log) = call(&agent, name, input(), flags).await;
                assert!(matches!(ran, Err(Error::NotFound(_))), "{name} {flags:?}");
                assert!(log.is_empty());
            }
            let described = registry().get(name).expect("described");
            assert!(!Registry::<Log, Who>::callable(&described, &agent));
            assert_eq!(
                described.definition.off(Front::Agent),
                Some(AGENT_NEEDS_APPROVAL)
            );
        }
        // A write that changes no authority is offered to agents.
        let (ran, _) = call(&agent, "thing.note", input(), Flags::default()).await;
        assert_eq!(ran.expect("ran").output["done"], true);
    }

    /// Thirty-eighth review AE1: the credential decides, not the route. A token is refused every
    /// tool that destroys something or changes authority on every front — confirmed, as a dry
    /// run, stepped up or not — and is not offered one; a person (a session, the command line)
    /// runs a destructive one once confirmed. A write that destroys nothing runs for a token.
    #[tokio::test]
    async fn a_token_is_refused_what_destroys_or_changes_authority_on_every_front() {
        let held = ["thing.administer"];
        for front in Front::ALL {
            let token = token(front, &held);
            for name in ["thing.prune", "thing.wipe"] {
                for flags in [CONFIRM, DRY, Flags::default()] {
                    let (ran, log) = call(&token, name, input(), flags).await;
                    match ran {
                        Err(Error::AccessDenied(_) | Error::NotFound(_)) => {}
                        // A dry run of a tool that offers none is refused for that first.
                        Err(error @ Error::Validation(_))
                            if flags == DRY && name == "thing.prune" =>
                        {
                            assert_eq!(field(&error), [DRY_RUN_FIELD]);
                        }
                        other => panic!("{front:?} {name} {flags:?}: {other:?}"),
                    }
                    assert!(log.is_empty());
                }
                let described = registry().get(name).expect("described");
                assert!(!Registry::<Log, Who>::callable(&described, &token));
            }
        }
        let (ran, _) = call(&token(Front::Api, &held), "thing.prune", input(), CONFIRM).await;
        match ran {
            Err(Error::AccessDenied(why)) => assert!(why.contains(TOKEN_NEEDS_APPROVAL), "{why}"),
            other => panic!("{other:?}"),
        }
        for person in [who(Front::Api, &held, false), who(Front::Cli, &held, false)] {
            let (ran, log) = call(&person, "thing.prune", input(), CONFIRM).await;
            assert_eq!(ran.expect("a person confirmed").output["done"], true);
            assert_eq!(log.len(), 2);
        }
        let (ran, _) = call(
            &token(Front::Api, &held),
            "thing.note",
            input(),
            Flags::default(),
        )
        .await;
        assert_eq!(ran.expect("a write").output["done"], true);
    }

    /// Front availability (`not_on`): a tool is refused, and not offered, on a front it is not
    /// on — by the executor and the list alike.
    #[tokio::test]
    async fn a_tool_is_refused_and_not_offered_on_a_front_it_is_not_on() {
        let held = ["thing.administer"];
        let cli = who(Front::Cli, &held, true);
        let (ran, log) = call(&cli, "thing.note", input(), Flags::default()).await;
        assert!(matches!(ran, Err(Error::NotFound(_))));
        assert!(log.is_empty());
        let described = registry().get("thing.note").expect("described");
        assert!(!Registry::<Log, Who>::callable(&described, &cli));
        assert!(Registry::<Log, Who>::callable(
            &described,
            &api(&held, false)
        ));
        assert_eq!(
            described.definition.off(Front::Cli),
            Some("only for scripts")
        );
    }

    /// Thirty-seventh review AD7: what the list offers is exactly what the executor runs, for
    /// every invoker and tool here.
    #[tokio::test]
    async fn the_list_and_the_executor_make_one_decision() {
        let held: &[&'static str] = &["thing.administer"];
        for front in Front::ALL {
            for permissions in [&[][..], held] {
                for (stepped_up, holds_token) in [(false, false), (true, false), (false, true)] {
                    let invoker = Who {
                        token: holds_token,
                        ..who(front, permissions, stepped_up)
                    };
                    for described in registry().described() {
                        let name = described.definition.name;
                        let callable = Registry::<Log, Who>::callable(&described, &invoker);
                        let (ran, _) = call(&invoker, name, input(), CONFIRM).await;
                        assert_eq!(callable, ran.is_ok(), "{name} {front:?} {permissions:?}");
                    }
                }
            }
        }
    }

    /// The one decision, check by check, on its own (the executor's later layers — the
    /// registered tool's own refusal of a dry run it cannot preview — cannot hide a missing one).
    #[test]
    fn the_decision_makes_each_check() {
        let get = |name: &str| registry().get(name).expect("described");
        let held = ["thing.administer"];
        let refused =
            |name: &str, who: &Who, flags: Flags| admit(&get(name), who, flags).expect_err(name);
        assert!(matches!(
            refused("thing.note", &who(Front::Cli, &held, true), CONFIRM),
            Error::NotFound(_)
        ));
        assert!(matches!(
            refused("thing.prune", &who(Front::Agent, &held, true), CONFIRM),
            Error::NotFound(_)
        ));
        assert!(matches!(
            refused("thing.prune", &token(Front::Api, &held), CONFIRM),
            Error::AccessDenied(_)
        ));
        assert!(matches!(
            refused("thing.wipe", &api(&[], true), CONFIRM),
            Error::AccessDenied(_)
        ));
        assert_eq!(
            field(&refused("thing.prune", &api(&held, true), DRY)),
            [DRY_RUN_FIELD]
        );
        assert_eq!(
            field(&refused("thing.prune", &api(&held, true), Flags::default())),
            [CONFIRM_FIELD]
        );
        assert_eq!(
            field(&refused("thing.wipe", &api(&held, false), DRY)),
            ["step_up"]
        );
        admit(&get("thing.wipe"), &api(&held, true), DRY).expect("a dry run needs no confirmation");
        admit(&get("thing.note"), &api(&held, false), Flags::default()).expect("a write");
    }

    #[tokio::test]
    async fn an_unknown_tool_is_not_found() {
        let site = Log::default();
        let ran = registry()
            .run(
                &site,
                &api(&["thing.administer"], true),
                "thing.other",
                Value::Null,
                Flags::default(),
            )
            .await;
        assert!(matches!(ran, Err(Error::NotFound(_))));
    }

    #[test]
    fn incomplete_definitions_and_duplicates_are_refused() {
        assert!(registry().with(Fake(&WIPE)).is_err(), "declared twice");
        let described = registry().get("thing.wipe").expect("described");
        assert!(problems(&described).is_empty());
        assert_eq!(described.input["type"], "object");
        assert_eq!(described.input["additionalProperties"], false);
        for (bad, why) in [
            (
                Definition {
                    name: "Thing.Wipe",
                    ..WIPE
                },
                "name",
            ),
            (
                Definition {
                    permissions: &[],
                    ..WIPE
                },
                "permission",
            ),
            (
                Definition {
                    audit: None,
                    ..WIPE
                },
                "audit",
            ),
            (
                Definition {
                    effect: Effect::Read,
                    authority: false,
                    ..WIPE
                },
                "reads only but declares an audit",
            ),
            (
                Definition {
                    effect: Effect::Read,
                    audit: None,
                    ..WIPE
                },
                "changes authority",
            ),
            (
                Definition {
                    effect: Effect::Read,
                    authority: false,
                    audit: None,
                    revisions: true,
                    ..WIPE
                },
                "saves revisions",
            ),
            (
                Definition {
                    audit: None,
                    revisions: false,
                    ..WIPE
                },
                "no audit action and no revision",
            ),
            (
                Definition {
                    not_on: &[(Front::Agent, " ")],
                    ..WIPE
                },
                "reason",
            ),
        ] {
            let leaked: &'static Definition = Box::leak(Box::new(bad));
            let found = problems(&Described {
                definition: leaked,
                ..described.clone()
            });
            assert!(found.iter().any(|p| p.contains(why)), "{why}: {found:?}");
        }
        // The other direction: a write recorded as revisions alone (a content save) is complete.
        let saves: &'static Definition = Box::leak(Box::new(Definition {
            authority: false,
            effect: Effect::Write,
            audit: None,
            revisions: true,
            ..WIPE
        }));
        assert!(
            problems(&Described {
                definition: saves,
                ..described.clone()
            })
            .is_empty()
        );
    }

    #[test]
    fn names_are_two_lower_case_words() {
        for good in ["cache.clear", "user.create", "site.status", "a_b.c_d"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in [
            "cache",
            "cache.",
            ".clear",
            "Cache.clear",
            "a.b.c",
            "a-b.c",
            "1a.b",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn every_outcome_has_its_exit_status() {
        let mut confirm = corlith_core::ValidationErrors::new();
        confirm.add(CONFIRM_FIELD, "confirm it");
        assert_eq!(exit_code(&Error::Validation(confirm)), exit::UNCONFIRMED);
        assert_eq!(exit_code(&Error::invalid("x", "y")), exit::INVALID);
        assert_eq!(exit_code(&Error::invalid("step_up", "y")), exit::INVALID);
        assert_eq!(exit_code(&Error::not_found("x")), exit::NOT_FOUND);
        assert_eq!(exit_code(&Error::access_denied("x")), exit::DENIED);
        assert_eq!(exit_code(&Error::Unauthenticated), exit::DENIED);
        assert_eq!(exit_code(&Error::conflict("x")), exit::CONFLICT);
        assert_eq!(exit_code(&Error::internal("x")), exit::FAILURE);
    }
}
