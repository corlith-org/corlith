//! Agents (ARCHITECTURE "Agents as principals"): made, listed, shown, given budgets and tokens,
//! paused, resumed and deleted; and what the data policy lets the site's model provider receive.
//! Every change is the gate's own, by the rules of the page of agents, and each has a dry run:
//! the gate makes the change and takes it back ([`Preview::rehearse`]). All of them but the two
//! pauses change authority, so none of those is open to an API token. **Pausing** only takes
//! away: whoever holds [`AGENTS_ADMINISTER`] may do it without a step-up, a person's API token
//! whose scope names it included, so that an agent gone wrong is stopped at once (seventy-second
//! review BM5). An agent pauses none, itself included: the gate refuses it.
//!
//! What the reading tools show, an agent is shown of itself alone ([`Reads::agent`]).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::settings::{DataClass, ModelUser};
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::defs::{Nothing, account_named, said};
use super::{Change, Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::governance::agents::{
    AGENTS_ADMINISTER, Agent, AgentChange, Budgets, Changed, NewAgent, NewAgentToken,
};

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with_preview(AgentCreate)?
        .with(AgentList)?
        .with(AgentShow)?
        .with_preview(AgentSetBudgets)?
        .with_preview(AgentState(&AGENT_PAUSE_TOOL, AgentChange::Pause))?
        .with_preview(AgentState(&AGENT_RESUME_TOOL, AgentChange::Resume))?
        .with_preview(AgentState(&AGENT_DELETE_TOOL, AgentChange::Delete))?
        .with_preview(EveryAgent(&AGENT_PAUSE_ALL_TOOL, true))?
        .with_preview(EveryAgent(&AGENT_RESUME_ALL_TOOL, false))?
        .with_preview(AgentCreateToken)?
        .with_preview(AgentRevokeToken)?
        .with(AgentPolicy)
}

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The agent named `name` that was not deleted.
async fn agent_named(site: &Reads<'_>, name: &str) -> Result<Agent> {
    site.agent(name)
        .await?
        .filter(|agent| agent.state() != "deleted")
        .ok_or_else(|| Error::not_found("agent"))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AgentName {
    /// The agent's name, e.g. `release-notes`.
    agent: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AgentRow {
    id: String,
    agent: String,
    /// The account answerable for it.
    owner: Option<String>,
    /// `active`, `paused` or `deleted`.
    state: String,
    calls_per_minute: i64,
    changes_per_day: i64,
    tokens_per_day: i64,
    created_at: String,
    /// Whether it was only a dry run: nothing was changed.
    dry_run: bool,
}

fn row(agent: &Agent, dry_run: bool) -> AgentRow {
    AgentRow {
        id: agent.id.to_string(),
        agent: agent.name.clone(),
        owner: agent.owner.clone(),
        state: agent.state().to_owned(),
        calls_per_minute: agent.budgets.calls_per_minute,
        changes_per_day: agent.budgets.changes_per_day,
        tokens_per_day: agent.budgets.tokens_per_day,
        created_at: time(agent.created_at),
        dry_run,
    }
}

impl AgentRow {
    fn line(&self) -> String {
        format!(
            "{} ({}), of {}: {} calls a minute, {} changes a day, {} model tokens a day",
            self.agent,
            self.state,
            self.owner.as_deref().unwrap_or("nobody"),
            self.calls_per_minute,
            self.changes_per_day,
            self.tokens_per_day,
        )
    }
}

/// The agent a change left.
fn changed(changed: Changed) -> Result<AgentRow> {
    match changed {
        Changed::Agent(agent) => Ok(row(&agent, false)),
        _ => Err(Error::internal("the change of an agent answered with none")),
    }
}

// ---------------------------------------------------------------------------------------
// agent.create, agent.set_budgets
// ---------------------------------------------------------------------------------------

const AGENT_CREATE_TOOL: Definition = Definition {
    name: "agent.create",
    summary: "Make an agent: an identity with an owner answerable for it and budgets, and no way to sign in. It can do nothing until it has a token.",
    permissions: &[AGENTS_ADMINISTER],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::AGENT_CREATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "create"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToCreate {
    /// Its name: lower-case letters, digits, `-` and `_`. It is never given to another agent.
    agent: String,
    /// The username of the account answerable for it, whose permissions bound it.
    owner: String,
    /// Requests it may make each minute (60 unless given).
    calls_per_minute: Option<i64>,
    /// Requests that change something it may make each day (200 unless given).
    changes_per_day: Option<i64>,
    /// Tokens of a model it may use each day (200000 unless given).
    tokens_per_day: Option<i64>,
}

fn limits(from: Budgets, calls: Option<i64>, changes: Option<i64>, tokens: Option<i64>) -> Budgets {
    Budgets {
        calls_per_minute: calls.unwrap_or(from.calls_per_minute),
        changes_per_day: changes.unwrap_or(from.changes_per_day),
        tokens_per_day: tokens.unwrap_or(from.tokens_per_day),
    }
}

struct AgentCreate;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentCreate {
    type Input = ToCreate;
    type Output = AgentRow;
    type Plan = (NewAgent, String);

    fn definition(&self) -> &'static Definition {
        &AGENT_CREATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToCreate) -> Result<(NewAgent, String)> {
        let owner = account_named(site, &input.owner).await?;
        let new = NewAgent {
            name: input.agent,
            owner: owner.id,
            budgets: limits(
                Budgets::default(),
                input.calls_per_minute,
                input.changes_per_day,
                input.tokens_per_day,
            ),
        };
        Ok((new, owner.username))
    }

    async fn commit(&self, site: &Writes<'_>, (new, _): (NewAgent, String)) -> Result<AgentRow> {
        changed(site.change_agent(&AgentChange::Create(new)).await?)
    }

    fn text(&self, output: &AgentRow) -> Vec<String> {
        if output.dry_run {
            said(vec![format!("would make {}", output.line())], true)
        } else {
            vec![
                format!("Made {}", output.line()),
                format!(
                    "It needs a token to do anything: corlith agent create-token {} --name NAME --scopes PERMISSION",
                    output.agent
                ),
            ]
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for AgentCreate {
    fn preview(&self, (new, owner): &(NewAgent, String)) -> AgentRow {
        AgentRow {
            id: String::new(),
            agent: new.name.clone(),
            owner: Some(owner.clone()),
            state: "active".to_owned(),
            calls_per_minute: new.budgets.calls_per_minute,
            changes_per_day: new.budgets.changes_per_day,
            tokens_per_day: new.budgets.tokens_per_day,
            created_at: String::new(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, (new, _): &(NewAgent, String)) -> Result<()> {
        site.rehearse_change(Change::Agent(&AgentChange::Create(new.clone())))
            .await
    }
}

const AGENT_SET_BUDGETS_TOOL: Definition = Definition {
    name: "agent.set_budgets",
    summary: "Give an agent other limits, from its next request; one not named stays as it is.",
    idempotent: true,
    audit: Some(actions::AGENT_BUDGETS.name()),
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "set-budgets"])
    },
    ..AGENT_CREATE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToLimit {
    /// The agent's name.
    agent: String,
    /// Requests it may make each minute.
    calls_per_minute: Option<i64>,
    /// Requests that change something it may make each day.
    changes_per_day: Option<i64>,
    /// Tokens of a model it may use each day.
    tokens_per_day: Option<i64>,
}

struct AgentSetBudgets;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentSetBudgets {
    type Input = ToLimit;
    type Output = AgentRow;
    type Plan = Agent;

    fn definition(&self) -> &'static Definition {
        &AGENT_SET_BUDGETS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToLimit) -> Result<Agent> {
        let mut agent = agent_named(site, &input.agent).await?;
        agent.budgets = limits(
            agent.budgets,
            input.calls_per_minute,
            input.changes_per_day,
            input.tokens_per_day,
        );
        Ok(agent)
    }

    async fn commit(&self, site: &Writes<'_>, agent: Agent) -> Result<AgentRow> {
        let change = AgentChange::Budgets(agent.id, agent.budgets);
        changed(site.change_agent(&change).await?)
    }

    fn text(&self, output: &AgentRow) -> Vec<String> {
        said(vec![output.line()], output.dry_run)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for AgentSetBudgets {
    fn preview(&self, agent: &Agent) -> AgentRow {
        row(agent, true)
    }

    async fn rehearse(&self, site: &Reads<'_>, agent: &Agent) -> Result<()> {
        let change = AgentChange::Budgets(agent.id, agent.budgets);
        site.rehearse_change(Change::Agent(&change)).await
    }
}

// ---------------------------------------------------------------------------------------
// agent.pause, agent.resume, agent.delete, agent.pause_all, agent.resume_all
// ---------------------------------------------------------------------------------------

const AGENT_PAUSE_TOOL: Definition = Definition {
    name: "agent.pause",
    summary: "Pause an agent: its next request, on any server, is refused.",
    authority: false,
    idempotent: true,
    audit: Some(actions::AGENT_PAUSE.name()),
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "pause"])
    },
    ..AGENT_CREATE_TOOL
};

const AGENT_RESUME_TOOL: Definition = Definition {
    name: "agent.resume",
    summary: "End an agent's pause (somebody else's pause: administrators only).",
    authority: true,
    audit: Some(actions::AGENT_RESUME.name()),
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "resume"])
    },
    ..AGENT_PAUSE_TOOL
};

const AGENT_DELETE_TOOL: Definition = Definition {
    name: "agent.delete",
    summary: "Delete an agent and end its tokens. What it did keeps naming it, and its name stays taken.",
    effect: Effect::Destructive,
    idempotent: false,
    audit: Some(actions::AGENT_DELETE.name()),
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "delete"])
    },
    ..AGENT_CREATE_TOOL
};

/// `agent.pause`, `agent.resume` or `agent.delete`, by its definition and its change.
struct AgentState(&'static Definition, fn(Uuid) -> AgentChange);

#[async_trait]
impl Tool<AppContext, Invoker> for AgentState {
    type Input = AgentName;
    type Output = AgentRow;
    type Plan = Agent;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: AgentName) -> Result<Agent> {
        agent_named(site, &input.agent).await
    }

    async fn commit(&self, site: &Writes<'_>, agent: Agent) -> Result<AgentRow> {
        changed(site.change_agent(&self.1(agent.id)).await?)
    }

    fn text(&self, output: &AgentRow) -> Vec<String> {
        said(
            vec![format!("{} is {}", output.agent, output.state)],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for AgentState {
    fn preview(&self, agent: &Agent) -> AgentRow {
        let state = match self.1(agent.id) {
            AgentChange::Pause(_) => "paused",
            AgentChange::Delete(_) => "deleted",
            _ => "active",
        };
        AgentRow {
            state: state.to_owned(),
            ..row(agent, true)
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, agent: &Agent) -> Result<()> {
        site.rehearse_change(Change::Agent(&self.1(agent.id))).await
    }
}

const AGENT_PAUSE_ALL_TOOL: Definition = Definition {
    name: "agent.pause_all",
    summary: "Pause every agent, those made later included: their next requests, on any server, are refused.",
    audit: Some(actions::AGENT_PAUSE_ALL.name()),
    cli: CliShape::words(&["agent", "pause-all"]),
    ..AGENT_PAUSE_TOOL
};

const AGENT_RESUME_ALL_TOOL: Definition = Definition {
    name: "agent.resume_all",
    summary: "End the pause of every agent (administrators only); one paused by itself stays paused.",
    authority: true,
    audit: Some(actions::AGENT_RESUME_ALL.name()),
    cli: CliShape::words(&["agent", "resume-all"]),
    ..AGENT_PAUSE_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct EveryAgentState {
    /// Whether every agent is paused.
    all_paused: bool,
    /// Whether it was only a dry run: nothing was changed.
    dry_run: bool,
}

/// `agent.pause_all` (true) or `agent.resume_all`.
struct EveryAgent(&'static Definition, bool);

impl EveryAgent {
    fn change(&self) -> AgentChange {
        if self.1 {
            AgentChange::PauseAll
        } else {
            AgentChange::ResumeAll
        }
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for EveryAgent {
    type Input = Nothing;
    type Output = EveryAgentState;
    type Plan = ();

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<()> {
        site.require(AGENTS_ADMINISTER).await
    }

    async fn commit(&self, site: &Writes<'_>, (): ()) -> Result<EveryAgentState> {
        site.change_agent(&self.change()).await?;
        Ok(EveryAgentState {
            all_paused: self.1,
            dry_run: false,
        })
    }

    fn text(&self, output: &EveryAgentState) -> Vec<String> {
        let state = if output.all_paused {
            "every agent is paused"
        } else {
            "agents are not paused as a whole"
        };
        said(vec![state.to_owned()], output.dry_run)
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for EveryAgent {
    fn preview(&self, (): &()) -> EveryAgentState {
        EveryAgentState {
            all_paused: self.1,
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, (): &()) -> Result<()> {
        site.rehearse_change(Change::Agent(&self.change())).await
    }
}

// ---------------------------------------------------------------------------------------
// agent.list, agent.show, agent.policy
// ---------------------------------------------------------------------------------------

const AGENT_LIST_TOOL: Definition = Definition {
    name: "agent.list",
    summary: "List the site's agents by name, with their owners, states and budgets, and whether all are paused.",
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    cli: CliShape {
        rows: Some("agents"),
        ..CliShape::words(&["agent", "list"])
    },
    ..AGENT_CREATE_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Agents {
    agents: Vec<AgentRow>,
    /// Whether every agent is paused, whatever its own state.
    all_paused: bool,
}

struct AgentList;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentList {
    type Input = Nothing;
    type Output = Agents;
    type Plan = Agents;

    fn definition(&self) -> &'static Definition {
        &AGENT_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Agents> {
        let (agents, all_paused) = site.agents().await?;
        Ok(Agents {
            agents: agents.iter().map(|agent| row(agent, false)).collect(),
            all_paused,
        })
    }

    async fn commit(&self, _: &Writes<'_>, agents: Agents) -> Result<Agents> {
        Ok(agents)
    }

    fn text(&self, output: &Agents) -> Vec<String> {
        let paused = output
            .all_paused
            .then(|| "Every agent is paused (corlith agent resume-all ends it).".to_owned());
        let none = output.agents.is_empty().then(|| "No agents.".to_owned());
        paused
            .into_iter()
            .chain(output.agents.iter().map(AgentRow::line))
            .chain(none)
            .collect()
    }
}

const AGENT_SHOW_TOOL: Definition = Definition {
    name: "agent.show",
    summary: "Show one agent: its owner, state and budgets, what it used of them, and its tokens (never their secrets).",
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "show"])
    },
    ..AGENT_LIST_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AgentTokenRow {
    /// The public part that names it.
    prefix: String,
    name: String,
    scopes: Vec<String>,
    /// `active`, `expired` or `revoked`.
    state: String,
    expires_at: String,
    last_used_at: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AgentDetail {
    #[serde(flatten)]
    agent: AgentRow,
    /// Whether every agent is paused, whatever its own state.
    all_paused: bool,
    /// Requests made this minute.
    calls_used: i64,
    /// Changes asked for today (UTC).
    changes_used: i64,
    /// Model tokens used today (UTC).
    tokens_used: i64,
    tokens: Vec<AgentTokenRow>,
}

struct AgentShow;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentShow {
    type Input = AgentName;
    type Output = AgentDetail;
    type Plan = AgentDetail;

    fn definition(&self) -> &'static Definition {
        &AGENT_SHOW_TOOL
    }

    /// A deleted agent is shown too: the audit log and revisions still name it.
    async fn plan(&self, site: &Reads<'_>, input: AgentName) -> Result<AgentDetail> {
        let agent = site
            .agent(&input.agent)
            .await?
            .ok_or_else(|| Error::not_found("agent"))?;
        let facts = site.agent_facts(agent.id).await?;
        let now = Utc::now();
        Ok(AgentDetail {
            agent: row(&agent, false),
            all_paused: facts.all_paused,
            calls_used: facts.used.calls,
            changes_used: facts.used.changes,
            tokens_used: facts.used.tokens,
            tokens: facts
                .tokens
                .into_iter()
                .map(|token| AgentTokenRow {
                    state: token.state(now).to_owned(),
                    prefix: token.prefix,
                    name: token.name,
                    scopes: token.scopes.unwrap_or_default(),
                    expires_at: time(token.expires_at),
                    last_used_at: token.last_used_at.map(time),
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, agent: AgentDetail) -> Result<AgentDetail> {
        Ok(agent)
    }

    fn text(&self, output: &AgentDetail) -> Vec<String> {
        let mut lines = vec![
            output.agent.line(),
            format!(
                "Used: {} calls this minute; {} changes and {} model tokens today",
                output.calls_used, output.changes_used, output.tokens_used
            ),
        ];
        if output.all_paused {
            lines.push("Every agent is paused.".to_owned());
        }
        lines.extend(output.tokens.iter().map(|token| {
            format!(
                "Token {} ({}) {}, until {}: {}",
                token.prefix,
                token.name,
                token.state,
                token.expires_at,
                token.scopes.join(", ")
            )
        }));
        lines
    }
}

const AGENT_POLICY_TOOL: Definition = Definition {
    name: "agent.policy",
    summary: "Show which classes of the site's data each model provider may be sent, and who asks it (set in the settings file).",
    cli: CliShape {
        rows: Some("classes"),
        ..CliShape::words(&["agent", "policy"])
    },
    ..AGENT_LIST_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ClassRow {
    /// `published_content`, `unpublished_content`, `personal_data`, `configuration` or
    /// `package_source`.
    class: String,
    allowed: bool,
}

/// What one provider may be sent.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ProviderPolicy {
    /// Its name in the settings, its API and its host.
    provider: String,
    /// Whether it can be asked: a named one may still lack its key.
    configured: bool,
    /// The setting that lists what it may receive.
    setting: String,
    /// Who asks it: `site_assistant`, `plugin_assistant`.
    used_by: Vec<String>,
    classes: Vec<ClassRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Policy {
    /// The provider of `[ai]` itself and its host.
    provider: String,
    /// Whether it is configured; without it the policy is what would hold.
    configured: bool,
    /// Whether the settings say that it is the site's own.
    self_hosted: bool,
    /// The setting that lists what it may receive.
    setting: String,
    /// Who asks it: `site_assistant`, `plugin_assistant`.
    used_by: Vec<String>,
    classes: Vec<ClassRow>,
    /// The providers of `[ai.providers]`, each with its own list.
    named: Vec<ProviderPolicy>,
}

fn users(users: &[ModelUser]) -> Vec<String> {
    users.iter().map(|user| user.as_str().to_owned()).collect()
}

fn class_rows(classes: &[(DataClass, bool)]) -> Vec<ClassRow> {
    classes
        .iter()
        .map(|(class, allowed)| ClassRow {
            class: class.as_str().to_owned(),
            allowed: *allowed,
        })
        .collect()
}

fn class_lines(rows: &[ClassRow]) -> impl Iterator<Item = String> {
    rows.iter().map(|row| {
        let answer = if row.allowed { "allowed" } else { "denied" };
        format!("{}: {answer}", row.class)
    })
}

fn asked_by(users: &[String]) -> String {
    if users.is_empty() {
        "Asked by: nobody".to_owned()
    } else {
        format!("Asked by: {}", users.join(", "))
    }
}

struct AgentPolicy;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentPolicy {
    type Input = Nothing;
    type Output = Policy;
    type Plan = Policy;

    fn definition(&self) -> &'static Definition {
        &AGENT_POLICY_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Policy> {
        let (own, named) = site.data_policies()?;
        Ok(Policy {
            used_by: users(&own.used_by),
            classes: class_rows(&own.classes),
            provider: own.destination.name,
            configured: own.configured,
            self_hosted: own.destination.self_hosted,
            setting: own.destination.setting,
            named: named
                .into_iter()
                .map(|policy| ProviderPolicy {
                    used_by: users(&policy.used_by),
                    classes: class_rows(&policy.classes),
                    provider: policy.destination.name,
                    configured: policy.configured,
                    setting: policy.destination.setting,
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, policy: Policy) -> Result<Policy> {
        Ok(policy)
    }

    fn text(&self, output: &Policy) -> Vec<String> {
        let provider = if output.configured {
            format!("Provider: {}", output.provider)
        } else {
            "No model provider is configured; this is what would hold.".to_owned()
        };
        let kind = if output.self_hosted {
            "the site's own"
        } else {
            "outside"
        };
        let mut lines = vec![provider, format!("Kind: {kind} ({})", output.setting)];
        // With one provider there is nobody to tell apart.
        if !output.named.is_empty() {
            lines.push(asked_by(&output.used_by));
        }
        lines.extend(class_lines(&output.classes));
        for policy in &output.named {
            lines.push(String::new());
            lines.push(format!("Provider: {}", policy.provider));
            if !policy.configured {
                lines.push("Not configured: its key is missing.".to_owned());
            }
            lines.push(format!("Its own list: {}", policy.setting));
            lines.push(asked_by(&policy.used_by));
            lines.extend(class_lines(&policy.classes));
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// agent.create_token, agent.revoke_token
// ---------------------------------------------------------------------------------------

const AGENT_CREATE_TOKEN_TOOL: Definition = Definition {
    name: "agent.create_token",
    summary: "Make a token for an agent, shown once. Its scope is named; it never does more than the agent's owner may at that moment.",
    audit: Some(actions::API_TOKEN_CREATE.name()),
    cli: CliShape {
        positional: &["agent"],
        ..CliShape::words(&["agent", "create-token"])
    },
    ..AGENT_CREATE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToMint {
    /// The agent's name.
    agent: String,
    /// What the token is for, for people.
    name: String,
    /// The permissions it may use, each one its owner holds.
    scopes: Vec<String>,
    /// How many days it lasts (90 unless given, 365 at most).
    expires_in_days: Option<i64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Minted {
    agent: String,
    name: String,
    /// The token itself: shown now and never again.
    token: Option<String>,
    /// The public part that names it.
    prefix: Option<String>,
    scopes: Vec<String>,
    expires_at: Option<String>,
    /// Whether it was only a dry run: no token was made.
    dry_run: bool,
}

struct AgentCreateToken;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentCreateToken {
    type Input = ToMint;
    type Output = Minted;
    type Plan = (Agent, NewAgentToken);

    fn definition(&self) -> &'static Definition {
        &AGENT_CREATE_TOKEN_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToMint) -> Result<(Agent, NewAgentToken)> {
        let agent = agent_named(site, &input.agent).await?;
        let new = NewAgentToken {
            name: input.name,
            scopes: input.scopes,
            expires_in_days: input.expires_in_days,
        };
        Ok((agent, new))
    }

    async fn commit(
        &self,
        site: &Writes<'_>,
        (agent, new): (Agent, NewAgentToken),
    ) -> Result<Minted> {
        match site
            .change_agent(&AgentChange::CreateToken(agent.id, new))
            .await?
        {
            Changed::Token(created) => Ok(Minted {
                agent: agent.name,
                name: created.record.name,
                token: Some(created.token.expose().to_owned()),
                prefix: Some(created.record.prefix),
                scopes: created.record.scopes.unwrap_or_default(),
                expires_at: Some(time(created.record.expires_at)),
                dry_run: false,
            }),
            _ => Err(Error::internal("making a token answered with none")),
        }
    }

    fn text(&self, output: &Minted) -> Vec<String> {
        let scopes = output.scopes.join(", ");
        match (&output.token, &output.expires_at) {
            (Some(token), Some(until)) => vec![
                format!(
                    "A token for {}, until {until}, for {scopes}. It is not shown again:",
                    output.agent
                ),
                token.clone(),
            ],
            _ => said(
                vec![format!("a token for {} for {scopes}", output.agent)],
                true,
            ),
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for AgentCreateToken {
    fn preview(&self, (agent, new): &(Agent, NewAgentToken)) -> Minted {
        Minted {
            agent: agent.name.clone(),
            name: new.name.clone(),
            token: None,
            prefix: None,
            scopes: new.scopes.clone(),
            expires_at: None,
            dry_run: true,
        }
    }

    async fn rehearse(
        &self,
        site: &Reads<'_>,
        (agent, new): &(Agent, NewAgentToken),
    ) -> Result<()> {
        let change = AgentChange::CreateToken(agent.id, new.clone());
        site.rehearse_change(Change::Agent(&change)).await
    }
}

const AGENT_REVOKE_TOKEN_TOOL: Definition = Definition {
    name: "agent.revoke_token",
    summary: "End one token of an agent, named by its public prefix.",
    effect: Effect::Destructive,
    audit: Some(actions::API_TOKEN_REVOKE.name()),
    cli: CliShape {
        positional: &["agent", "prefix"],
        ..CliShape::words(&["agent", "revoke-token"])
    },
    ..AGENT_CREATE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToRevoke {
    /// The agent's name.
    agent: String,
    /// The token's public prefix, as `agent show` lists it.
    prefix: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Revoked {
    agent: String,
    prefix: String,
    /// Whether it was only a dry run: the token goes on working.
    dry_run: bool,
}

struct AgentRevokeToken;

#[async_trait]
impl Tool<AppContext, Invoker> for AgentRevokeToken {
    type Input = ToRevoke;
    type Output = Revoked;
    type Plan = (String, String, Uuid);

    fn definition(&self) -> &'static Definition {
        &AGENT_REVOKE_TOKEN_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToRevoke) -> Result<(String, String, Uuid)> {
        let agent = agent_named(site, &input.agent).await?;
        let facts = site.agent_facts(agent.id).await?;
        let token = facts
            .tokens
            .into_iter()
            .find(|token| token.prefix == input.prefix && token.revoked_at.is_none())
            .ok_or_else(|| Error::not_found("token"))?;
        Ok((agent.name, token.prefix, token.id))
    }

    async fn commit(
        &self,
        site: &Writes<'_>,
        (agent, prefix, id): (String, String, Uuid),
    ) -> Result<Revoked> {
        site.change_agent(&AgentChange::RevokeToken(id)).await?;
        Ok(Revoked {
            agent,
            prefix,
            dry_run: false,
        })
    }

    fn text(&self, output: &Revoked) -> Vec<String> {
        said(
            vec![format!(
                "token {} of {} revoked",
                output.prefix, output.agent
            )],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for AgentRevokeToken {
    fn preview(&self, (agent, prefix, _): &(String, String, Uuid)) -> Revoked {
        Revoked {
            agent: agent.clone(),
            prefix: prefix.clone(),
            dry_run: true,
        }
    }

    async fn rehearse(&self, site: &Reads<'_>, (_, _, id): &(String, String, Uuid)) -> Result<()> {
        site.rehearse_change(Change::Agent(&AgentChange::RevokeToken(*id)))
            .await
    }
}
