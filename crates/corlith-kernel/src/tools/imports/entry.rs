//! One entry of an export as the item it becomes. A dry run and a run map with the same
//! function, so what the first says is what the second does.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Result};
use corlith_entity::FieldDefinition;
use corlith_import::{
    Body, Entry, EntryState, FoundFile, ImageRef, Loss, Site, Survey, foreign_key, plain_line,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::custom;
use super::places::{Formatted, SetPlace, TypePlace, Words, shown};
use crate::terms::PARENT_FIELD;

/// The longest title.
const MAX_TITLE: usize = corlith_entity::MAX_TITLE_CHARS;

/// What the foreign ids became, as far as entries name them, by [`foreign_key`].
#[derive(Debug, Default)]
pub(super) struct Known {
    pub terms: BTreeMap<String, Uuid>,
    /// With the content type.
    pub entries: BTreeMap<String, (String, Uuid)>,
    /// Entries that come later in the file than the one that is read.
    pub coming: BTreeSet<String>,
    pub files: BTreeMap<String, Uuid>,
    /// Those an import brought and somebody deleted here since: they do not come again.
    pub files_gone: BTreeSet<String>,
}

impl Known {
    /// Whether file `id` of the old library is not here, and was never.
    pub(super) fn may_come(&self, id: &str) -> bool {
        let key = foreign_key(id);
        !self.files.contains_key(&key) && !self.files_gone.contains(&key)
    }
}

/// The old site as a body is read against it.
pub(super) struct Old<'a> {
    pub survey: &'a Survey,
    pub known: &'a Known,
    pub sets: &'a BTreeMap<String, SetPlace>,
    /// The number of a term there → its id in the survey.
    pub term_numbers: &'a BTreeMap<String, String>,
    /// Files that would come in a run count as here, in a dry run (from these hosts).
    pub coming: Option<&'a [String]>,
    /// A file that is not here yet was counted as here.
    pub stood_in: Cell<bool>,
}

impl Old<'_> {
    pub(super) fn found(&self, file: &corlith_import::File) -> Option<FoundFile> {
        let id = self.known.files.get(&foreign_key(&file.id)).copied();
        let id = id.or_else(|| {
            let hosts = self.coming.filter(|_| self.known.may_come(&file.id))?;
            let host = crate::imports::web_host(&file.address)?;
            hosts.contains(&host).then(|| {
                self.stood_in.set(true);
                Uuid::nil()
            })
        })?;
        Some(FoundFile {
            id,
            alt: file.alt.clone(),
            title: file.title.clone(),
        })
    }
}

impl Site for Old<'_> {
    fn host(&self) -> &str {
        self.survey.site.host()
    }

    fn brought(&self, file: &ImageRef) -> Option<FoundFile> {
        self.found(self.survey.file(file)?)
    }

    fn is_file(&self, address: &str) -> bool {
        let named = ImageRef {
            id: None,
            address: address.to_owned(),
        };
        self.survey.file(&named).is_some()
    }
}

/// An item to write.
#[derive(Debug)]
pub(super) struct Mapped {
    pub title: String,
    /// Every field the mapping fills, `null` for one this entry leaves empty.
    pub fields: Map<String, Value>,
    pub published: bool,
    /// What did not come as it was.
    pub notes: Vec<String>,
    /// Of what is written.
    pub digest: String,
    /// It names an entry that comes later in the file: it is to be mapped again then.
    pub later: bool,
}

/// The files of the old site `entry` shows: its picture, those in its body and those its own
/// values name.
pub(super) fn files_of(
    place: &TypePlace,
    entry: &Entry,
    body: &Body,
    old: &Old<'_>,
) -> BTreeSet<String> {
    let mut files: BTreeSet<String> = body
        .files(old)
        .iter()
        .filter_map(|named| old.survey.file(named))
        .map(|file| file.id.clone())
        .collect();
    files.extend(
        entry
            .image
            .iter()
            .filter(|id| old.survey.files.contains_key(*id))
            .cloned(),
    );
    files.extend(custom::files(&place.custom, entry, old));
    files
}

/// The body of `entry`, or why it cannot be read.
pub(super) fn body_of(entry: &Entry) -> std::result::Result<Body, String> {
    Body::read(&entry.body).map_err(|error| format!("its body could not be read: {error}"))
}

fn told(losses: &BTreeMap<Loss, u64>, notes: &mut Vec<String>) {
    for (loss, count) in losses {
        notes.push(if *count > 1 {
            format!("{loss} ({count} times)")
        } else {
            loss.to_string()
        });
    }
}

fn formatted(to: &Formatted, markup: &str, notes: &mut Vec<String>) -> Result<Value> {
    let (value, gone) = to.value(markup)?;
    if !gone.is_empty() {
        let gone: Vec<String> = gone.into_iter().collect();
        notes.push(format!(
            "the text format `{}` does not allow what was left out: {}",
            to.format.format().name,
            gone.join(", ")
        ));
    }
    Ok(value.unwrap_or(Value::Null))
}

fn text_value(text: String) -> Value {
    if text.is_empty() {
        Value::Null
    } else {
        Value::String(text)
    }
}

/// `values` as `field` holds them; those past its count are left out, and said.
pub(super) fn counted(
    field: &FieldDefinition,
    mut values: Vec<Value>,
    what: &str,
    notes: &mut Vec<String>,
) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    let all = values.len();
    while !field.cardinality.allows(values.len()) {
        values.pop();
    }
    if values.len() < all {
        notes.push(format!(
            "`{}` holds {} of its {all} {what}: the first were kept",
            field.name,
            values.len()
        ));
    }
    if field.cardinality.is_multiple() {
        Value::Array(values)
    } else {
        values.into_iter().next().unwrap_or(Value::Null)
    }
}

/// The words of `text` (which may hold markup) as `to` holds them.
pub(super) fn words(
    to: &Words,
    text: &str,
    old: &Old<'_>,
    what: &str,
    notes: &mut Vec<String>,
) -> Result<(String, Value)> {
    let read = Body::read(text)
        .map_err(|error| Error::invalid(what, corlith_core::Text::plain(error.to_string())))?;
    match to {
        Words::Plain { field, max } => {
            let whole = read.text();
            let value = match max {
                None => whole,
                Some(max) => {
                    let line = plain_line(&whole, usize::MAX);
                    let short = plain_line(&line, *max);
                    if short.len() < line.len() {
                        notes.push(format!("its {what} was cut to {max} characters"));
                    }
                    short
                }
            };
            Ok((field.clone(), text_value(value)))
        }
        Words::Formatted(to) => {
            let markup = read.markup(old);
            told(&markup.losses, notes);
            Ok((to.field.clone(), formatted(to, &markup.value, notes)?))
        }
    }
}

/// A term's description as its set holds it.
pub(super) fn description(
    to: &Words,
    text: &str,
    old: &Old<'_>,
    notes: &mut Vec<String>,
) -> Result<(String, Value)> {
    words(to, text, old, "description", notes)
}

/// `entry`, whose body is `body`, as an item of `place`'s type; or why it cannot be one.
/// `language`: as the translation of an item into it.
pub(super) fn mapped(
    place: &TypePlace,
    entry: &Entry,
    body: &Body,
    old: &Old<'_>,
    language: Option<&str>,
) -> std::result::Result<Mapped, String> {
    let mut notes = Vec::new();
    let mut fields = Map::new();
    let refused = |error: Error| plain_line(&error.to_string(), 400);

    let mut title = plain_line(&entry.title, MAX_TITLE);
    if title.len() < plain_line(&entry.title, usize::MAX).len() {
        notes.push(format!("its title was cut to {MAX_TITLE} characters"));
    }
    if title.is_empty() {
        title = plain_line(&body.text(), 60);
        if title.is_empty() {
            title = format!("Untitled {}", shown(&entry.id));
        }
        notes.push("it had no title: it was given one".to_owned());
    }

    bodied(place, body, old, &mut fields, &mut notes)?;

    if let Some(to) = &place.excerpt {
        let (field, value) =
            words(to, &entry.excerpt, old, "excerpt", &mut notes).map_err(refused)?;
        fields.insert(field, value);
    } else if !entry.excerpt.trim().is_empty() {
        notes.push("its excerpt has no field here".to_owned());
    }

    let picture = entry.image.as_ref().map(|id| {
        old.survey
            .files
            .get(id)
            .and_then(|file| old.found(file).map(|found| (file, found)))
    });
    match (&place.image, picture) {
        (Some(field), Some(Some((file, found)))) => {
            let alt = [&found.alt, &found.title, &file.title, &title]
                .into_iter()
                .map(|text| plain_line(text, 200))
                .find(|text| !text.is_empty())
                .unwrap_or_default();
            if found.alt.trim().is_empty() {
                notes.push(
                    "its picture has no text that stands for it: a title was used".to_owned(),
                );
            }
            let value = json!({ "file_id": found.id, "alt": alt });
            fields.insert(
                field.name.to_string(),
                counted(field, vec![value], "pictures", &mut notes),
            );
        }
        (Some(field), missing) => {
            fields.insert(field.name.to_string(), Value::Null);
            if missing.is_some() {
                notes.push("its picture was not brought".to_owned());
            }
        }
        (None, Some(_)) => notes.push("its picture has no field here".to_owned()),
        (None, None) => {}
    }

    let above = entry.parent.as_ref().map(|id| {
        old.known
            .entries
            .get(&foreign_key(id))
            .filter(|(of_type, _)| of_type.as_str() == place.subtype.name.as_str())
    });
    match (&place.parent, above) {
        (Some(field), above) => {
            if matches!(above, Some(None)) {
                notes.push("the entry it is below was not brought: it stands alone".to_owned());
            }
            let ids = above
                .flatten()
                .map(|(_, id)| Value::String(id.to_string()))
                .into_iter()
                .collect();
            fields.insert(
                field.name.to_string(),
                counted(field, ids, "parents", &mut notes),
            );
        }
        (None, Some(_)) => {
            notes.push(format!(
                "it was below another entry: `{}` has no field for that",
                place.subtype.name
            ));
        }
        (None, None) => {}
    }

    termed(place, entry, old, &mut fields, &mut notes);

    let later = custom::fill(&place.custom, entry, &title, old, &mut fields, &mut notes)
        .map_err(refused)?;

    if language.is_some() {
        let shared: Vec<String> = place
            .subtype
            .fields
            .iter()
            .filter(|field| !field.per_language)
            .filter_map(|field| fields.remove_entry(field.name.as_str()))
            .filter(|(_, value)| !value.is_null())
            .map(|(name, _)| format!("`{name}`"))
            .collect();
        if !shared.is_empty() {
            notes.push(format!(
                "it is a translation, and every language has the original's {}",
                shared.join(", ")
            ));
        }
    }

    let published = entry.state == EntryState::Published && !entry.password && !place.staged;
    match entry.state {
        _ if entry.password => {
            notes.push("a password protected it: it is not published here".to_owned());
        }
        EntryState::Published if place.staged => {
            notes.push("its type goes through review: it is not published yet".to_owned());
        }
        EntryState::Unpublished(why) if why != "draft" => {
            notes.push(format!("it was {why}: it is not published here"));
        }
        _ => {}
    }

    let digest = crate::imports::digest(&match language {
        None => json!([title, fields, published]),
        Some(language) => json!([title, fields, published, language]),
    });
    Ok(Mapped {
        title,
        fields,
        published,
        notes,
        digest,
        later,
    })
}

/// The body, in the first place that takes it whole; every other one is left empty.
fn bodied(
    place: &TypePlace,
    body: &Body,
    old: &Old<'_>,
    fields: &mut Map<String, Value>,
    notes: &mut Vec<String>,
) -> std::result::Result<(), String> {
    let to = &place.body;
    if let Some((field, _)) = &to.parts {
        fields.insert(field.clone(), Value::Null);
    }
    if let Some(markup) = &to.markup {
        fields.insert(markup.field.clone(), Value::Null);
    }
    if let Some(field) = &to.text {
        fields.insert(field.clone(), Value::Null);
    }
    let parts = to
        .parts
        .as_ref()
        .map(|(field, shape)| (field, body.parts(old, shape)));
    if let Some((field, converted)) = &parts
        && (converted.parts_are_whole() || to.markup.is_none())
        && let Some(composition) = &converted.value
    {
        told(&converted.losses, notes);
        if !composition.parts.is_empty() {
            let value = serde_json::to_value(composition)
                .map_err(|_| "its body could not be written".to_owned())?;
            fields.insert((*field).clone(), value);
        }
        return Ok(());
    }
    if let Some(markup) = &to.markup {
        let converted = body.markup(old);
        told(&converted.losses, notes);
        let value = formatted(markup, &converted.value, notes)
            .map_err(|error| plain_line(&error.to_string(), 400))?;
        fields.insert(markup.field.clone(), value);
        return Ok(());
    }
    if let Some(field) = &to.text {
        let plain = body.markup(old);
        told(&plain.losses, notes);
        fields.insert(field.clone(), text_value(body.text()));
        return Ok(());
    }
    Err("its body has more parts than the field takes, or parts it does not offer".to_owned())
}

fn termed(
    place: &TypePlace,
    entry: &Entry,
    old: &Old<'_>,
    fields: &mut Map<String, Value>,
    notes: &mut Vec<String>,
) {
    // Two sets there may be one field here.
    let mut held: BTreeMap<&str, (&FieldDefinition, Vec<Value>)> = place
        .terms
        .values()
        .map(|field| (field.name.as_str(), (field, Vec::new())))
        .collect();
    for term in &entry.terms {
        // A set without a place is said once, for the whole file.
        let Some(field) = place.terms.get(&term.set) else {
            continue;
        };
        match old.known.terms.get(&foreign_key(&term.id())) {
            Some(id) => {
                if let Some((_, values)) = held.get_mut(field.name.as_str()) {
                    let id = Value::String(id.to_string());
                    if !values.contains(&id) {
                        values.push(id);
                    }
                }
            }
            None => notes.push(format!("the term `{}` was not brought", shown(&term.name))),
        }
    }
    for (name, (field, values)) in held {
        let value = counted(field, values, "terms", notes);
        fields.insert(name.to_owned(), value);
    }
}

/// A term's fields: what it is below, and its description.
pub(super) fn term_fields(
    parent: Option<Uuid>,
    hierarchical: bool,
    description: Option<(String, Value)>,
) -> Map<String, Value> {
    let mut fields = Map::new();
    if hierarchical {
        let parent = parent.map_or(Value::Null, |id| Value::String(id.to_string()));
        fields.insert(PARENT_FIELD.to_owned(), parent);
    }
    if let Some((field, value)) = description {
        fields.insert(field, value);
    }
    fields
}
