//! A plugin's document made ready to be drawn for one visitor: its links are addresses of this
//! site, its rich text is rendered and sanitised, and each form and action has its ticket.
//!
//! Called after every cache: what it adds belongs to one response.

use corlith_core::{Error, Identifier, Result};
use corlith_plugin::ui::{
    Form, FormField, FormMethod, Grid, Input, Schedule, SelectOption, UiDocument, icon,
};
use corlith_text::escape;
use serde_json::{Map, Value, json};

use super::addresses::Addresses;
use super::tickets::{self, Confirm, Issuer};
use crate::context::AppContext;
use crate::plugin_visitors::challenge::{self, Challenge};

/// Where a document is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// On the site.
    ToVisitors,
    /// In the administration, where a form may also ask for an account or a connection.
    InAdministration,
}

/// The nodes with nothing of their own to prepare but links; what is inside them is prepared.
/// Every other node is named in [`Drawing::draw`], and one that is in neither is refused: a new
/// node never goes out without its tickets.
const PLAIN: &[&str] = &[
    "heading",
    "text",
    "key_value",
    "notice",
    "link",
    "section",
    "image",
    "quote",
    "thread",
    "gallery",
    "button",
    "badge",
    "rating",
    "progress",
    "chart",
    "list",
    "columns",
    "tabs",
    "accordion",
    "calendar",
    "map_link",
    "empty",
    "pagination",
    "countdown",
    "copy",
    "popup",
    "bar",
    "steps",
    "region",
    "updates",
    "answer",
    "slides",
    "pdf",
    "audio",
    "compare",
    "map",
    "floating",
    "pictures",
];

/// The text format rich text is rendered with; without it, rich text is shown as plain text.
const RICH_TEXT_FORMAT: &str = "basic";

/// The lines of the icon `map` names, beside its name.
fn drawn(map: &mut Map<String, Value>) {
    if let Some(lines) = map.get("icon").and_then(Value::as_str).and_then(icon) {
        map.insert("lines".into(), lines.into());
    }
}

/// The same for each of the links of `map`.
fn row(map: &mut Map<String, Value>) {
    let links = map.get_mut("links").and_then(Value::as_array_mut);
    for link in links.into_iter().flatten() {
        if let Value::Object(link) = link {
            drawn(link);
        }
    }
}

struct Drawing<'a> {
    ctx: &'a AppContext,
    plugin: &'a Identifier,
    issuer: Issuer<'a>,
    addresses: &'a Addresses,
    language: String,
    languages: crate::language::LanguageSettings,
}

/// `#` and an anchor of the page a document is on, as `page.outline` tells them.
fn is_heading_of_the_page(href: &str) -> bool {
    href.strip_prefix("#text-").is_some_and(|anchor| {
        (1..=80).contains(&anchor.len())
            && anchor
                .bytes()
                .all(|b| b == b'-' || b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

impl Drawing<'_> {
    /// The link at `key` of `map` as an address of this site. `posts`: it is sent to, which
    /// only the plugin's own address takes.
    fn readdress(&self, map: &mut Map<String, Value>, key: &str, posts: bool) {
        let Some(Value::String(href)) = map.get(key) else {
            return;
        };
        if href.starts_with("https://")
            || corlith_plugin::ui::is_contact(href)
            || (!posts && is_heading_of_the_page(href))
        {
            return;
        }
        let site = if posts {
            super::addresses::own(self.plugin, href)
        } else {
            self.addresses.href(self.plugin, href)
        };
        let address = self.languages.localized_path(&self.language, &site);
        map.insert(key.to_owned(), Value::String(address));
    }

    /// The question that goes with the form `name` sent to `action`, if its route wants one. It
    /// is good once, so the page that shows it is not used again.
    async fn challenge(
        &self,
        map: &mut Map<String, Value>,
        action: &str,
        name: &str,
    ) -> Result<()> {
        let path = tickets::below(action, self.issuer.mount);
        if let Some(challenge) = challenge::ask(self.ctx, self.plugin, path, name).await? {
            super::Reuse::forbid();
            let shown = serde_json::to_value(challenge).map_err(Error::internal)?;
            map.insert("challenge".into(), shown);
        }
        Ok(())
    }

    async fn form(&self, map: &mut Map<String, Value>) -> Result<()> {
        let mut plain = map.clone();
        plain.remove("type");
        let form: Form = serde_json::from_value(Value::Object(plain)).map_err(Error::internal)?;
        let key = tickets::form_key(self.plugin, &form);
        if form.method == FormMethod::Post {
            map.insert("ticket".into(), self.issuer.form(&form)?.into());
            self.challenge(map, &form.action, &key).await?;
        }
        map.insert("key".into(), key.into());
        self.readdress(map, "action", form.method == FormMethod::Post);
        self.fields(map.get_mut("fields"));
        Ok(())
    }

    /// The links in the words of `fields`, and the lines of the icons beside their options.
    fn fields(&self, fields: Option<&mut Value>) {
        for field in fields.and_then(Value::as_array_mut).into_iter().flatten() {
            let links = field.get_mut("links").and_then(Value::as_array_mut);
            for link in links.into_iter().flatten() {
                if let Value::Object(link) = link {
                    self.readdress(link, "href", false);
                }
            }
            let marks = field.get_mut("marks").and_then(Value::as_object_mut);
            for mark in marks.into_iter().flat_map(Map::values_mut) {
                if let Value::Object(mark) = mark {
                    drawn(mark);
                }
            }
            self.fields(field.pointer_mut("/input/fields"));
        }
    }

    /// The buttons of a row or of the selected rows. `form`: what is sent with them.
    fn actions(&self, actions: Option<&mut Value>, form: Option<&Form>) -> Result<()> {
        for action in actions.and_then(Value::as_array_mut).into_iter().flatten() {
            let Value::Object(map) = action else {
                continue;
            };
            let text = |key: &str| map.get(key).and_then(Value::as_str).map(str::to_owned);
            let danger = map.get("danger").and_then(Value::as_bool) == Some(true);
            // What cannot be taken back is asked about, whether the plugin has words for it or not.
            let asks = text("confirm").or_else(|| danger.then(String::new));
            let confirm = asks.map(|asks| Confirm {
                text: asks,
                label: text("label").unwrap_or_default(),
                danger,
            });
            let target = text("action").unwrap_or_default();
            let ticket = self.issuer.action(&target, confirm, form.cloned())?;
            map.insert("ticket".into(), ticket.into());
            self.readdress(map, "action", true);
        }
        Ok(())
    }

    fn table(&self, map: &mut Map<String, Value>) -> Result<()> {
        for row in map
            .get_mut("actions")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            self.actions(Some(row), None)?;
        }
        let Some(Value::Object(bulk)) = map.get_mut("bulk") else {
            return Ok(());
        };
        // The rows that can be chosen are those of the table.
        let ids = bulk.get("ids").and_then(Value::as_array);
        let options = ids
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| SelectOption {
                value: id.to_owned(),
                label: String::new(),
            })
            .collect();
        let field = bulk
            .get("field")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let chosen = Input::Checkboxes {
            options,
            values: Vec::new(),
        };
        let form = Form::new("", "").with(FormField::new(field, "", chosen).required());
        self.actions(bulk.get_mut("actions"), Some(&form))
    }

    async fn grid(&self, map: &mut Map<String, Value>) -> Result<()> {
        let mut plain = map.clone();
        plain.remove("type");
        let grid: Grid = serde_json::from_value(Value::Object(plain)).map_err(Error::internal)?;
        map.insert("ticket".into(), self.issuer.grid(&grid)?.into());
        let key = tickets::grid_key(self.plugin, &grid);
        self.challenge(map, &grid.action, &key).await?;
        map.insert("key".into(), key.into());
        self.readdress(map, "action", true);
        Ok(())
    }

    /// A ticket for each entry that can be moved: that entry, to a time (or to a day, if it is
    /// whole days), in one of the lanes.
    fn schedule(&self, map: &mut Map<String, Value>) -> Result<()> {
        let mut plain = map.clone();
        plain.remove("type");
        let schedule: Schedule =
            serde_json::from_value(Value::Object(plain)).map_err(Error::internal)?;
        let Some(moves) = &schedule.moves else {
            return Ok(());
        };
        let one_of = |values: &[String]| Input::Select {
            options: values
                .iter()
                .map(|value| SelectOption {
                    value: value.clone(),
                    label: String::new(),
                })
                .collect(),
            value: None,
        };
        let shown = map.get_mut("entries").and_then(Value::as_array_mut);
        for (entry, shown) in schedule.entries.iter().zip(shown.into_iter().flatten()) {
            let moment = || {
                if entry.starts.contains('T') {
                    Input::Datetime {
                        value: String::new(),
                    }
                } else {
                    Input::Date {
                        value: String::new(),
                        min: None,
                        max: None,
                    }
                }
            };
            let id = one_of(std::slice::from_ref(&entry.id));
            let mut form = Form::new("", "")
                .with(FormField::new("id", "", id).required())
                .with(FormField::new("starts", "", moment()).required())
                .field("ends", "", moment());
            if !schedule.lanes.is_empty() {
                form = form.field("lane", "", one_of(&schedule.lanes));
            }
            let ticket = self.issuer.action(moves, None, Some(form))?;
            if let Value::Object(shown) = shown {
                shown.insert("ticket".into(), ticket.into());
            }
        }
        self.readdress(map, "moves", true);
        Ok(())
    }

    async fn rich_text(&self, map: &mut Map<String, Value>, by_visitor: bool) -> Result<()> {
        let text = map.get("text").and_then(Value::as_str).unwrap_or_default();
        let html = if self.ctx.text.format(RICH_TEXT_FORMAT).await.is_ok() {
            let written = corlith_entity::FormattedText {
                value: text.to_owned(),
                format: Identifier::new(RICH_TEXT_FORMAT)?,
            };
            if by_visitor {
                self.ctx.text.render_of_visitor(&written).await
            } else {
                self.ctx.text.render(&written).await
            }
        } else {
            escape(text)
        };
        let html = serde_json::to_value(html).map_err(Error::internal)?;
        map.insert("html".into(), html);
        Ok(())
    }

    /// A film of an outside service an administrator allowed: what plays it here. Any other stays
    /// a link.
    async fn video(&self, map: &mut Map<String, Value>) -> Result<()> {
        let address = map.get("src").and_then(Value::as_str).unwrap_or_default();
        if let Some(film) = crate::films::shown(self.ctx, address).await? {
            map.insert("film".into(), film);
        }
        Ok(())
    }

    /// Every node below `value`, each object once. Not recursive, so that it can wait for the
    /// text service without a box per level. What is in a `thread` people of the site wrote.
    async fn draw(&self, value: &mut Value) -> Result<()> {
        let mut waiting = vec![(value, false)];
        while let Some((value, by_visitor)) = waiting.pop() {
            match value {
                Value::Array(items) => {
                    waiting.extend(items.iter_mut().map(|item| (item, by_visitor)));
                }
                Value::Object(map) => {
                    match map.get("type").and_then(Value::as_str) {
                        Some("form") if map.contains_key(super::secrets::WITHHELD) => continue,
                        Some("form") => {
                            self.form(map).await?;
                            continue;
                        }
                        Some("table") => {
                            self.table(map)?;
                            continue;
                        }
                        Some("rich_text") => {
                            self.rich_text(map, by_visitor).await?;
                            continue;
                        }
                        Some("grid") => {
                            self.grid(map).await?;
                            continue;
                        }
                        Some("schedule") => self.schedule(map)?,
                        Some("video") => self.video(map).await?,
                        Some("icon") => drawn(map),
                        Some("links" | "person") => row(map),
                        // The other package's (`pieces::place`): nothing in here is this one's.
                        Some("piece") => continue,
                        Some(plain) if PLAIN.contains(&plain) => {}
                        Some(other) => {
                            return Err(Error::internal(format!("nothing prepares a `{other}`")));
                        }
                        None => {}
                    }
                    let by_visitor =
                        by_visitor || map.get("type").and_then(Value::as_str) == Some("thread");
                    for key in ["href", "previous", "next"] {
                        self.readdress(map, key, false);
                    }
                    waiting.extend(map.values_mut().map(|value| (value, by_visitor)));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// `document` of `plugin` as the frontend draws it for the account `account`. A form that
/// asks for a secret is not shown.
pub async fn prepare(
    ctx: &AppContext,
    plugin: &Identifier,
    account: Option<uuid::Uuid>,
    document: &UiDocument,
    shown: Shown,
) -> Result<Value> {
    let mut value = serde_json::to_value(document).map_err(Error::internal)?;
    super::secrets::withhold_forms(plugin, &mut value, shown)?;
    if shown == Shown::ToVisitors {
        super::secrets::check_for_visitors(plugin, &value)?;
    }
    let key = tickets::key(ctx).await?;
    let mount = corlith_plugin::manifest::mount_for(plugin);
    let in_use = super::addresses::current(ctx).await?;
    let (language, languages) = crate::language::translation::now(ctx).await?;
    let drawing = Drawing {
        ctx,
        plugin,
        issuer: Issuer {
            key: &key,
            plugin,
            mount: &mount,
            account: account.map(|id| id.to_string()),
            now: ctx.clock.now().timestamp(),
        },
        addresses: &in_use.addresses,
        language,
        languages,
    };
    if let Some(body) = value.get_mut("body") {
        drawing.draw(body).await?;
    }
    if let Value::Object(document) = &mut value {
        document.insert("words".into(), super::words::current());
    }
    Ok(value)
}

/// The page that asks before an action is done: drawn by the host, sent back to `action` with the
/// same `ticket` and what was chosen. `challenge`: the question to answer with it, if any.
pub(super) fn confirmation(
    confirm: &Confirm,
    action: &str,
    ticket: &str,
    values: &[(String, String)],
    challenge: Option<&Challenge>,
    back: &str,
) -> Value {
    json!({
        "version": corlith_plugin::ui::UI_VERSION,
        "title": confirm.label,
        "words": super::words::current(),
        "body": [{
            "type": "confirm",
            "text": confirm.text,
            "label": confirm.label,
            "danger": confirm.danger,
            "back": back,
            "action": action,
            "ticket": ticket,
            "challenge": challenge,
            "values": values
                .iter()
                .filter(|(name, _)| !name.starts_with('_'))
                .collect::<Vec<_>>(),
        }],
    })
}
