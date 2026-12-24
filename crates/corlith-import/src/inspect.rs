//! What the values entries have of their own look like: how often each name occurs, of which shape
//! its values are, and an example of the shape — never a value itself, for what people wrote into
//! such fields is nobody's business who only prepares an import. The keys of a value with parts are
//! shown only when they look like the names of parts and most such values have them: a list may as
//! well be keyed by people's addresses.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::{Entry, Plain, Survey, plain_line};

/// How many names are kept of one type, and how many types.
const MAX_NAMES: usize = 500;
const MAX_TYPES: usize = 100;
/// How many numbers are remembered of a name, to see whether they name something.
const MAX_NUMBERS: usize = 20;
/// How many keys of a value with parts are listed, and how many are counted to find those.
const MAX_PARTS: usize = 8;
const MAX_KEYS: usize = 16;
/// The longest key that can be the name of a part, in bytes.
const MAX_KEY: usize = 30;
/// The longest name kept, in characters. (A longer one is shown cut, and cannot be mapped.)
const MAX_NAME: usize = 200;

/// What single values look like; a later one holds everything an earlier one says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shown {
    #[default]
    Nothing,
    YesNo,
    Date,
    WholeNumber,
    Number,
    Link,
    Mail,
    Line,
    Text,
    Markup,
}

impl Shown {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Nothing => "always empty",
            Self::YesNo => "yes or no",
            Self::Date => "a date",
            Self::WholeNumber => "a whole number",
            Self::Number => "a number",
            Self::Link => "a link",
            Self::Mail => "a mail address",
            Self::Line => "a line of text",
            Self::Text => "a text",
            Self::Markup => "a text with formatting",
        }
    }

    fn of(text: &str) -> Self {
        let text = text.trim();
        let mail = || {
            text.split_once('@')
                .is_some_and(|(name, host)| !name.is_empty() && host.contains('.'))
                && !text.contains(char::is_whitespace)
        };
        if text.is_empty() {
            Self::Nothing
        } else if matches!(
            text.to_ascii_lowercase().as_str(),
            "0" | "1" | "yes" | "no" | "true" | "false" | "on" | "off"
        ) {
            Self::YesNo
        } else if crate::values::date(text).is_some() {
            Self::Date
        } else if text.parse::<i64>().is_ok() {
            Self::WholeNumber
        } else if text.parse::<f64>().is_ok_and(f64::is_finite) {
            Self::Number
        } else if text.starts_with("https://") || text.starts_with("http://") {
            Self::Link
        } else if mail() {
            Self::Mail
        } else if text.contains('<') && text.contains('>') {
            Self::Markup
        } else if text.contains('\n') || text.chars().count() > 255 {
            Self::Text
        } else {
            Self::Line
        }
    }

    /// What holds both.
    fn with(self, other: Self) -> Self {
        let (low, high) = (self.min(other), self.max(other));
        match (low, high) {
            _ if low == high => low,
            (Self::Nothing, _) => high,
            (Self::YesNo | Self::Date, Self::Date | Self::WholeNumber) => Self::WholeNumber,
            (_, Self::Number | Self::Text | Self::Markup) => high,
            _ => Self::Line,
        }
    }
}

/// The values under one name.
#[derive(Clone, Default)]
pub struct OwnName {
    /// How many entries have it.
    pub entries: u64,
    /// The most one entry has, those in lists together.
    pub most: u64,
    pub shown: Shown,
    /// How many of its values have parts.
    pub parted: u64,
    /// How many of its values could not be read.
    pub unreadable: u64,
    /// The shape of one of them: every letter an `a`, every digit a `9`, and any other sign as it
    /// is, or a `*` where that would tell the value.
    pub example: String,
    /// Keys of values with parts that could be the names of parts, and how many values have each.
    keys: BTreeMap<String, u64>,
    /// The shape of a key that could not be one.
    odd_key: String,
    numbers: BTreeSet<String>,
    /// Something in it is no number.
    other: bool,
}

/// Without the numbers and the keys: they are what people wrote.
impl fmt::Debug for OwnName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnName")
            .field("entries", &self.entries)
            .field("most", &self.most)
            .field("shown", &self.shown)
            .field("parted", &self.parted)
            .field("unreadable", &self.unreadable)
            .field("example", &self.example)
            .finish_non_exhaustive()
    }
}

/// Whether `key` could be the name of a part, as a program gives one: no address, no number and
/// no title of anything.
fn like_a_part(key: &str) -> bool {
    key.len() <= MAX_KEY
        && key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl OwnName {
    /// The names of the parts its values have (`title`, `url`): those that look like one and that
    /// more than half of at least two values with parts have. Whatever else is a key may be
    /// something people wrote.
    pub fn parts(&self) -> Vec<&str> {
        self.keys
            .iter()
            .filter(|(_, values)| **values >= 2 && **values * 2 > self.parted)
            .map(|(key, _)| key.as_str())
            .take(MAX_PARTS)
            .collect()
    }

    /// The shape of a key that is not among [`parts`](Self::parts), masked like the example;
    /// empty when all are.
    pub fn other_parts(&self) -> String {
        if !self.odd_key.is_empty() {
            return self.odd_key.clone();
        }
        let known = self.parts();
        self.keys
            .keys()
            .find(|key| !known.contains(&key.as_str()))
            .map(|key| masked(key))
            .unwrap_or_default()
    }

    /// Whether a value has the part `name`, a word of the caller's.
    pub fn has_part(&self, name: &str) -> bool {
        self.keys.contains_key(name)
    }

    fn note(&mut self, values: &[&str]) {
        self.entries += 1;
        let mut count = 0;
        for value in values {
            match Plain::read(value) {
                Err(_) => self.unreadable += 1,
                Ok(read) => self.value(&read, &mut count),
            }
        }
        self.most = self.most.max(count);
    }

    fn value(&mut self, value: &Plain, count: &mut u64) {
        if let Plain::List(values) = value {
            if value.is_row() {
                for (_, value) in values {
                    self.value(value, count);
                }
                return;
            }
            *count += 1;
            self.other = true;
            self.parted += 1;
            // A key given twice in one value counts once.
            let keys: BTreeSet<&str> = values.iter().map(|(key, _)| key.as_ref()).collect();
            for key in keys {
                if let Some(values) = self.keys.get_mut(key) {
                    *values += 1;
                } else if like_a_part(key) && self.keys.len() < MAX_KEYS {
                    self.keys.insert(key.to_owned(), 1);
                } else if self.odd_key.is_empty() {
                    self.odd_key = masked(key);
                }
            }
            return;
        }
        let text = value.text().unwrap_or_default();
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        *count += 1;
        self.shown = self.shown.with(Shown::of(text));
        if self.example.is_empty() {
            self.example = masked(text);
        }
        if text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
            self.other = true;
        } else if self.numbers.len() < MAX_NUMBERS {
            self.numbers.insert(text.to_owned());
        }
    }

    /// Whether every number under the name is that of a file, an entry or a term of `survey`.
    pub fn names(&self, survey: &Survey) -> Option<&'static str> {
        if self.other || self.numbers.is_empty() || self.shown == Shown::YesNo {
            return None;
        }
        let all = |known: &dyn Fn(&String) -> bool| self.numbers.iter().all(known);
        if all(&|id| survey.files.contains_key(id)) {
            return Some("the number of a file");
        }
        let entries: BTreeSet<&str> = survey.entries.iter().map(|e| e.id.as_str()).collect();
        if all(&|id| entries.contains(id.as_str())) {
            return Some("the number of an entry");
        }
        let terms: BTreeSet<&str> = survey
            .terms
            .values()
            .filter_map(|term| term.number.as_deref())
            .collect();
        all(&|id| terms.contains(id.as_str())).then_some("the number of a term")
    }
}

/// `text` with nothing left of it but its shape: a sign beyond ASCII (a picture, a mark on a
/// letter) is a `*`, and so is every sign of a text that has nothing else.
fn masked(text: &str) -> String {
    let short = plain_line(text, 40);
    let signs_alone = !short.chars().any(char::is_alphanumeric);
    let mut out: String = short
        .chars()
        .map(|c| match c {
            ' ' => ' ',
            c if c.is_numeric() => '9',
            c if c.is_alphanumeric() => 'a',
            c if signs_alone || !c.is_ascii() => '*',
            c => c,
        })
        .collect();
    if short.len() < plain_line(text, 41).len() {
        out.push('…');
    }
    out
}

/// What a person needs to write the mapping file, beside a [`Survey`].
#[derive(Debug, Clone, Default)]
pub struct Inspection {
    /// By the type of the entries, then by name.
    pub own: BTreeMap<String, BTreeMap<String, OwnName>>,
    /// Names past those kept.
    pub more: u64,
}

impl Inspection {
    /// Note the values `entry` has of its own.
    pub fn note(&mut self, entry: &Entry) {
        if entry.own.is_empty()
            || (self.own.len() >= MAX_TYPES && !self.own.contains_key(&entry.entry_type))
        {
            return;
        }
        let mut values: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for own in &entry.own {
            values.entry(&own.name).or_default().push(&own.value);
        }
        let names = self.own.entry(entry.entry_type.clone()).or_default();
        for (name, values) in values {
            let kept = plain_line(name, MAX_NAME);
            if let Some(known) = names.get_mut(&kept) {
                known.note(&values);
            } else if names.len() < MAX_NAMES {
                names.entry(kept).or_default().note(&values);
            } else {
                self.more += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryState, File, OwnValue};

    fn entry(own: &[(&str, &str)]) -> Entry {
        Entry {
            id: "1".to_owned(),
            entry_type: "post".to_owned(),
            title: String::new(),
            state: EntryState::Published,
            author: None,
            created: None,
            day: None,
            excerpt: String::new(),
            body: String::new(),
            parent: None,
            terms: Vec::new(),
            image: None,
            path: None,
            by_number: None,
            language: None,
            group: None,
            password: false,
            comments: 0,
            own: own
                .iter()
                .map(|(name, value)| OwnValue {
                    name: (*name).to_owned(),
                    value: (*value).to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn names_are_counted_with_their_shape_and_no_value_is_shown() {
        let mut found = Inspection::default();
        found.note(&entry(&[
            ("phone", "+44 20 7946 0000"),
            ("size", "4"),
            ("when", "20240506"),
            (
                "link",
                "a:2:{s:3:\"url\";s:1:\"x\";s:5:\"title\";s:1:\"y\";}",
            ),
            ("colours", "a:2:{i:0;s:3:\"red\";i:1;s:4:\"blue\";}"),
            ("colours", "green"),
            ("bad", "O:3:\"Foo\":0:{}"),
        ]));
        found.note(&entry(&[
            ("size", "4.5"),
            ("phone", "Ask Ann Example"),
            (
                "link",
                "a:2:{s:3:\"url\";s:1:\"z\";s:5:\"title\";s:1:\"y\";}",
            ),
        ]));
        let post = &found.own["post"];
        assert_eq!(
            (post["phone"].entries, post["phone"].shown),
            (2, Shown::Line)
        );
        assert_eq!(post["phone"].example, "+99 99 9999 9999");
        assert_eq!(post["size"].shown, Shown::Number);
        assert_eq!(post["when"].shown, Shown::Date);
        assert_eq!(post["colours"].most, 3);
        assert_eq!(post["bad"].unreadable, 1);
        assert_eq!(post["link"].parts(), ["title", "url"]);
        assert_eq!(post["link"].other_parts(), "");
        let all = format!("{found:?}");
        assert!(!all.contains("7946") && !all.contains("Ann"), "{all}");
    }

    /// Seventy-sixth review BQ3: a key is data unless it looks like the name of a part and recurs.
    #[test]
    fn a_key_that_may_be_data_is_masked() {
        let list = |keys: &[&str]| {
            let parts: String = keys
                .iter()
                .map(|key| format!("s:{}:\"{key}\";s:1:\"x\";", key.len()))
                .collect();
            format!("a:{}:{{{parts}}}", keys.len())
        };
        let mut found = Inspection::default();
        for keys in [
            ["role", "ann@old.example", "ann"],
            ["role", "bob@old.example", "bob"],
            ["role", "eve@old.example", "eve"],
        ] {
            let once = list(&["annabel"]);
            let twice = list(&["bob2", "bob2"]);
            let number = list(&["7946"]);
            let mut own = vec![("access", list(&keys)), ("number", number)];
            if keys[2] == "ann" {
                own.extend([("once", once), ("twice", twice)]);
            }
            let own: Vec<(&str, &str)> = own.iter().map(|(n, v)| (*n, v.as_str())).collect();
            found.note(&entry(&own));
        }
        // Two of four values have it: people that were named twice, as well as a part.
        for key in ["carol", "carol", "dave", "erin"] {
            found.note(&entry(&[("some", &list(&[key]))]));
        }
        let post = &found.own["post"];
        assert!(post["some"].parts().is_empty());
        assert_eq!(post["access"].parts(), ["role"]);
        assert_eq!(post["access"].other_parts(), "aaa@aaa.aaaaaaa");
        for name in ["once", "twice", "number"] {
            assert!(post[name].parts().is_empty(), "{name}");
        }
        assert_eq!(post["once"].other_parts(), "aaaaaaa");
        assert_eq!(post["number"].other_parts(), "9999");
        assert!(post["access"].has_part("role") && !post["access"].has_part("url"));
        let all = format!("{found:?}");
        for told in ["ann", "bob", "eve", "carol", "7946", "old.example"] {
            assert!(!all.contains(told), "{told}: {all}");
        }
    }

    /// BQ9: a value of signs alone is not shown, and none beyond ASCII is; nor is a number kept to
    /// compare printed with the rest.
    #[test]
    fn signs_and_numbers_kept_are_not_shown() {
        assert_eq!(masked(":-) $$"), "*** **");
        assert_eq!(masked("\u{1f511}\u{2665}"), "**");
        assert_eq!(masked("9 \u{2665} Ann, 4%"), "9 * aaa, 9%");
        let mut found = Inspection::default();
        found.note(&entry(&[("map", "794613")]));
        assert!(found.own["post"]["map"].numbers.contains("794613"));
        assert!(!format!("{found:?} {found:#?}").contains("794613"));
    }

    #[test]
    fn a_number_that_names_a_file_is_known_as_one() {
        let mut survey = Survey::default();
        survey.files.insert(
            "91".to_owned(),
            File {
                id: "91".to_owned(),
                address: String::new(),
                title: String::new(),
                alt: String::new(),
                path: None,
            },
        );
        let mut found = Inspection::default();
        found.note(&entry(&[("map", "91"), ("size", "91"), ("size", "92")]));
        let post = &found.own["post"];
        assert_eq!(post["map"].names(&survey), Some("the number of a file"));
        assert_eq!(post["size"].names(&survey), None);
    }

    #[test]
    fn what_is_kept_is_bounded() {
        let mut found = Inspection::default();
        for number in 0..MAX_NAMES + 7 {
            found.note(&entry(&[(&format!("n{number}"), "1")]));
        }
        assert_eq!((found.own["post"].len(), found.more), (MAX_NAMES, 7));
    }
}
