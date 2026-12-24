//! The values entries have of their own, as fields of a content type hold them. The mapping file
//! names the field for each; the type of the field says what a value is read as. What cannot be
//! read as that is left out and told, never guessed, and no value is repeated in what is told.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use corlith_core::Result;
use corlith_entity::{FieldDefinition, FieldTypeRegistry, canonical_datetime};
use corlith_import::{Entry, ImageRef, Plain, foreign_key, plain_line};
use serde_json::{Map, Value, json};

use super::entry::{self, Known, Old};
use super::places::{Words, shown};
use crate::content_files::{reference_subtypes, reference_target};
use crate::terms::TERM;

/// Where the values of one name go.
#[derive(Debug, Clone)]
pub(super) struct CustomPlace {
    pub field: FieldDefinition,
    pub to: CustomTo,
    /// Values there → values here, applied first.
    pub values: BTreeMap<String, String>,
    pub types: Arc<FieldTypeRegistry>,
}

/// What a value is read as.
#[derive(Debug, Clone)]
pub(super) enum CustomTo {
    Words(Words),
    Integer,
    Decimal,
    YesNo,
    Date,
    Mail,
    Link,
    Choice,
    Image,
    File,
    /// An entry the import brought, of these types (none: any).
    Entry(Vec<String>),
    /// A term the import brought, of these sets (none: any).
    Term(Vec<String>),
}

impl CustomTo {
    /// What `field` takes, when it is no text; `None` when no value of an entry goes there.
    pub(super) fn of(field: &FieldDefinition) -> Option<Self> {
        Some(match field.field_type.as_str() {
            "integer" => Self::Integer,
            "decimal" => Self::Decimal,
            "boolean" => Self::YesNo,
            "datetime" => Self::Date,
            "email" => Self::Mail,
            "url" => Self::Link,
            "list" => Self::Choice,
            "image" => Self::Image,
            "file" => Self::File,
            _ => match reference_target(field).as_deref() {
                Some(crate::CONTENT) => Self::Entry(reference_subtypes(field)),
                Some(TERM) => Self::Term(reference_subtypes(field)),
                _ => return None,
            },
        })
    }

    fn describe(&self) -> &'static str {
        match self {
            Self::Words(_) => "text",
            Self::Integer => "whole number",
            Self::Decimal => "number",
            Self::YesNo => "yes or no",
            Self::Date => "date (2024-05-06, or 20240506)",
            Self::Mail => "mail address",
            Self::Link => "web address",
            Self::Choice => "value the field allows",
            Self::Image => "picture that was brought",
            Self::File => "file that was brought",
            Self::Entry(_) => "entry that was brought, of a type the field takes",
            Self::Term(_) => "term that was brought, of a set the field takes",
        }
    }
}

/// What a value came to.
enum Read {
    Value(Value),
    /// It names an entry that comes later in the file.
    Later,
    Unread,
}

/// The values of `entry` under `name`, each read alone: a list of several is as many, one with
/// parts (`url`, `title`) is one. Those that could not be read are counted.
fn values(entry: &Entry, name: &str) -> (Vec<Plain>, u64) {
    fn each(value: Plain, out: &mut Vec<Plain>) {
        match value {
            row @ Plain::List(_) if row.is_row() => {
                if let Plain::List(values) = row {
                    for (_, value) in values {
                        each(value, out);
                    }
                }
            }
            Plain::Null => {}
            Plain::Text(text) if text.trim().is_empty() => {}
            value => out.push(value),
        }
    }
    let (mut out, mut unread) = (Vec::new(), 0);
    for own in entry.own.iter().filter(|own| own.name == name) {
        match Plain::read(&own.value) {
            Ok(value) => each(value, &mut out),
            Err(_) => unread += 1,
        }
    }
    (out, unread)
}

/// Fill the fields of `places` from what `entry` has of its own. Whether something in it comes
/// later in the file, so that the entry is to be mapped again then.
pub(super) fn fill(
    places: &BTreeMap<String, CustomPlace>,
    entry: &Entry,
    title: &str,
    old: &Old<'_>,
    fields: &mut Map<String, Value>,
    notes: &mut Vec<String>,
) -> Result<bool> {
    let mut later = false;
    for (name, place) in places {
        let (found, mut unread) = values(entry, name);
        let mut read = Vec::new();
        for value in found {
            match place.read(value, name, title, old, notes)? {
                Read::Value(value) => {
                    if place.allows(&value) {
                        read.push(value);
                    } else {
                        unread += 1;
                    }
                }
                Read::Later => later = true,
                Read::Unread => unread += 1,
            }
        }
        if unread > 0 {
            let times = if unread > 1 {
                format!(" ({unread} values)")
            } else {
                String::new()
            };
            notes.push(format!(
                "its own `{}` holds no {}: it was left out{times}",
                shown(name),
                place.to.describe()
            ));
        }
        let value = entry::counted(&place.field, read, "values", notes);
        fields.insert(place.field.name.to_string(), value);
    }
    Ok(later)
}

/// The files `entry` names in the values that go to pictures and files.
pub(super) fn files(
    places: &BTreeMap<String, CustomPlace>,
    entry: &Entry,
    old: &Old<'_>,
) -> Vec<String> {
    places
        .iter()
        .filter(|(_, place)| matches!(place.to, CustomTo::Image | CustomTo::File))
        .flat_map(|(name, place)| {
            values(entry, name)
                .0
                .into_iter()
                .filter_map(|value| Some(file(&place.mapped(value), old)?.id.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The file of the old library `value` names: by its number, by a list with its number or address,
/// or by its address.
fn file<'a>(value: &Plain, old: &Old<'a>) -> Option<&'a corlith_import::File> {
    let survey = old.survey;
    let by = |value: &Plain| {
        let text = value.text()?;
        let text = text.trim();
        survey.files.get(text).or_else(|| {
            survey.file(&ImageRef {
                id: None,
                address: text.to_owned(),
            })
        })
    };
    match value {
        Plain::List(_) => ["id", "ID", "url"]
            .iter()
            .find_map(|key| by(value.get(key)?)),
        value => by(value),
    }
}

/// A number that names something: digits alone.
fn number(value: &Plain) -> Option<String> {
    let value = match value {
        Plain::List(_) => value.get("ID").or_else(|| value.get("id"))?,
        value => value,
    };
    let text = value.text()?;
    let text = text.trim();
    (!text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.to_owned())
}

fn yes_no(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" | "" => Some(false),
        _ => None,
    }
}

/// The time `text` says: a date, or the seconds since 1970 as nine or ten digits.
fn time(text: &str) -> Option<DateTime<Utc>> {
    corlith_import::date(text).or_else(|| {
        let seconds = matches!(text.len(), 9 | 10) && text.bytes().all(|b| b.is_ascii_digit());
        DateTime::from_timestamp(text.parse().ok().filter(|_| seconds)?, 0)
    })
}

impl CustomPlace {
    /// `value`, or the one the mapping file has for it.
    fn mapped(&self, value: Plain) -> Plain {
        match value.text().and_then(|text| self.values.get(text.trim())) {
            Some(to) => Plain::Text(to.clone()),
            None => value,
        }
    }

    /// Whether the field takes `value`, as its save would say.
    fn allows(&self, value: &Value) -> bool {
        let whole = if self.field.cardinality.is_multiple() {
            json!([value])
        } else {
            value.clone()
        };
        corlith_entity::value_problems(&self.field, &whole, &self.types).is_empty()
    }

    fn read(
        &self,
        value: Plain,
        name: &str,
        title: &str,
        old: &Old<'_>,
        notes: &mut Vec<String>,
    ) -> Result<Read> {
        let value = self.mapped(value);
        let text = value.text().map(|text| text.trim().to_owned());
        let given = |value: Option<Value>| value.map_or(Read::Unread, Read::Value);
        Ok(match (&self.to, text) {
            (CustomTo::Words(to), Some(text)) => {
                let what = format!("own `{}`", shown(name));
                match entry::words(to, &text, old, &what, notes) {
                    // Nothing of it is text (markup alone): it is empty, and no loss.
                    Ok((_, value)) => given((!value.is_null()).then_some(value)),
                    Err(_) => Read::Unread,
                }
            }
            (CustomTo::Integer, Some(text)) => given(text.parse::<i64>().ok().map(Value::from)),
            (CustomTo::Decimal, Some(text)) => given(
                text.parse::<f64>()
                    .ok()
                    .filter(|_| {
                        text.bytes().all(|b| {
                            b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E')
                        })
                    })
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number),
            ),
            (CustomTo::YesNo, Some(text)) => given(yes_no(&text).map(Value::Bool)),
            (CustomTo::Date, Some(text)) => {
                given(time(&text).map(|at| Value::String(canonical_datetime(&at))))
            }
            (CustomTo::Mail | CustomTo::Link | CustomTo::Choice, Some(text)) => {
                Read::Value(Value::String(text))
            }
            // A link stored with its title and its window: the address is what the field holds.
            (CustomTo::Link, None) => given(
                value
                    .get("url")
                    .and_then(Plain::text)
                    .map(|url| Value::String(url.trim().to_owned())),
            ),
            (CustomTo::Image, _) => given(file(&value, old).and_then(|file| {
                let found = old.found(file)?;
                let alt = [&found.alt, &found.title, title]
                    .into_iter()
                    .map(|text| plain_line(text, 200))
                    .find(|text| !text.is_empty())
                    .unwrap_or_default();
                Some(json!({ "file_id": found.id, "alt": alt }))
            })),
            (CustomTo::File, _) => given(file(&value, old).and_then(|file| {
                let found = old.found(file)?;
                let description = plain_line(&found.title, 200);
                Some(if description.is_empty() {
                    json!({ "file_id": found.id })
                } else {
                    json!({ "file_id": found.id, "description": description })
                })
            })),
            (CustomTo::Entry(types), _) => match number(&value) {
                Some(id) => named_entry(&id, types, old.known),
                None => Read::Unread,
            },
            (CustomTo::Term(sets), _) => given(number(&value).and_then(|number| {
                let term = old.survey.terms.get(old.term_numbers.get(&number)?)?;
                let place = old.sets.get(&term.set)?;
                let takes =
                    sets.is_empty() || sets.iter().any(|set| *set == place.subtype.name.as_str());
                let id = old.known.terms.get(&foreign_key(&term.id()))?;
                takes.then(|| Value::String(id.to_string()))
            })),
            (_, None) => Read::Unread,
        })
    }
}

fn named_entry(id: &str, types: &[String], known: &Known) -> Read {
    let key = foreign_key(id);
    match known.entries.get(&key) {
        Some((of_type, id)) if types.is_empty() || types.contains(of_type) => {
            Read::Value(Value::String(id.to_string()))
        }
        Some(_) => Read::Unread,
        None if known.coming.contains(&key) => Read::Later,
        None => Read::Unread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_and_a_yes_are_read_only_as_what_they_are() {
        let at = |text: &str| time(text).map(|at| canonical_datetime(&at));
        assert_eq!(
            at("1714975689").as_deref(),
            Some("2024-05-06T06:08:09.000000Z")
        );
        assert_eq!(
            at("20240506").as_deref(),
            Some("2024-05-06T00:00:00.000000Z")
        );
        for other in ["12", "06/05/2024", "soon", "-1714975689"] {
            assert_eq!(at(other), None, "{other}");
        }
        assert_eq!(yes_no("Yes"), Some(true));
        assert_eq!(yes_no("off"), Some(false));
        assert_eq!(yes_no("2"), None);
        assert_eq!(number(&Plain::Int(12)).as_deref(), Some("12"));
        assert_eq!(number(&Plain::Text("12a".to_owned())), None);
    }
}
