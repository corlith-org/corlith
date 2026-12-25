//! A plan: the steps the model drafted, each an ordinary tool call, checked and described by the
//! site.
//!
//! * **Checked.** A step is dry-run as the person when it is drafted ([`checked`]) and again when
//!   the plan is carried out ([`rechecked`]). A step that cannot be dry-run because an earlier one
//!   makes what it needs — the items of a type the plan makes first — is [`Check::Later`]: the
//!   person sees that it is checked when its turn comes. Any other that fails is refused.
//! * **Again.** A step that was dry-run and stands on something an earlier step changes is
//!   dry-run once more at its turn and held to that; where the earlier one wrote the item it is
//!   about, it is held to the revision that one wrote ([`Written`]).
//! * **Told to the model** is whether a step fits only where the model may have everything the
//!   dry run may have read ([`reads`]); the person always sees it.
//! * **Described.** What a person reads of a step is a sentence made of the tool and its input,
//!   **every value of the input**, what the dry run said, and what the site knows of the item it
//!   is about ([`described`]). Nothing of it is the model's account of the step.
//! * **The digest** ([`digest`]) covers every tool, every input and what each dry run found and
//!   stood on: the plan that is run is the plan that was shown.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::settings::DataClass;
use corlith_core::{Error, Message, Result, Text, msg};
use corlith_tools::render::printable;
use corlith_tools::{Fact, Proposal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::offer::{Offer, offer};
use crate::context::AppContext;
use crate::tools::Invoker;

/// The most steps of a plan: more than a person reads is not a plan.
pub const MAX_STEPS: usize = 20;
/// The largest input of a step, in bytes of JSON.
pub const MAX_INPUT_BYTES: usize = 32 * 1024;

/// How a step stands with the site as it is now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub(super) enum Check {
    /// Its dry run passed.
    Ready {
        output: Value,
        text: Vec<String>,
        basis: String,
        /// An earlier step changes what this one stands on: when its turn comes it is dry-run
        /// again and held to that, not to this dry run.
        moves: bool,
    },
    /// It can be checked only once an earlier step was carried out.
    Later,
    /// It would be refused: it has to go before the plan can be carried out.
    Refused { why: String },
}

/// How far a step has come.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub(super) enum Progress {
    Waiting,
    Running,
    Done {
        text: Vec<String>,
    },
    Failed {
        why: String,
    },
    /// A step before it failed, or the person stopped the plan.
    NotRun,
    /// The server stopped while it ran.
    Unknown,
}

/// One step: a tool call, with how it stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Step {
    pub tool: String,
    pub input: Value,
    pub check: Check,
    pub progress: Progress,
}

pub(super) fn said(message: Message) -> String {
    Text::from(message).current()
}

/// Whether `error` is the server's own and says nothing of what was asked: its words are for the
/// log, not for a person or a model.
pub(super) fn own_fault(error: &Error) -> bool {
    !matches!(
        error,
        Error::NotFound(_)
            | Error::Unauthenticated
            | Error::AccessDenied(_)
            | Error::Validation(_)
            | Error::Conflict(_)
            | Error::RateLimited { .. }
    )
}

/// Which entity type the tool `tool` works on.
fn entity_type(tool: &str) -> &'static str {
    if tool.starts_with("term.") {
        crate::terms::TERM
    } else {
        crate::CONTENT
    }
}

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input[key].as_str().map(str::trim)
}

/// `item`, as `id` or `key:<key>` names it within `type_name`, as one name; `entity_type` keeps an
/// item and a term apart.
fn item_name(entity_type: &str, type_name: &str, id: &str) -> String {
    match id.strip_prefix(crate::keys::KEY_PREFIX) {
        Some(key) => format!("{entity_type}:{type_name}/{key}"),
        None => format!("id:{}", id.to_ascii_lowercase()),
    }
}

/// What a step changes and what it needs, by name.
#[derive(Debug, Default)]
struct Touches {
    changes: BTreeSet<String>,
    needs: BTreeSet<String>,
}

/// The types that the settings of `field` name.
fn targets(field: &Value) -> impl Iterator<Item = String> + '_ {
    let settings = &field["settings"];
    let kind = settings["target_type"].as_str().unwrap_or(crate::CONTENT);
    settings["target_subtypes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(move |name| format!("type:{kind}.{name}"))
}

fn touches(tool: &str, input: &Value, check: Option<&Check>) -> Touches {
    let mut out = Touches::default();
    let kind = entity_type(tool);
    let type_named = |name: &str| format!("type:{}.{name}", crate::CONTENT);
    match tool {
        "type.create" => {
            out.changes.extend(text(input, "name").map(type_named));
            for field in input["new_fields"].as_array().into_iter().flatten() {
                out.needs.extend(targets(field));
            }
        }
        "type.add_field" => {
            out.changes.extend(text(input, "type").map(type_named));
            out.needs.extend(targets(&input["field"]));
        }
        "listing.create" => {
            out.changes
                .extend(text(input, "name").map(|name| format!("listing:{name}")));
            let types = input["types"].as_array().into_iter().flatten();
            out.needs
                .extend(types.filter_map(Value::as_str).map(type_named));
        }
        "content.create" | "term.create" | "content.update" | "term.update" | "content.publish" => {
            let type_name = text(input, "type").unwrap_or_default();
            out.needs.insert(format!("type:{kind}.{type_name}"));
            if let Some(id) = text(input, "id") {
                out.changes.insert(item_name(kind, type_name, id));
            }
            for key in ["key", "set_key"] {
                if let Some(key) = text(input, key) {
                    out.changes.insert(format!("{kind}:{type_name}/{key}"));
                }
            }
            // The item by its id too, where the dry run found it by its key.
            if let Some(Check::Ready { output, .. }) = check
                && let Some(id) = output["id"].as_str()
            {
                out.changes.insert(format!("id:{id}"));
            }
        }
        "menu.add" | "menu.update" => {
            out.changes
                .extend(text(input, "menu").map(|menu| format!("menu:{menu}")));
            for (key, kind) in [("item", crate::CONTENT), ("term", crate::terms::TERM)] {
                let Some(target) = text(input, key) else {
                    continue;
                };
                // `key:<type>/<key>`, or an id.
                out.needs
                    .insert(match target.strip_prefix(crate::keys::KEY_PREFIX) {
                        Some(named) => format!("{kind}:{named}"),
                        None => format!("id:{}", target.to_ascii_lowercase()),
                    });
            }
        }
        _ => {}
    }
    out
}

/// Whether one of `earlier` changes what the call of `tool` with `input` needs or changes.
fn follows(earlier: &[Step], tool: &str, input: &Value, check: Option<&Check>) -> bool {
    let own = touches(tool, input, check);
    earlier.iter().any(|step| {
        let before = touches(&step.tool, &step.input, Some(&step.check));
        before
            .changes
            .iter()
            .any(|name| own.changes.contains(name) || own.needs.contains(name))
    })
}

/// The fields of the content types that `earlier` makes, by type.
fn drafted_fields(earlier: &[Step]) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut types: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for step in earlier {
        match step.tool.as_str() {
            "type.create" => {
                if let Some(name) = text(&step.input, "name") {
                    let fields = step.input["new_fields"].as_array().into_iter().flatten();
                    types.insert(
                        name,
                        fields.filter_map(|field| field["name"].as_str()).collect(),
                    );
                }
            }
            "type.add_field" => {
                if let Some(fields) = text(&step.input, "type").and_then(|t| types.get_mut(t)) {
                    fields.extend(step.input["field"]["name"].as_str());
                }
            }
            _ => {}
        }
    }
    types
}

/// A field that the call names and the type an earlier step makes does not have: what a dry run
/// would have found, had the type been there.
fn unknown_field(earlier: &[Step], tool: &str, input: &Value) -> Option<String> {
    let drafted = drafted_fields(earlier);
    let (types, named): (Vec<&str>, Vec<&str>) = match tool {
        "content.create" => (
            text(input, "type").into_iter().collect(),
            input["values"]
                .as_object()
                .map(|values| values.keys().map(String::as_str).collect())
                .unwrap_or_default(),
        ),
        "listing.create" => {
            let of = |list: &'static str| {
                input[list]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry["field"].as_str())
            };
            let shown = input["show_fields"].as_array().into_iter().flatten();
            (
                input["types"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect(),
                of("conditions")
                    .chain(of("sort"))
                    .chain(shown.filter_map(Value::as_str))
                    .collect(),
            )
        }
        _ => return None,
    };
    let known: Vec<&BTreeSet<&str>> = types
        .iter()
        .map(|name| drafted.get(name))
        .collect::<Option<_>>()?;
    named
        .into_iter()
        .find(|field| !known.iter().any(|fields| fields.contains(field)))
        .map(str::to_owned)
}

/// The type an earlier step makes of which the call would make an item, when `invoker` could not:
/// a new type gives nobody a right on its items, so only an administrator can go on to fill it.
fn made_without_rights<'i>(
    earlier: &[Step],
    invoker: &Invoker,
    tool: &str,
    input: &'i Value,
) -> Option<&'i str> {
    let type_name = text(input, "type").filter(|_| tool == "content.create")?;
    let drafted = drafted_fields(earlier).contains_key(type_name);
    let right = crate::access::subtype_permission(crate::CONTENT, type_name, "create");
    (drafted && !invoker.principal().can(&right)).then_some(type_name)
}

/// What of the site a dry run of `tool` with `input`, after `earlier`, may read as the person, so
/// that whether it passed, and why not, may tell of it.
pub(super) fn reads(earlier: &[Step], tool: &str, input: &Value) -> BTreeSet<DataClass> {
    let named = |key: &str| !input[key].is_null();
    let of_items = match tool {
        "type.create" | "type.add_field" => false,
        // An address may be an item's.
        "listing.create" => named("path"),
        // Where there is no type yet there is no item: the dry run ends at the type.
        "content.create" => {
            !text(input, "type").is_some_and(|name| drafted_fields(earlier).contains_key(name))
        }
        // Items and terms by id and key, what a value refers to, whether a key is free.
        _ => true,
    };
    let mut classes = BTreeSet::from([DataClass::Configuration]);
    if of_items {
        classes.extend([DataClass::PublishedContent, DataClass::UnpublishedContent]);
    }
    classes
}

/// The items that a plan's own steps wrote while it runs, and the revision each left behind: the
/// next step on such an item is held to it, so what somebody else saves in between is not, say,
/// published unseen.
#[derive(Debug, Default)]
pub(super) struct Written(BTreeMap<String, Option<String>>);

impl Written {
    /// A step ended with `output`.
    pub fn note(&mut self, tool: &str, output: &Value) {
        if about_items(tool)
            && let Some(id) = output["id"].as_str()
        {
            let revision = output["revision"].as_str().map(str::to_owned);
            self.0.insert(id.to_owned(), revision);
        }
    }

    /// Whether `now`, the dry run of the next step, stands on what the plan itself left: also when
    /// it is about nothing the plan wrote. An item whose revision the step did not say stands on
    /// nothing known.
    pub fn stands(&self, tool: &str, now: &Proposal) -> bool {
        let wrote = now.output["id"].as_str().filter(|_| about_items(tool));
        match wrote.and_then(|id| self.0.get(id)) {
            None => true,
            Some(None) => false,
            Some(Some(revision)) => now.basis == format!("revision {revision}"),
        }
    }
}

/// Whether `tool` writes an item or a term, and answers with it.
fn about_items(tool: &str) -> bool {
    tool.starts_with("content.") || tool.starts_with("term.")
}

/// How the call of `tool` with `input`, after `earlier`, stands now for `invoker`.
pub(super) async fn checked(
    ctx: &AppContext,
    invoker: &Invoker,
    earlier: &[Step],
    tool: &str,
    input: &Value,
) -> Result<Check> {
    let refused = |error: Error| match error {
        // What is wrong with the server is not wrong with the step.
        error if own_fault(&error) => Err(error),
        error => Ok(Check::Refused {
            why: error.to_string(),
        }),
    };
    if offer(tool) != Some(Offer::Change) {
        return refused(Error::access_denied(said(msg!(
            "kernel-site-assistant-not-offered",
            tool = tool
        ))));
    }
    let registry = crate::tools::registry()?;
    if let Err(error) = registry.check_input(tool, input.clone()) {
        return refused(error);
    }
    match registry.draft(ctx, invoker, tool, input.clone()).await {
        Ok(proposal) => {
            let mut check = Check::Ready {
                output: proposal.output,
                text: proposal.text,
                basis: proposal.basis,
                moves: false,
            };
            let follows = follows(earlier, tool, input, Some(&check));
            if let Check::Ready { moves, .. } = &mut check {
                *moves = follows;
            }
            Ok(check)
        }
        Err(Error::NotFound(_) | Error::Validation(_) | Error::Conflict(_))
            if follows(earlier, tool, input, None) =>
        {
            if let Some(type_name) = made_without_rights(earlier, invoker, tool, input) {
                return refused(Error::access_denied(said(msg!(
                    "kernel-site-assistant-no-right-on-new-type",
                    type = type_name
                ))));
            }
            Ok(match unknown_field(earlier, tool, input) {
                Some(field) => Check::Refused {
                    why: said(msg!("kernel-site-assistant-no-such-field", field = field)),
                },
                None => Check::Later,
            })
        }
        Err(error) => refused(error),
    }
}

/// `steps` checked again, each after the ones before it.
pub(super) async fn rechecked(
    ctx: &AppContext,
    invoker: &Invoker,
    steps: &[Step],
) -> Result<Vec<Step>> {
    let mut out: Vec<Step> = Vec::with_capacity(steps.len());
    for step in steps {
        let check = checked(ctx, invoker, &out, &step.tool, &step.input).await?;
        out.push(Step {
            check,
            ..step.clone()
        });
    }
    Ok(out)
}

impl Step {
    /// What it is held to when it runs, if its dry run is still to be the one that was shown.
    pub fn shown(&self) -> Option<Proposal> {
        match &self.check {
            Check::Ready {
                output,
                text,
                basis,
                moves: false,
            } => Some(Proposal {
                output: output.clone(),
                text: text.clone(),
                basis: basis.clone(),
            }),
            _ => None,
        }
    }
}

/// What a person sends back to carry out the plan `steps` of conversation `conversation`.
pub(super) fn digest(conversation: Uuid, steps: &[Step]) -> String {
    let steps: Vec<Value> = steps
        .iter()
        .map(|step| {
            let check = match &step.check {
                Check::Ready {
                    output,
                    basis,
                    moves,
                    ..
                } => json!([output, basis, moves]),
                Check::Later => json!("later"),
                Check::Refused { .. } => json!("refused"),
            };
            json!([step.tool, step.input, check])
        })
        .collect();
    crate::tools::digest(&format!(
        "corlith.assistant-plan.1\n{conversation}\n{}",
        json!(steps)
    ))
}

// ---------------------------------------------------------------------------------------
// What a person reads
// ---------------------------------------------------------------------------------------

/// A step as the site describes it to its person.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StepView {
    /// Its tool, by name.
    pub tool: String,
    /// What it does, in a sentence of the site's.
    pub sentence: String,
    /// Every value of its input.
    pub input: Vec<Fact>,
    /// What the site knows of the item it is about.
    pub about: Vec<Fact>,
    /// `ready`, `again` (its dry run passed, and is made once more at its turn, since an earlier
    /// step changes what it stands on), `later` or `refused`.
    pub check: &'static str,
    /// What its dry run said, or why it is refused.
    pub lines: Vec<String>,
    /// `waiting`, `running`, `done`, `failed`, `not_run` or `unknown`.
    pub progress: &'static str,
    /// What it did, or why it failed.
    pub result: Vec<String>,
}

/// The sentence for a call: of the tool and of the names in its input, cleaned.
fn sentence(tool: &str, input: &Value) -> String {
    let named = |key: &str| {
        let text = input[key].as_str().unwrap_or("?");
        crate::told::cleaned(text)
    };
    said(match tool {
        "type.create" => msg!(
            "kernel-site-assistant-step-type-create",
            label = named("label"),
            name = named("name")
        ),
        "type.add_field" => {
            let field =
                |key: &str| crate::told::cleaned(input["field"][key].as_str().unwrap_or("?"));
            msg!(
                "kernel-site-assistant-step-type-add-field",
                label = field("label"),
                name = field("name"),
                type = named("type")
            )
        }
        "listing.create" => match input["path"].as_str() {
            Some(_) => msg!(
                "kernel-site-assistant-step-listing-create-page",
                label = named("label"),
                path = named("path")
            ),
            None => msg!(
                "kernel-site-assistant-step-listing-create",
                label = named("label")
            ),
        },
        "content.create" => msg!(
            "kernel-site-assistant-step-content-create",
            title = named("title"),
            type = named("type")
        ),
        "content.update" => msg!(
            "kernel-site-assistant-step-content-update",
            id = named("id"),
            type = named("type")
        ),
        "content.publish" => msg!(
            "kernel-site-assistant-step-content-publish",
            id = named("id"),
            type = named("type")
        ),
        "term.create" => msg!(
            "kernel-site-assistant-step-term-create",
            title = named("title"),
            type = named("type")
        ),
        "term.update" => msg!(
            "kernel-site-assistant-step-term-update",
            id = named("id"),
            type = named("type")
        ),
        "menu.add" => msg!(
            "kernel-site-assistant-step-menu-add",
            title = named(if input["title"].is_string() {
                "title"
            } else {
                "id"
            }),
            menu = named("menu")
        ),
        "menu.update" => msg!(
            "kernel-site-assistant-step-menu-update",
            id = named("id"),
            menu = named("menu")
        ),
        _ => msg!("kernel-site-assistant-step-other", tool = tool),
    })
}

/// Every value of `value`, each with where it stands, nothing left out: an empty list or object is
/// a value too. Characters that are not seen are written as their codes.
fn rows(at: &str, value: &Value, out: &mut Vec<Fact>) {
    let under = |key: &str| {
        if at.is_empty() {
            printable(key)
        } else {
            format!("{at}.{}", printable(key))
        }
    };
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, value) in map {
                rows(&under(key), value, out);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            for (index, value) in items.iter().enumerate() {
                rows(&under(&(index + 1).to_string()), value, out);
            }
        }
        value => out.push(Fact {
            name: at.to_owned(),
            value: match value {
                Value::String(text) => visible(text),
                other => other.to_string(),
            },
        }),
    }
}

/// `text` with its lines kept and every other character that is not seen written as its code.
fn visible(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            line.chars()
                .map(|c| {
                    if c.is_control() || corlith_i18n::catalogue::unseen_char(c) {
                        c.escape_unicode().to_string()
                    } else {
                        c.to_string()
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The id of the item that the call is about or, for a menu link, points at, if there is one yet.
async fn item_of(ctx: &AppContext, step: &Step) -> Result<Option<Uuid>> {
    let (kind, type_name, id) = match step.tool.as_str() {
        "content.update" | "content.publish" | "term.update" => (
            entity_type(&step.tool),
            text(&step.input, "type"),
            text(&step.input, "id"),
        ),
        "menu.add" | "menu.update" => {
            let (kind, target) = match (text(&step.input, "item"), text(&step.input, "term")) {
                (Some(item), _) => (crate::CONTENT, item),
                (None, Some(term)) => (crate::terms::TERM, term),
                (None, None) => return Ok(None),
            };
            match target.strip_prefix(crate::keys::KEY_PREFIX) {
                Some(named) => match named.split_once('/') {
                    Some((type_name, key)) => return keyed(ctx, kind, type_name, key).await,
                    None => return Ok(None),
                },
                None => (kind, None, Some(target)),
            }
        }
        _ => return Ok(None),
    };
    match (id, type_name) {
        (Some(id), Some(type_name)) if id.starts_with(crate::keys::KEY_PREFIX) => {
            keyed(ctx, kind, type_name, &id[crate::keys::KEY_PREFIX.len()..]).await
        }
        (Some(id), _) => Ok(Uuid::try_parse(id).ok()),
        (None, _) => Ok(None),
    }
}

async fn keyed(ctx: &AppContext, kind: &str, type_name: &str, key: &str) -> Result<Option<Uuid>> {
    Ok(
        match crate::keys::held(&ctx.db, kind, type_name, key).await? {
            crate::keys::Held::By(id) => Some(id),
            crate::keys::Held::Free | crate::keys::Held::Retired => None,
        },
    )
}

/// `step` as its person reads it.
pub(super) async fn described(
    ctx: &AppContext,
    invoker: &Invoker,
    step: &Step,
) -> Result<StepView> {
    let mut input = Vec::new();
    rows("", &step.input, &mut input);
    let mut about = Vec::new();
    if let Some(id) = item_of(ctx, step).await? {
        let principal = invoker.principal();
        match ctx
            .entity_access
            .load(principal, id, crate::Operation::View)
            .await
        {
            Ok(item) => about = crate::told::item(ctx, principal, &item).await?,
            // The dry run says so already.
            Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated) => {}
            Err(error) => return Err(error),
        }
    }
    let printed = |lines: &[String]| lines.iter().map(|line| visible(line)).collect();
    let (check, lines) = match &step.check {
        Check::Ready {
            text, moves: true, ..
        } => ("again", printed(text)),
        Check::Ready { text, .. } => ("ready", printed(text)),
        Check::Later => ("later", Vec::new()),
        Check::Refused { why } => ("refused", vec![visible(why)]),
    };
    let (progress, result) = match &step.progress {
        Progress::Waiting => ("waiting", Vec::new()),
        Progress::Running => ("running", Vec::new()),
        Progress::Done { text } => ("done", printed(text)),
        Progress::Failed { why } => ("failed", vec![visible(why)]),
        Progress::NotRun => ("not_run", Vec::new()),
        Progress::Unknown => ("unknown", Vec::new()),
    };
    Ok(StepView {
        tool: step.tool.clone(),
        sentence: sentence(&step.tool, &step.input),
        input,
        about,
        check,
        lines,
        progress,
        result,
    })
}

/// The plan for the model to go on from: the tools and inputs, which are its own words, and how
/// far each came. Never why one failed: that may hold more of the site than the model may have.
/// That a step does not fit is said only where the model `may_have` what tells it ([`reads`]).
/// What was carried out it learns: a person decided that.
pub(super) fn for_the_model(
    steps: &[Step],
    may_have: impl Fn(&BTreeSet<DataClass>) -> bool,
) -> String {
    steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let stands = match (&step.progress, &step.check) {
                (Progress::Done { .. }, _) => "carried out: do not draft it again",
                (Progress::Failed { .. }, _) => "failed",
                (Progress::NotRun, _) => "not carried out: the plan stopped before it",
                (Progress::Unknown | Progress::Running, _) => {
                    "not known whether it was carried out"
                }
                (Progress::Waiting, Check::Refused { .. })
                    if may_have(&reads(&steps[..index], &step.tool, &step.input)) =>
                {
                    "does not fit the site as it is now"
                }
                (Progress::Waiting, _) => "waiting for the person",
            };
            format!("{}. {} {} ({stands})", index + 1, step.tool, step.input)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, input: Value) -> Step {
        Step {
            tool: tool.to_owned(),
            input,
            check: Check::Later,
            progress: Progress::Waiting,
        }
    }

    fn ready(tool: &str, input: Value, basis: &str) -> Step {
        Step {
            check: Check::Ready {
                output: json!({ "id": "0197" }),
                text: vec![],
                basis: basis.to_owned(),
                moves: false,
            },
            ..step(tool, input)
        }
    }

    #[test]
    fn a_step_follows_what_makes_or_changes_what_it_needs() {
        let earlier = [
            step("type.create", json!({ "name": "event", "label": "Event" })),
            step(
                "menu.add",
                json!({ "menu": "main", "id": "x", "path": "/x" }),
            ),
            step(
                "content.create",
                json!({ "type": "page", "title": "B", "key": "bees" }),
            ),
            ready(
                "content.update",
                json!({ "type": "page", "id": "key:home" }),
                "r",
            ),
        ];
        let yes = [
            ("content.create", json!({ "type": "event", "title": "A" })),
            ("listing.create", json!({ "name": "l", "types": ["event"] })),
            ("type.add_field", json!({ "type": "event", "field": {} })),
            (
                "type.create",
                json!({ "name": "talk", "new_fields": [
                    { "settings": { "target_type": "content", "target_subtypes": ["event"] } }
                ] }),
            ),
            ("menu.add", json!({ "menu": "main", "id": "y" })),
            (
                "menu.add",
                json!({ "menu": "foot", "id": "y", "item": "key:page/bees" }),
            ),
            (
                "menu.add",
                json!({ "menu": "foot", "id": "y", "item": "0197" }),
            ),
            (
                "content.publish",
                json!({ "type": "page", "id": "key:bees" }),
            ),
            ("content.update", json!({ "type": "page", "id": "0197" })),
        ];
        for (tool, input) in yes {
            assert!(follows(&earlier, tool, &input, None), "{tool} {input}");
        }
        let no = [
            (
                "content.create",
                json!({ "type": "page", "title": "event" }),
            ),
            (
                "content.publish",
                json!({ "type": "page", "id": "key:other" }),
            ),
            ("term.create", json!({ "type": "event", "title": "A" })),
            (
                "menu.add",
                json!({ "menu": "foot", "id": "y", "path": "/x" }),
            ),
            ("listing.create", json!({ "name": "l", "types": ["page"] })),
        ];
        for (tool, input) in no {
            assert!(!follows(&earlier, tool, &input, None), "{tool} {input}");
        }
    }

    #[test]
    fn a_field_the_drafted_type_does_not_have_is_found_before_the_type_is_there() {
        let earlier = [
            step(
                "type.create",
                json!({ "name": "event", "new_fields": [{ "name": "date" }] }),
            ),
            step(
                "type.add_field",
                json!({ "type": "event", "field": { "name": "place" } }),
            ),
        ];
        let unknown = |tool: &str, input: Value| unknown_field(&earlier, tool, &input);
        assert_eq!(
            unknown(
                "content.create",
                json!({ "type": "event", "values": { "date": 1, "place": 2 } })
            ),
            None
        );
        assert_eq!(
            unknown(
                "content.create",
                json!({ "type": "event", "values": { "wen": 1 } })
            ),
            Some("wen".to_owned())
        );
        let listing = json!({ "types": ["event"], "sort": [{ "by": "field", "field": "when" }] });
        assert_eq!(unknown("listing.create", listing), Some("when".to_owned()));
        // A type of the site beside it: the dry run is the one to say.
        let listing = json!({ "types": ["event", "page"], "show_fields": ["when"] });
        assert_eq!(unknown("listing.create", listing), None);
    }

    /// The digest is another one for another tool, input, order, dry run or basis, and in another
    /// conversation; how far the plan came is no part of it.
    #[test]
    fn the_digest_covers_what_is_run_and_what_it_stands_on() {
        let id = Uuid::now_v7();
        let one = ready("content.update", json!({ "id": "a" }), "revision 1");
        let two = ready("menu.add", json!({ "menu": "main" }), "menu 1");
        let plan = [one.clone(), two.clone()];
        let of = |steps: &[Step]| digest(id, steps);
        let same = of(&plan);
        let mut others = vec![
            digest(Uuid::now_v7(), &plan),
            of(&[two.clone(), one.clone()]),
            of(std::slice::from_ref(&one)),
            of(&[
                ready("content.update", json!({ "id": "a" }), "revision 2"),
                two.clone(),
            ]),
            of(&[
                ready("content.update", json!({ "id": "b" }), "revision 1"),
                two.clone(),
            ]),
            of(&[
                ready("term.update", json!({ "id": "a" }), "revision 1"),
                two.clone(),
            ]),
            of(&[step("content.update", json!({ "id": "a" })), two.clone()]),
        ];
        let mut found = one.clone();
        if let Check::Ready { output, .. } = &mut found.check {
            *output = json!({ "id": "other" });
        }
        others.push(of(&[found, two.clone()]));
        assert!(!others.contains(&same));
        others.sort();
        others.dedup();
        assert_eq!(others.len(), 8, "each is its own");
        let mut done = one;
        done.progress = Progress::Done { text: vec![] };
        assert_eq!(of(&[done, two]), same);
    }

    /// Nothing of an input is left out of what a person reads, and what cannot be seen is written
    /// out.
    #[test]
    fn every_value_of_an_input_is_shown() {
        let mut out = Vec::new();
        let input = json!({
            "title": "a\u{202e}b\nc\u{200b}",
            "values": { "n": 3, "none": null, "list": [true, { "deep": "x" }], "empty": [] },
            "o\u{202e}dd": {},
        });
        rows("", &input, &mut out);
        let mut lines: Vec<String> = out
            .iter()
            .map(|fact| format!("{}={}", fact.name, fact.value))
            .collect();
        lines.sort();
        assert_eq!(
            lines,
            [
                "o\\u{202e}dd={}",
                "title=a\\u{202e}b\nc\\u{200b}",
                "values.empty=[]",
                "values.list.1=true",
                "values.list.2.deep=x",
                "values.n=3",
                "values.none=null",
            ]
        );
    }

    /// Every offered change has its own sentence, naming what it is about.
    #[test]
    fn every_change_has_a_sentence() {
        let input = json!({
            "name": "N1", "label": "L1", "type": "T1", "title": "H1", "id": "I1", "menu": "M1",
            "path": "/p1", "field": { "name": "F1", "label": "FL1" }
        });
        for (tool, offer) in super::super::offer::OFFERED {
            if *offer != Offer::Change {
                continue;
            }
            let sentence = sentence(tool, &input);
            assert!(!sentence.contains(tool), "{tool}: {sentence}");
            assert!(!sentence.contains("kernel-"), "{tool}: {sentence}");
            assert!(sentence.contains('1'), "{tool}: {sentence}");
        }
    }

    #[test]
    fn the_model_is_not_told_why_a_step_failed() {
        let mut failed = step("menu.add", json!({ "menu": "main" }));
        failed.progress = Progress::Failed {
            why: "the draft Embargoed".to_owned(),
        };
        let told = for_the_model(&[failed], |_| true);
        assert!(told.starts_with("1. menu.add"), "{told}");
        assert!(!told.contains("Embargoed"), "{told}");
    }

    /// Whether a step fits is told only to a model that may have what the dry run read.
    #[test]
    fn a_model_is_told_that_a_step_does_not_fit_only_where_it_may_know() {
        let refused = |tool: &str, input: Value| Step {
            check: Check::Refused {
                why: "no such item".to_owned(),
            },
            ..step(tool, input)
        };
        let steps = [
            refused("type.create", json!({ "name": "event" })),
            refused("content.create", json!({ "type": "event", "title": "A" })),
            refused(
                "content.update",
                json!({ "type": "page", "id": "key:layoffs" }),
            ),
            refused("listing.create", json!({ "name": "l", "path": "/l" })),
        ];
        let told = |allowed: &[DataClass]| -> Vec<bool> {
            for_the_model(&steps, |classes| {
                classes.iter().all(|class| allowed.contains(class))
            })
            .lines()
            .map(|line| line.contains("does not fit"))
            .collect()
        };
        assert_eq!(told(&DataClass::ALL), [true; 4]);
        assert_eq!(
            told(&[DataClass::Configuration, DataClass::PublishedContent]),
            [true, true, false, false]
        );
        assert_eq!(
            told(&[DataClass::PublishedContent, DataClass::UnpublishedContent]),
            [false; 4]
        );
    }

    /// A step on an item that the plan wrote stands on the revision it left, and on no other.
    #[test]
    fn a_step_is_held_to_the_revision_the_plan_wrote() {
        let mut written = Written::default();
        written.note(
            "content.update",
            &json!({ "id": "a", "item": { "revision": "2" }, "revision": "1" }),
        );
        written.note(
            "content.update",
            &json!({ "id": "hidden", "revision": null }),
        );
        written.note("menu.add", &json!({ "id": "c" }));
        let stands = |tool: &str, id: &str, basis: &str| {
            let now = Proposal {
                output: json!({ "id": id }),
                text: vec![],
                basis: basis.to_owned(),
            };
            written.stands(tool, &now)
        };
        assert!(stands("content.publish", "a", "revision 1"));
        assert!(!stands("content.publish", "a", "revision 2"));
        assert!(!stands("content.publish", "hidden", "revision 1"));
        assert!(stands("content.publish", "b", "revision 7"));
        assert!(stands("menu.update", "c", "anything"));
    }
}
