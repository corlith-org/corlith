//! Content as interface 0.3 gives it to packages: reading and writing items, in the package's
//! own name or in that of the person whose request it answers, translations, the order of
//! items, preview links, what a visitor may see, and the content types a package brings.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::records::{MAX_IN_VALUES, Op, is_name, is_time, unix_seconds};
use crate::services::{ServiceError, check_block, check_key, check_line};

/// Most items one query returns, one order sets and one `can-view` asks about.
pub const MAX_ITEMS: usize = 100;
/// Most conditions of one query, and terms of one.
pub const MAX_ITEM_CONDITIONS: usize = 16;
/// Largest formatted text of one field.
pub const MAX_TEXT_BYTES: usize = 200_000;
/// Longest a preview link works.
pub const MAX_PREVIEW_DAYS: i64 = 90;
/// Most fields of a content type, and options of one of them.
pub const MAX_TYPE_FIELDS: usize = 50;
pub const MAX_TYPE_OPTIONS: usize = 100;

type Checked<T = ()> = Result<T, ServiceError>;

fn invalid<T>(message: impl Into<String>) -> Checked<T> {
    Err(ServiceError::invalid(message))
}

fn check_name(what: &str, name: &str) -> Checked {
    if is_name(name) {
        Ok(())
    } else {
        invalid(format!("{what} is not a name"))
    }
}

/// `en`, `pt-br`.
pub(crate) fn check_language(language: &str) -> Checked {
    let ok = (2..=12).contains(&language.len())
        && language
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        invalid("not a language code")
    }
}

/// A moment that lies ahead of `now` (seconds since 1970) by at most `days`.
pub fn check_until(what: &str, until: &str, now: i64, days: i64) -> Checked {
    match unix_seconds(until) {
        None => invalid(format!("{what} is written `YYYY-MM-DDTHH:MM:SSZ`")),
        Some(end) if end > now && end - now <= days * 24 * 60 * 60 => Ok(()),
        Some(_) => invalid(format!("{what} lies ahead, by at most {days} days")),
    }
}

/// What every package may know of the site (`site-info`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteInfo {
    pub name: String,
    /// `https://example.org`, without a final `/`.
    pub address: String,
    /// The first is the site's own.
    pub languages: Vec<String>,
    /// `Europe/Paris`.
    pub time_zone: String,
    /// How the site writes a date.
    #[serde(default)]
    pub date_format: String,
    /// Three capital letters, if the site has chosen one.
    #[serde(default)]
    pub currency: Option<String>,
}

/// An item of the site, as a package names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRef {
    pub entity_type: String,
    pub id: String,
}

impl ItemRef {
    pub fn new(entity_type: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            entity_type: entity_type.into(),
            id: id.into(),
        }
    }

    pub fn check(&self) -> Checked {
        check_name("the entity type", &self.entity_type)?;
        check_key("the item's id", &self.id)
    }
}

/// Whether `items` may be asked about: 1 to [`MAX_ITEMS`].
pub fn check_items(items: &[ItemRef]) -> Checked {
    if !(1..=MAX_ITEMS).contains(&items.len()) {
        return invalid(format!("1 to {MAX_ITEMS} items"));
    }
    items.iter().try_for_each(ItemRef::check)
}

/// `from` and `to` are [`is_time`] texts; either may be left out. `to` is exclusive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeRange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl TimeRange {
    fn check(&self, what: &str) -> Checked {
        let ends = [&self.from, &self.to];
        if ends
            .iter()
            .any(|end| end.as_ref().is_some_and(|end| !is_time(end)))
        {
            return invalid(format!("{what}: times are written `YYYY-MM-DDTHH:MM:SSZ`"));
        }
        match (&self.from, &self.to) {
            (Some(from), Some(to)) if from >= to => {
                invalid(format!("{what} ends before it starts"))
            }
            _ => Ok(()),
        }
    }
}

/// A condition on one of the subtype's declared fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldCondition {
    pub field: String,
    pub op: Op,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub value: Value,
}

impl FieldCondition {
    fn check(&self) -> Checked {
        check_name("a condition's field", &self.field)?;
        let plain = |value: &Value| match value {
            Value::String(text) => text.len() <= crate::services::MAX_LINE_BYTES,
            Value::Number(_) | Value::Bool(_) => true,
            _ => false,
        };
        let fits = match self.op {
            Op::Missing | Op::Present => self.value.is_null(),
            Op::In => self
                .value
                .as_array()
                .is_some_and(|values| values.len() <= MAX_IN_VALUES && values.iter().all(plain)),
            Op::StartsWith => self.value.is_string() && plain(&self.value),
            _ => plain(&self.value),
        };
        if fits {
            Ok(())
        } else {
            invalid(format!(
                "the condition on `{}` has an unusable value",
                self.field
            ))
        }
    }
}

/// How a query's items are ordered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum ItemOrder {
    Title {},
    Created {},
    Changed {},
    /// The order set by hand in one of the package's own lists (`order-set`).
    Position {
        list: String,
    },
    Field {
        field: String,
    },
}

/// Which items `content-query` returns. Everything given must hold.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ItemQuery {
    /// Only what the person whose request this is may see, as they see it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_visitor: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtypes: Vec<String>,
    /// Published or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_contains: Option<String>,
    /// An account id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Term ids: the item has all of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<TimeRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<TimeRange>,
    /// A review stage of the content type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldCondition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<ItemOrder>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub descending: bool,
    /// 1 to [`MAX_ITEMS`]; 50 when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// [`ItemPage::next`] of the page before, of the same query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl ItemQuery {
    pub fn check(&self) -> Checked {
        for name in self.subtypes.iter().chain(&self.stage) {
            check_name("a subtype or stage", name)?;
        }
        if self.subtypes.len() > MAX_ITEM_CONDITIONS
            || self.terms.len() > MAX_ITEM_CONDITIONS
            || self.fields.len() > MAX_ITEM_CONDITIONS
        {
            return invalid(format!("at most {MAX_ITEM_CONDITIONS} of each condition"));
        }
        for id in self.terms.iter().chain(&self.author) {
            check_key("an id", id)?;
        }
        check_line(
            "the title",
            self.title_contains.as_deref().unwrap_or_default(),
            false,
        )?;
        for (what, range) in [("created", &self.created), ("changed", &self.changed)] {
            range.as_ref().map_or(Ok(()), |range| range.check(what))?;
        }
        self.language.as_deref().map_or(Ok(()), check_language)?;
        self.fields.iter().try_for_each(FieldCondition::check)?;
        if let Some(ItemOrder::Position { list: name } | ItemOrder::Field { field: name }) =
            &self.order
        {
            check_name("the order", name)?;
        }
        if self
            .limit
            .is_some_and(|limit| !(1..=MAX_ITEMS as u32).contains(&limit))
        {
            return invalid(format!("limit is 1 to {MAX_ITEMS}"));
        }
        if let Some(cursor) = &self.cursor {
            check_key("the cursor", cursor)?;
        }
        Ok(())
    }
}

/// Whether `path` can be the address of an item: a path of this site, without a query.
pub fn check_item_path(path: &str) -> Checked {
    let plain = path.len() <= 1_000
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['?', '#', '\\'])
        && !path.chars().any(char::is_control);
    if plain {
        Ok(())
    } else {
        invalid("an address is a path of this site, without `?` and `#`")
    }
}

/// One page of items, each as `entity-get` gives it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemPage {
    pub items: Vec<Value>,
    #[serde(default)]
    pub next: Option<String>,
}

/// Formatted text. The host holds it to a format's rules and sanitises it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormattedValue {
    pub text: String,
    /// Only with `as_visitor`, and only a format that person may use. Otherwise the text is in
    /// the format the administrator chose for this package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

/// Most formatted texts of one field in one save.
pub const MAX_TEXTS: usize = 100;

fn check_fields(
    fields: &BTreeMap<String, Value>,
    texts: &BTreeMap<String, FormattedValue>,
    lists: &BTreeMap<String, Vec<FormattedValue>>,
    as_visitor: bool,
) -> Checked {
    for (name, value) in fields {
        check_name("a field", name)?;
        // Formatted text written as a plain value would choose its own format.
        let formatted =
            |value: &Value| value.get("format").is_some() && value.get("value").is_some();
        let hidden = value
            .as_array()
            .is_some_and(|values| values.iter().any(formatted));
        if formatted(value) || hidden {
            return invalid(format!("formatted text of `{name}` goes into `texts`"));
        }
    }
    for (name, values) in lists {
        check_name("a field", name)?;
        if fields.contains_key(name) || texts.contains_key(name) {
            return invalid(format!("`{name}` is given twice"));
        }
        if values.len() > MAX_TEXTS {
            return Err(ServiceError::too_large(format!(
                "a field takes at most {MAX_TEXTS} texts"
            )));
        }
    }
    for name in texts.keys() {
        check_name("a field", name)?;
        if fields.contains_key(name) {
            return invalid(format!("`{name}` is given twice"));
        }
    }
    for value in texts.values().chain(lists.values().flatten()) {
        if value.text.len() > MAX_TEXT_BYTES {
            return Err(ServiceError::too_large(format!(
                "a formatted text is at most {MAX_TEXT_BYTES} bytes"
            )));
        }
        match &value.format {
            Some(_) if !as_visitor => {
                return invalid("only the person who writes can choose a format");
            }
            Some(format) => check_name("the format", format)?,
            None => {}
        }
    }
    Ok(())
}

/// What `content-save` creates (`id` left out) or changes. What is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ItemSave {
    /// Written by the person whose request this is: with their rights, their formats, their
    /// stages and their access to each field, and never more than the package's own grant.
    /// The revision names both.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_visitor: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The revision the change is based on; `conflict` if there is a newer one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Needed for a new item, and only there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, FormattedValue>,
    /// Every text of a field that holds several, in their order: they take the place of those
    /// there are. A field is here or in `texts`, never in both.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub text_lists: BTreeMap<String, Vec<FormattedValue>>,
    /// Composition fields; only with `as_visitor`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub compositions: BTreeMap<String, Value>,
    /// When it was made (`content:dates`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// When it is published and taken back by itself (`content:dates`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unpublish_at: Option<String>,
    /// Ask for a move to this review stage; the stage set decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

impl ItemSave {
    /// Whether it names a date, which needs `content:dates`.
    pub fn sets_dates(&self) -> bool {
        self.created.is_some() || self.publish_at.is_some() || self.unpublish_at.is_some()
    }

    pub fn check(&self) -> Checked {
        match (&self.id, &self.subtype, &self.title) {
            (Some(id), None, _) => check_key("the item's id", id)?,
            (None, Some(subtype), Some(_)) if self.revision.is_none() => {
                check_name("the subtype", subtype)?;
            }
            _ => {
                return invalid("a new item has a subtype and a title; another has its id");
            }
        }
        if let Some(revision) = &self.revision {
            check_key("the revision", revision)?;
        }
        if let Some(title) = &self.title {
            check_line("the title", title, true)?;
        }
        self.language.as_deref().map_or(Ok(()), check_language)?;
        check_fields(&self.fields, &self.texts, &self.text_lists, self.as_visitor)?;
        if !self.compositions.is_empty() && !self.as_visitor {
            return invalid("a composition is written by a person");
        }
        for name in self.compositions.keys() {
            check_name("a field", name)?;
            if self.fields.contains_key(name)
                || self.texts.contains_key(name)
                || self.text_lists.contains_key(name)
            {
                return invalid(format!("`{name}` is given twice"));
            }
        }
        let dates = [&self.created, &self.publish_at, &self.unpublish_at];
        if dates.into_iter().flatten().any(|date| !is_time(date)) {
            return invalid("a date is written `YYYY-MM-DDTHH:MM:SSZ`");
        }
        if let (Some(from), Some(to)) = (&self.publish_at, &self.unpublish_at)
            && from >= to
        {
            return invalid("the item is taken back before it is published");
        }
        self.stage
            .as_deref()
            .map_or(Ok(()), |stage| check_name("the stage", stage))
    }
}

/// One item read or deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ItemOptions {
    /// As the person whose request this is, with their rights.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_visitor: bool,
}

/// A translation of an item (`translation-save`): new, or in place of the one there is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Translation {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_visitor: bool,
    pub language: String,
    pub title: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, FormattedValue>,
    /// Every text of a field that holds several, in their order: they take the place of those
    /// there are. A field is here or in `texts`, never in both.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub text_lists: BTreeMap<String, Vec<FormattedValue>>,
    /// Published at once, which needs `translations:publish`; otherwise a draft.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub publish: bool,
}

impl Translation {
    pub fn check(&self) -> Checked {
        check_language(&self.language)?;
        check_line("the title", &self.title, true)?;
        check_fields(&self.fields, &self.texts, &self.text_lists, self.as_visitor)
    }
}

/// New positions in one of the package's own lists (`order-set`). Another package's list of
/// the same name is another list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub list: String,
    /// By item id. Items with the same position come in the order of their titles.
    pub positions: BTreeMap<String, i32>,
    /// With the rights of the person whose request this is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub as_visitor: bool,
}

impl Order {
    pub fn check(&self) -> Checked {
        check_name("the list", &self.list)?;
        if !(1..=MAX_ITEMS).contains(&self.positions.len()) {
            return invalid(format!("1 to {MAX_ITEMS} positions"));
        }
        let mut ids = self.positions.keys();
        ids.try_for_each(|id| check_key("an item's id", id))
    }
}

/// A signed address that shows one item's latest version (`preview-link`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewLink {
    /// For `preview-withdraw`.
    pub id: String,
    /// On this site, with its signature.
    pub address: String,
    pub until: String,
}

/// A finished page as an anonymous visitor's screen reader finds it (`page-snapshot`). Never
/// its markup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSnapshot {
    pub title: String,
    pub language: String,
    /// In the order of the page.
    pub parts: Vec<PagePart>,
    /// Text and background colours used together, `#rrggbb`.
    #[serde(default)]
    pub colours: Vec<(String, String)>,
    /// Whether the page has more parts than are listed.
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case")]
pub enum PagePart {
    /// `main`, `nav`…
    Landmark {
        role: String,
        label: String,
    },
    Heading {
        level: u8,
        text: String,
    },
    Link {
        text: String,
        href: String,
    },
    /// `alt` is `None` where the page gives none.
    Image {
        src: String,
        alt: Option<String>,
    },
    /// A form field and its label, if it has one.
    Field {
        kind: String,
        label: Option<String>,
    },
}

/// The type of a field of a [`ContentType`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    LongText,
    FormattedText,
    Integer,
    Decimal,
    Boolean,
    Datetime,
    Email,
    Url,
    /// One of `options`.
    List,
    /// Another item: `target` is its entity type.
    EntityReference,
    /// A file of the media library.
    File,
}

/// One `[[content_types.fields]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: FieldKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    /// Any number of values.
    #[serde(default)]
    pub many: bool,
    /// Whether each language has its own value.
    #[serde(default)]
    pub per_language: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// One `[[content_types]]` entry: a subtype of `content` the host makes when the package is
/// enabled, if the site has none of that name, and keeps when it goes. Its items are ordinary
/// content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentType {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub fields: Vec<ContentField>,
    /// The fields shown on an item's own page, and in listings, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub full: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
    /// Address pattern, as an administrator would write it: `/events/{title}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl ContentType {
    /// What is wrong with the declaration, for the manifest check. (The host checks the
    /// address pattern's tokens and that nothing else has the name when it makes the type.)
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let line = |what: &str, text: &str, required: bool| {
            check_line(what, text, required)
                .err()
                .map(|error| error.message)
        };
        problems.extend(line("the label", &self.label, true));
        problems.extend(
            check_block("the description", &self.description)
                .err()
                .map(|e| e.message),
        );
        if self.fields.len() > MAX_TYPE_FIELDS {
            problems.push(format!("at most {MAX_TYPE_FIELDS} fields"));
        }
        let mut names = BTreeSet::new();
        for field in &self.fields {
            let name = &field.name;
            if !is_name(name) || !names.insert(name.as_str()) {
                problems.push(format!("`{name}` is not a field name, or is there twice"));
            }
            problems.extend(line("a field's label", &field.label, true));
            problems.extend(line("a field's description", &field.description, false));
            let mut seen = BTreeSet::new();
            let options_ok = if field.kind == FieldKind::List {
                (1..=MAX_TYPE_OPTIONS).contains(&field.options.len())
                    && field.options.iter().all(|option| {
                        check_line("an option", option, true).is_ok() && seen.insert(option)
                    })
            } else {
                field.options.is_empty()
            };
            if !options_ok {
                problems.push(format!(
                    "`{name}`: a list has options, each once; no other type"
                ));
            }
            let target_ok = match (&field.target, field.kind) {
                (Some(target), FieldKind::EntityReference) => is_name(target),
                (None, kind) => kind != FieldKind::EntityReference,
                (Some(_), _) => false,
            };
            if !target_ok {
                problems.push(format!("`{name}`: a reference has a target; no other type"));
            }
        }
        for shown in [&self.full, &self.summary] {
            let mut seen = BTreeSet::new();
            if !shown
                .iter()
                .all(|name| names.contains(name.as_str()) && seen.insert(name))
            {
                problems.push("only fields of the type are shown, each once".to_owned());
            }
        }
        if let Some(address) = &self.address {
            let plain = address.len() <= 200
                && address.starts_with('/')
                && !address.starts_with("//")
                && !address.contains("..")
                && address.contains('{')
                && !address.starts_with("/{")
                && address
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "/-_{}".contains(c));
            let first = address.split('/').nth(1).unwrap_or_default();
            if !plain || ["admin", "plugins", "api"].contains(&first) {
                problems.push("the address is a pattern such as `/events/{title}`".to_owned());
            }
        }
        problems
    }
}

/// The content of a [`crate::services::MemoryServices`]: enough of the site for the tests of
/// the host and of plugins. It checks what it is given exactly as the host does; whose rights
/// apply is only whether [`hidden`](Self::hidden) counts.
#[derive(Debug, Clone, Default)]
pub struct MemoryContent {
    /// By entity type and id.
    pub items: BTreeMap<(String, String), Value>,
    /// What no visitor may see.
    pub hidden: BTreeSet<ItemRef>,
    /// By address.
    pub addresses: BTreeMap<String, ItemRef>,
    pub site: SiteInfo,
    pub previews: Vec<PreviewLink>,
    /// By list: positions by item id.
    pub orders: BTreeMap<String, BTreeMap<String, i32>>,
    pub snapshots: BTreeMap<ItemRef, PageSnapshot>,
    /// By account: the items it may view, unpublished ones too. An account without an entry is
    /// blocked or gone.
    pub accounts: BTreeMap<String, BTreeSet<ItemRef>>,
    /// Translations written: item and what was written.
    pub translations: Vec<(ItemRef, Translation)>,
    next: u64,
}

impl MemoryContent {
    /// The id of the item of this type at `path`.
    pub fn at(&self, entity_type: &str, path: &str) -> Option<String> {
        let item = self.addresses.get(path)?;
        (item.entity_type == entity_type).then(|| item.id.clone())
    }

    fn sees(&self, as_visitor: bool, entity_type: &str, id: &str) -> bool {
        !as_visitor || !self.hidden.contains(&ItemRef::new(entity_type, id))
    }

    pub fn get(&self, as_visitor: bool, entity_type: &str, id: &str) -> Option<Value> {
        let key = (entity_type.to_owned(), id.to_owned());
        let item = self.items.get(&key).cloned();
        item.filter(|_| self.sees(as_visitor, entity_type, id))
    }

    /// Whether an item is published. One that does not say is not.
    pub fn is_published(item: &Value) -> bool {
        item["status"] == Value::Bool(true)
    }

    /// [`query`](Self::query) as `content:visible` answers it: only what is published and not
    /// [`hidden`](Self::hidden).
    pub fn visible(&self, entity_type: &str, mut query: ItemQuery) -> Checked<ItemPage> {
        query.check()?;
        if query.status == Some(false) {
            return Ok(ItemPage::default());
        }
        query.status = Some(true);
        query.as_visitor = true;
        self.query(entity_type, &query)
    }

    /// Knows `subtypes`, `status`, `title_contains`, `author`, `language`, `stage`, plain
    /// comparisons on fields, and the limit; an order or another condition is not simulated.
    pub fn query(&self, entity_type: &str, query: &ItemQuery) -> Checked<ItemPage> {
        query.check()?;
        let text =
            |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
        let same = |wanted: &Option<String>, item: &Value, key: &str| {
            wanted.is_none() || *wanted == text(item, key)
        };
        let start = match &query.cursor {
            None => 0,
            Some(cursor) => cursor
                .parse::<usize>()
                .map_err(|_| ServiceError::invalid("the cursor is not one this host made"))?,
        };
        let limit = query.limit.unwrap_or(50) as usize;
        let mut items: Vec<Value> = self
            .items
            .iter()
            .filter(|((kind, id), _)| kind == entity_type && self.sees(query.as_visitor, kind, id))
            .map(|(_, item)| item)
            .filter(|item| {
                let title = text(item, "title").unwrap_or_default().to_lowercase();
                let contains = query.title_contains.as_deref().unwrap_or_default();
                title.contains(&contains.to_lowercase())
                    && (query.subtypes.is_empty()
                        || text(item, "subtype").is_some_and(|s| query.subtypes.contains(&s)))
                    && query
                        .status
                        .is_none_or(|status| item["status"] == Value::Bool(status))
                    && same(&query.author, item, "owner_id")
                    && same(&query.language, item, "language")
                    && same(&query.stage, item, "stage")
                    && query.fields.iter().all(|condition| {
                        let found = item.pointer(&format!("/fields/{}", condition.field));
                        match condition.op {
                            Op::Missing => found.is_none_or(Value::is_null),
                            Op::Present => found.is_some_and(|value| !value.is_null()),
                            Op::Eq => found == Some(&condition.value),
                            Op::Ne => found.is_some_and(|value| *value != condition.value),
                            _ => true,
                        }
                    })
            })
            .skip(start)
            .take(limit + 1)
            .cloned()
            .collect();
        let more = items.len() > limit;
        items.truncate(limit);
        Ok(ItemPage {
            items,
            next: more.then(|| (start + limit).to_string()),
        })
    }

    pub fn save(&mut self, entity_type: &str, save: &ItemSave) -> Checked<Value> {
        save.check()?;
        let id = match &save.id {
            Some(id) => id.clone(),
            None => {
                self.next += 1;
                format!("item-{}", self.next)
            }
        };
        let key = (entity_type.to_owned(), id.clone());
        let mut item = match self.get(save.as_visitor, entity_type, &id) {
            Some(item) => item,
            None if save.id.is_none() => serde_json::json!({ "id": id, "fields": {} }),
            None => return Err(ServiceError::not_found("no such item")),
        };
        let mut fields = save.fields.clone();
        fields.extend(save.compositions.clone());
        let formatted = |text: &FormattedValue| {
            let format = text.format.as_deref().unwrap_or("package");
            serde_json::json!({ "value": text.text, "format": format })
        };
        for (name, text) in &save.texts {
            fields.insert(name.clone(), formatted(text));
        }
        for (name, texts) in &save.text_lists {
            fields.insert(name.clone(), texts.iter().map(formatted).collect());
        }
        let plain = [
            ("title", &save.title),
            ("subtype", &save.subtype),
            ("language", &save.language),
            ("created", &save.created),
            ("publish_at", &save.publish_at),
            ("unpublish_at", &save.unpublish_at),
            ("stage", &save.stage),
        ];
        if let Value::Object(object) = &mut item {
            for (key, value) in plain {
                if let Some(value) = value {
                    object.insert(key.to_owned(), Value::from(value.as_str()));
                }
            }
            if let Some(status) = save.status {
                object.insert("status".to_owned(), Value::Bool(status));
            }
            let held = object
                .entry("fields")
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Value::Object(held) = held {
                held.extend(fields);
            }
        }
        self.items.insert(key, item.clone());
        Ok(item)
    }

    pub fn delete(&mut self, as_visitor: bool, entity_type: &str, id: &str) -> Checked {
        if self.get(as_visitor, entity_type, id).is_none() {
            return Err(ServiceError::not_found("no such item"));
        }
        self.items.remove(&(entity_type.to_owned(), id.to_owned()));
        Ok(())
    }

    pub fn translate(&mut self, item: ItemRef, translation: Translation) -> Checked<Value> {
        item.check()?;
        translation.check()?;
        if self
            .get(translation.as_visitor, &item.entity_type, &item.id)
            .is_none()
        {
            return Err(ServiceError::not_found("no such item"));
        }
        let written = serde_json::to_value(&translation)
            .map_err(|error| ServiceError::invalid(error.to_string()))?;
        self.translations.push((item, translation));
        Ok(written)
    }

    pub fn set_order(&mut self, order: &Order) -> Checked {
        order.check()?;
        let list = self.orders.entry(order.list.clone()).or_default();
        list.extend(order.positions.clone());
        Ok(())
    }

    pub fn preview(&mut self, item: &ItemRef, until: &str) -> Checked<PreviewLink> {
        if self.get(false, &item.entity_type, &item.id).is_none() {
            return Err(ServiceError::not_found("no such item"));
        }
        self.next += 1;
        let link = PreviewLink {
            id: format!("preview-{}", self.next),
            address: format!("/preview/{}", self.next),
            until: until.to_owned(),
        };
        self.previews.push(link.clone());
        Ok(link)
    }

    /// Whether there was one.
    pub fn withdraw_preview(&mut self, id: &str) -> bool {
        let before = self.previews.len();
        self.previews.retain(|link| link.id != id);
        self.previews.len() < before
    }

    pub fn can_view(&self, items: &[ItemRef]) -> Checked<Vec<bool>> {
        check_items(items)?;
        let see = |item: &ItemRef| self.get(true, &item.entity_type, &item.id).is_some();
        Ok(items.iter().map(see).collect())
    }

    /// Whether `account` may view `item`; `published`: the package reads only what is.
    pub fn account_sees(
        &self,
        account: &str,
        item: &ItemRef,
        published: bool,
        _latest: bool,
    ) -> bool {
        let stored = self.get(false, &item.entity_type, &item.id);
        let offered = stored.is_some_and(|stored| !published || Self::is_published(&stored));
        offered
            && self
                .accounts
                .get(account)
                .is_some_and(|may| may.contains(item))
    }

    pub fn snapshot(&self, item: &ItemRef) -> Checked<PageSnapshot> {
        self.snapshots
            .get(item)
            .cloned()
            .ok_or_else(|| ServiceError::not_found("no such page"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read<T: serde::de::DeserializeOwned>(value: Value) -> Checked<T> {
        serde_json::from_value(value).map_err(|error| ServiceError::invalid(error.to_string()))
    }

    #[test]
    fn queries_are_checked() {
        let check = |query: Value| read::<ItemQuery>(query).and_then(|query| query.check());
        check(json!({
            "subtypes": ["event"], "author": "7", "terms": ["1"], "language": "pt-br",
            "created": {"from": "2027-01-01T00:00:00Z"}, "stage": "review",
            "fields": [{"field": "starts", "op": "gte", "value": "2027"},
                       {"field": "place", "op": "missing"},
                       {"field": "kind", "op": "in", "value": ["a", 1]}],
            "order": {"by": "position", "list": "front"}, "limit": 100, "as_visitor": true,
        }))
        .expect("valid");
        for bad in [
            json!({"subtypes": ["Event"]}),
            json!({"stage": "x y"}),
            json!({"author": ""}),
            json!({"created": {"from": "2027"}}),
            json!({"created": {"from": "2027-01-02T00:00:00Z", "to": "2027-01-01T00:00:00Z"}}),
            json!({"language": "../en"}),
            json!({"fields": [{"field": "a", "op": "eq", "value": {"$gt": 1}}]}),
            json!({"fields": [{"field": "a", "op": "eq"}]}),
            json!({"fields": [{"field": "a; drop", "op": "missing"}]}),
            json!({"order": {"by": "field", "field": "a.b"}}),
            json!({"order": {"by": "random"}}),
            json!({"limit": 101}),
            json!({"limit": 0}),
            json!({"as_user": "1"}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn saves_are_checked() {
        let check = |save: Value| read::<ItemSave>(save).and_then(|save| save.check());
        for good in [
            json!({"subtype": "event", "title": "A", "fields": {"seats": 3}}),
            json!({"id": "1", "revision": "r", "texts": {"body": {"text": "<p>x</p>"}}}),
            json!({"id": "1", "as_visitor": true, "compositions": {"page": {}},
                   "texts": {"body": {"text": "x", "format": "basic"}}}),
            json!({"id": "1", "publish_at": "2027-01-01T00:00:00Z", "stage": "review"}),
        ] {
            assert_eq!(check(good.clone()), Ok(()), "{good}");
        }
        for bad in [
            json!({"title": "A"}),
            json!({"subtype": "event"}),
            json!({"id": "1", "subtype": "event", "title": "A"}),
            json!({"id": ""}),
            json!({"id": "1", "owner_id": "1"}),
            json!({"id": "1", "title": "a\nb"}),
            json!({"id": "1", "created": "yesterday"}),
            json!({"id": "1", "publish_at": "2027-01-02T00:00:00Z",
                   "unpublish_at": "2027-01-01T00:00:00Z"}),
            // A format of the package's own choice, however it is written.
            json!({"id": "1", "texts": {"body": {"text": "x", "format": "full_html"}}}),
            json!({"id": "1", "fields": {"body": {"value": "x", "format": "full_html"}}}),
            json!({"id": "1", "fields": {"body": [{"value": "x", "format": "full_html"}]}}),
            json!({"id": "1", "fields": {"a": 1}, "texts": {"a": {"text": "x"}}}),
            json!({"id": "1", "compositions": {"page": {}}}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        let large = json!({"id": "1", "texts": {"body": {"text": "x".repeat(MAX_TEXT_BYTES + 1)}}});
        assert_eq!(check(large).expect_err("large").code, "too_large");
    }

    #[test]
    fn times_lie_ahead_and_not_too_far() {
        let now = unix_seconds("2027-01-01T00:00:00Z").expect("a time");
        let check = |until: &str| check_until("the end", until, now, 90);
        check("2027-01-01T00:00:01Z").expect("ahead");
        check("2027-04-01T00:00:00Z").expect("90 days");
        for bad in [
            "2027-01-01T00:00:00Z",
            "2026-12-31T00:00:00Z",
            "2027-04-01T00:00:01Z",
            "9999-01-01T00:00:00Z",
            "2027-02-30T00:00:00Z",
            "",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn content_types_are_checked() {
        let base = json!({
            "name": "event", "label": "Event", "address": "/events/{title}",
            "fields": [
                {"name": "starts", "type": "datetime", "label": "Starts", "required": true},
                {"name": "kind", "type": "list", "label": "Kind", "options": ["a", "b"]},
                {"name": "place", "type": "entity_reference", "label": "Place", "target": "content"},
            ],
            "full": ["starts", "place"], "summary": ["starts"],
        });
        let problems = |change: &dyn Fn(&mut Value)| {
            let mut value = base.clone();
            change(&mut value);
            read::<ContentType>(value).map_or_else(|e| vec![e.message], |kind| kind.problems())
        };
        assert_eq!(problems(&|_| ()), Vec::<String>::new());
        let bad: [&dyn Fn(&mut Value); 13] = [
            &|v| v["label"] = json!(""),
            &|v| v["fields"][0]["type"] = json!("html"),
            &|v| v["fields"][0]["name"] = json!("kind"),
            &|v| v["fields"][0]["options"] = json!(["a"]),
            &|v| v["fields"][0]["target"] = json!("content"),
            &|v| v["fields"][1]["options"] = json!(["a", "a"]),
            &|v| v["fields"][2]["target"] = Value::Null,
            &|v| v["full"] = json!(["other"]),
            &|v| v["summary"] = json!(["starts", "starts"]),
            &|v| v["address"] = json!("/admin/{title}"),
            &|v| v["address"] = json!("/events"),
            &|v| v["address"] = json!("/{title}"),
            &|v| v["address"] = json!("https://evil.example/{title}"),
        ];
        for (index, change) in bad.iter().enumerate() {
            assert!(!problems(change).is_empty(), "case {index}");
        }
    }

    #[test]
    fn a_field_takes_its_texts_once_and_not_too_many() {
        let text = FormattedValue {
            text: "One".to_owned(),
            format: None,
        };
        let save = |texts: usize, twice: bool| ItemSave {
            id: Some("1".to_owned()),
            texts: twice
                .then(|| ("body".to_owned(), text.clone()))
                .into_iter()
                .collect(),
            text_lists: BTreeMap::from([("body".to_owned(), vec![text.clone(); texts])]),
            ..ItemSave::default()
        };
        assert!(save(3, false).check().is_ok() && save(0, false).check().is_ok());
        assert!(save(1, true).check().is_err(), "given twice");
        let many = save(MAX_TEXTS + 1, false).check().expect_err("too many");
        assert_eq!(many.code, "too_large");
        let mut chosen = save(1, false);
        for text in chosen.text_lists.values_mut().flatten() {
            text.format = Some("full".to_owned());
        }
        assert!(chosen.check().is_err(), "a package chooses no format");
    }

    #[test]
    fn an_address_is_a_path_of_the_site() {
        check_item_path("/about/us").expect("valid");
        for bad in [
            "about",
            "//evil.example",
            "/a?b",
            "/a#b",
            "/a\\b",
            "/a\nb",
            "",
        ] {
            assert!(check_item_path(bad).is_err(), "{bad:?}");
        }
    }
}
