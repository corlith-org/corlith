//! What the model's calls come to ([`Workbench`]): a reading tool is run through the ordinary
//! executor and its answer labelled with what it holds; a changing tool is checked and written
//! down.
//!
//! The check of a step is made as the person, so whether it passed may tell of drafts and of how
//! the site is built. A model that may not have all of that gets the same words whatever the
//! check found ([`Bench::noted`]), and the step stands in the plan, where its person reads what
//! is wrong with it. In the same way a reader without drafts is told of one that is hidden what
//! it is told of one that is not there.

use std::collections::BTreeSet;

use async_trait::async_trait;
use corlith_ai::site_assistant::{Answer, SiteAssistant, Workbench};
use corlith_auth::Principal;
use corlith_core::settings::DataClass;
use corlith_core::{Error, msg};
use corlith_media::Visibility;
use corlith_tools::Flags;
use serde_json::Value;
use uuid::Uuid;

use super::offer::{Holds, Offer, classes, offer};
use super::plan::{self, Check, MAX_INPUT_BYTES, MAX_STEPS, Progress, Step};
use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::tools::Invoker;

/// A turn's workbench: whom it works for, and the steps written down in this turn.
pub(super) struct Bench<'a> {
    pub ctx: &'a AppContext,
    pub model: &'a SiteAssistant,
    pub invoker: &'a Invoker,
    /// A visitor who is not signed in: whom published content is read as.
    pub visitor: Principal,
    pub steps: Vec<Step>,
}

fn refused(text: impl Into<String>) -> Answer {
    Answer {
        text: text.into(),
        refused: true,
        holds: BTreeSet::new(),
    }
}

/// What a model without drafts is told of an item it cannot read, whatever the reason.
const NO_SUCH_ITEM: &str = "Refused: there is no such published item for a visitor to see.";

/// Take the items a visitor may not see out of `output`, and out of every item who owns it: an
/// account's name is personal data, which no answer here is said to hold.
fn withheld(output: &mut Value, unpublished: bool) {
    let hidden = |item: &Value| !unpublished && item["published"] != Value::Bool(true);
    let strip = |item: &mut Value| {
        if let Some(item) = item.as_object_mut() {
            item.remove("owner");
        }
    };
    if let Some(items) = output.get_mut("items").and_then(Value::as_array_mut) {
        items.retain(|item| !hidden(item));
        items.iter_mut().for_each(strip);
    } else if hidden(output) {
        *output = Value::Null;
    } else {
        strip(output);
    }
}

/// The words a person writes about a file, where an item holds one.
const ABOUT_A_FILE: [&str; 3] = ["alt", "title", "description"];

/// Every object of `value` that names a file (`{"file_id": …}`), however deep, with its id.
fn files_named(
    value: &mut Value,
    take: &mut impl FnMut(Uuid, &mut serde_json::Map<String, Value>),
) {
    match value {
        Value::Object(map) => {
            if let Some(id) = map.get("file_id").and_then(Value::as_str)
                && let Ok(id) = Uuid::try_parse(id)
            {
                take(id, map);
            }
            map.values_mut().for_each(|value| files_named(value, take));
        }
        Value::Array(values) => values.iter_mut().for_each(|value| files_named(value, take)),
        _ => {}
    }
}

impl Bench<'_> {
    /// What items say of their private files may name people, as the names in the library do
    /// (eightieth review BU8): a model that may have personal data is told it, and the answer is
    /// said to hold that; any other is told which file it is and nothing about it. A file that
    /// is not there counts as private.
    async fn private_files(
        &self,
        output: &mut Value,
        classes: &mut BTreeSet<DataClass>,
    ) -> corlith_core::Result<()> {
        let mut named = Vec::new();
        files_named(output, &mut |id, map| {
            if ABOUT_A_FILE.iter().any(|key| map.contains_key(*key)) {
                named.push(id);
            }
        });
        if named.is_empty() {
            return Ok(());
        }
        let public: BTreeSet<Uuid> = self
            .ctx
            .media
            .files()
            .find(&named)
            .await?
            .into_iter()
            .filter(|file| file.visibility == Visibility::Public)
            .map(|file| file.id)
            .collect();
        let personal = self.model.may_receive(DataClass::PersonalData);
        files_named(output, &mut |id, map| {
            if public.contains(&id) || !ABOUT_A_FILE.iter().any(|key| map.contains_key(*key)) {
                return;
            }
            if personal {
                classes.insert(DataClass::PersonalData);
            } else {
                map.retain(|key, _| !ABOUT_A_FILE.contains(&key.as_str()));
            }
        });
        Ok(())
    }

    fn may_have(&self, classes: &BTreeSet<DataClass>) -> bool {
        classes.iter().all(|class| self.model.may_receive(*class))
    }

    /// The answer for step `number`, which is written down: what `check` found, for a model that
    /// may have everything the check may have `read`; for any other one text whatever it found.
    fn noted(&self, number: usize, check: &Check, read: BTreeSet<DataClass>) -> Answer {
        if !self.may_have(&read) {
            return Answer {
                text: format!(
                    "Written down as step {number}. Whether it fits the site is checked and shown \
                     to the person. You are not told, because the site's settings keep its \
                     configuration from you, or its unpublished items."
                ),
                refused: false,
                holds: BTreeSet::new(),
            };
        }
        let (text, refused) = match check {
            Check::Refused { why } => (format!("Refused: {why}"), true),
            Check::Ready { .. } => (format!("Accepted as step {number}."), false),
            Check::Later => (
                format!(
                    "Accepted as step {number}. It depends on an earlier step, so it is checked \
                     when the plan is carried out."
                ),
                false,
            ),
        };
        Answer {
            text,
            refused,
            holds: read,
        }
    }

    /// `text` about the site's own state: said to a model that may have configuration, and to
    /// any other only that it did not work.
    /// `read` is what else the refusal may hold.
    fn about_the_site(&self, text: String, mut read: BTreeSet<DataClass>) -> Answer {
        if self.model.may_receive(DataClass::Configuration) {
            read.insert(DataClass::Configuration);
            Answer {
                text,
                refused: true,
                holds: read,
            }
        } else {
            refused(
                "Refused: it does not fit the site as it is. You are not told more, because the \
                 site's settings keep its configuration from you.",
            )
        }
    }
}

#[async_trait]
impl Workbench for Bench<'_> {
    async fn read(&mut self, tool: &str, input: Value) -> Answer {
        let Some(Offer::Read(holds)) = offer(tool) else {
            return refused("There is no such tool.");
        };
        let Some(mut classes) = classes(self.model, holds) else {
            return refused("The site's settings keep this from you.");
        };
        let unpublished = classes.contains(&DataClass::UnpublishedContent);
        let reader = match holds {
            Holds::Content if !unpublished => Invoker::visiting(&self.visitor),
            Holds::Library => self
                .invoker
                .telling_a_model(classes.contains(&DataClass::PersonalData)),
            Holds::Content | Holds::Configuration => self.invoker.clone(),
        };
        let run: Boxed<'_, _> = Box::pin(crate::tools::run(
            self.ctx,
            &reader,
            tool,
            input,
            Flags::default(),
        ));
        let ran = run.await;
        match ran {
            Ok(mut ran) => {
                if holds == Holds::Content {
                    withheld(&mut ran.output, unpublished);
                }
                if ran.output.is_null() {
                    return refused(NO_SUCH_ITEM);
                }
                if holds == Holds::Content
                    && let Err(error) = self.private_files(&mut ran.output, &mut classes).await
                {
                    tracing::warn!(%error, tool, "the site assistant could not read");
                    return refused("Refused: the site could not read it now.");
                }
                Answer {
                    text: ran.output.to_string(),
                    refused: false,
                    holds: classes,
                }
            }
            Err(error) if plan::own_fault(&error) => {
                tracing::warn!(%error, tool, "the site assistant could not read");
                refused("Refused: the site could not read it now.")
            }
            Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated)
                if holds == Holds::Content && !unpublished =>
            {
                refused(NO_SUCH_ITEM)
            }
            Err(error) => self.about_the_site(format!("Refused: {error}"), classes),
        }
    }

    async fn propose(&mut self, tool: &str, input: Value) -> Answer {
        if !offer(tool).is_some_and(Offer::is_step) {
            return refused("There is no such tool.");
        }
        if self.steps.len() >= MAX_STEPS {
            return refused(format!(
                "Refused: a plan has at most {MAX_STEPS} steps. Finish with an explanation."
            ));
        }
        if input.to_string().len() > MAX_INPUT_BYTES {
            return refused(format!(
                "Refused: the input of a step has at most {MAX_INPUT_BYTES} bytes."
            ));
        }
        // What is wrong with the input's form is told in words of the input and the tool alone.
        let formed =
            crate::tools::registry().and_then(|tools| tools.check_input(tool, input.clone()));
        if let Err(error) = formed {
            return refused(format!("Refused: {error}"));
        }
        let read = plan::reads(&self.steps, tool, &input);
        let checking: Boxed<'_, _> = Box::pin(plan::checked(
            self.ctx,
            self.invoker,
            &self.steps,
            tool,
            &input,
        ));
        let check = match checking.await {
            Ok(check) => check,
            Err(error) => {
                tracing::warn!(%error, tool, "a drafted step could not be checked");
                if self.may_have(&read) {
                    return refused("Refused: the site could not check it now.");
                }
                // It may fail so for an item that is there and for none that is not.
                Check::Refused {
                    why: plan::said(msg!("kernel-site-assistant-fault")),
                }
            }
        };
        let answer = self.noted(self.steps.len() + 1, &check, read);
        if answer.refused {
            return answer;
        }
        self.steps.push(Step {
            tool: tool.to_owned(),
            input,
            check,
            progress: Progress::Waiting,
            confirmed: false,
        });
        answer
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn unpublished_items_and_owners_are_taken_out() {
        let item = |published: bool| json!({ "title": "t", "published": published, "owner": "ada", "fields": { "owner": "f" } });
        let mut page = json!({ "items": [item(true), item(false)], "next_cursor": null });
        withheld(&mut page, false);
        assert_eq!(
            page["items"],
            json!([{ "title": "t", "published": true, "fields": { "owner": "f" } }])
        );
        let mut page = json!({ "items": [item(true), item(false)] });
        withheld(&mut page, true);
        assert_eq!(page["items"].as_array().map(Vec::len), Some(2));
        assert!(!page.to_string().contains("ada"));
        let mut one = item(false);
        withheld(&mut one, false);
        assert_eq!(one, Value::Null);
        let mut one = item(true);
        withheld(&mut one, false);
        assert_eq!(one["owner"], Value::Null);
        assert_eq!(one["title"], "t");
    }
}
