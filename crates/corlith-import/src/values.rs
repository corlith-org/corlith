//! Values an entry has of its own (custom fields), as the old program stored them: a text, or
//! several values written into one text.
//!
//! [`Plain::read`] reads the second kind and is **strict**: null, booleans, numbers, texts and
//! lists, each written exactly as the form says, and nothing after them. Whatever would make an
//! object, name another value of the same text or run something is refused, and so is anything past
//! the limits below. What is refused is refused whole: no part of it is guessed.

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};

/// The longest text read, in bytes.
pub const MAX_BYTES: usize = 256 * 1024;
/// How deep lists may nest.
const MAX_DEPTH: usize = 8;
/// How many values one text may hold, those of every list together.
const MAX_VALUES: usize = 1_000;

/// A value of its own of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnValue {
    pub name: String,
    /// As it is stored there.
    pub value: String,
}

/// A value, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Plain {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// Its keys (a number is written as text) and values, in order.
    List(Vec<(String, Plain)>),
}

/// Why a value could not be read, for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
    #[error("it holds an object of the old program, which is not read")]
    Object,
    #[error("it holds more than an import reads of one value")]
    TooMuch,
    #[error("it is not written as such a value is")]
    Malformed,
}

/// Whether `text` looks like values written into one text.
pub fn looks_serialised(text: &str) -> bool {
    let text = text.trim();
    let bytes = text.as_bytes();
    match bytes {
        [b'N', b';'] => true,
        [
            b'a' | b'O' | b'C' | b's' | b'S' | b'E' | b'i' | b'b' | b'd' | b'r' | b'R',
            b':',
            rest @ ..,
        ] => {
            rest.first().is_some_and(|b| {
                b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'I' | b'N' | b'"')
            }) && matches!(bytes.last(), Some(b'}' | b';'))
        }
        _ => false,
    }
}

impl Plain {
    /// What the stored `value` holds: the text itself, unless it [looks](looks_serialised) like
    /// values written into one.
    pub fn read(value: &str) -> Result<Self, Unreadable> {
        if value.len() > MAX_BYTES {
            return Err(Unreadable::TooMuch);
        }
        if !looks_serialised(value) {
            return Ok(Self::Text(value.to_owned()));
        }
        let mut reader = Reader {
            left: value.trim().as_bytes(),
            values: 0,
        };
        let read = reader.value(0)?;
        if reader.left.is_empty() {
            Ok(read)
        } else {
            Err(Unreadable::Malformed)
        }
    }

    /// What a list holds under `key`.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::List(values) => values.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The value as one text, when it is one value.
    pub fn text(&self) -> Option<String> {
        Some(match self {
            Self::Null => String::new(),
            Self::Bool(yes) => if *yes { "1" } else { "0" }.to_owned(),
            Self::Int(number) => number.to_string(),
            Self::Float(number) => number.to_string(),
            Self::Text(text) => text.clone(),
            Self::List(_) => return None,
        })
    }

    /// Whether it is a list whose keys are 0, 1, 2 …: several values, not one with parts.
    pub fn is_row(&self) -> bool {
        matches!(self, Self::List(values)
            if values.iter().enumerate().all(|(at, (key, _))| *key == at.to_string()))
    }
}

/// The time `text` says, when it says one that can be read only one way: `20240506`, `2024-05-06`,
/// `2024-05-06 07:08[:09]`, or with an offset as RFC 3339 writes it. A time without an offset is
/// taken as UTC. `06/05/2024` is two days, and is not read.
pub fn date(text: &str) -> Option<DateTime<Utc>> {
    let text = text.trim();
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let year_first = text.len() >= 8 && text.get(..4).is_some_and(digits);
    if !year_first {
        return None;
    }
    if text.len() == 8 && digits(text) {
        let day = NaiveDate::parse_from_str(text, "%Y%m%d").ok()?;
        // A number that happens to be written so is one of a day people write about.
        return (1000..=2999)
            .contains(&chrono::Datelike::year(&day))
            .then(|| day.and_time(chrono::NaiveTime::MIN).and_utc());
    }
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.with_timezone(&Utc));
    }
    [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ]
    .iter()
    .find_map(|form| NaiveDateTime::parse_from_str(text, form).ok())
    .or_else(|| {
        let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        Some(day.and_time(chrono::NaiveTime::MIN))
    })
    .map(|at| at.and_utc())
}

struct Reader<'a> {
    left: &'a [u8],
    values: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Unreadable> {
        if count > self.left.len() {
            return Err(Unreadable::Malformed);
        }
        let (taken, left) = self.left.split_at(count);
        self.left = left;
        Ok(taken)
    }

    fn expect(&mut self, wanted: &[u8]) -> Result<(), Unreadable> {
        if self.take(wanted.len())? == wanted {
            Ok(())
        } else {
            Err(Unreadable::Malformed)
        }
    }

    /// What is before the next `end`, which is passed over: at most 40 characters.
    fn until(&mut self, end: u8) -> Result<&'a str, Unreadable> {
        let at = self
            .left
            .iter()
            .take(41)
            .position(|b| *b == end)
            .ok_or(Unreadable::Malformed)?;
        let text = self.take(at)?;
        self.take(1)?;
        std::str::from_utf8(text).map_err(|_| Unreadable::Malformed)
    }

    /// A length: digits alone.
    fn length(&mut self) -> Result<usize, Unreadable> {
        let text = self.until(b':')?;
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Unreadable::Malformed);
        }
        text.parse().map_err(|_| Unreadable::TooMuch)
    }

    fn integer(&mut self) -> Result<i64, Unreadable> {
        let text = self.until(b';')?;
        let digits = text.strip_prefix('-').unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Unreadable::Malformed);
        }
        text.parse().map_err(|_| Unreadable::Malformed)
    }

    fn string(&mut self) -> Result<String, Unreadable> {
        let length = self.length()?;
        self.expect(b"\"")?;
        let text = std::str::from_utf8(self.take(length)?)
            .map_err(|_| Unreadable::Malformed)?
            .to_owned();
        self.expect(b"\";")?;
        Ok(text)
    }

    fn value(&mut self, depth: usize) -> Result<Plain, Unreadable> {
        self.values += 1;
        if self.values > MAX_VALUES || depth > MAX_DEPTH {
            return Err(Unreadable::TooMuch);
        }
        let kind = self.take(1)?[0];
        if kind == b'N' {
            self.expect(b";")?;
            return Ok(Plain::Null);
        }
        self.expect(b":")?;
        match kind {
            b'b' => match self.until(b';')? {
                "0" => Ok(Plain::Bool(false)),
                "1" => Ok(Plain::Bool(true)),
                _ => Err(Unreadable::Malformed),
            },
            b'i' => self.integer().map(Plain::Int),
            b'd' => {
                let text = self.until(b';')?;
                let plain = text
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'));
                let number: f64 = text.parse().map_err(|_| Unreadable::Malformed)?;
                if plain && number.is_finite() {
                    Ok(Plain::Float(number))
                } else {
                    Err(Unreadable::Malformed)
                }
            }
            b's' => {
                let text = self.string()?;
                // Written into one text twice: what is in it is not looked at again, and is no
                // text a person wrote.
                if looks_serialised(&text) {
                    return Err(Unreadable::TooMuch);
                }
                Ok(Plain::Text(text))
            }
            b'a' => {
                let count = self.length()?;
                if count > MAX_VALUES {
                    return Err(Unreadable::TooMuch);
                }
                self.expect(b"{")?;
                let mut values = Vec::new();
                for _ in 0..count {
                    let key = match self.take(2)? {
                        b"i:" => self.integer()?.to_string(),
                        b"s:" => self.string()?,
                        _ => return Err(Unreadable::Malformed),
                    };
                    values.push((key, self.value(depth + 1)?));
                }
                self.expect(b"}")?;
                Ok(Plain::List(values))
            }
            b'O' | b'C' | b'E' | b'r' | b'R' => Err(Unreadable::Object),
            _ => Err(Unreadable::Malformed),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text(text: &str) -> Plain {
        Plain::Text(text.to_owned())
    }

    #[test]
    fn plain_values_are_read() {
        for (stored, read) in [
            ("Seagull", text("Seagull")),
            ("a: b;", text("a: b;")),
            ("", text("")),
            ("N;", Plain::Null),
            ("b:1;", Plain::Bool(true)),
            ("i:-7;", Plain::Int(-7)),
            ("d:1.5;", Plain::Float(1.5)),
            // The length is in bytes.
            ("s:5:\"caf\u{e9}\";", text("café")),
            ("s:4:\"\";\";\";", text("\";\";")),
            ("a:0:{}", Plain::List(Vec::new())),
            (
                "a:2:{i:0;s:3:\"red\";i:1;a:1:{s:1:\"k\";b:0;}}",
                Plain::List(vec![
                    ("0".to_owned(), text("red")),
                    (
                        "1".to_owned(),
                        Plain::List(vec![("k".to_owned(), Plain::Bool(false))]),
                    ),
                ]),
            ),
        ] {
            assert_eq!(Plain::read(stored), Ok(read), "{stored}");
        }
        let row = Plain::read("a:2:{i:0;i:4;i:1;i:5;}").expect("reads");
        assert!(row.is_row());
        assert!(!Plain::read("a:1:{s:3:\"url\";N;}").expect("reads").is_row());
        assert_eq!(row.get("1"), Some(&Plain::Int(5)));
    }

    /// The file is hostile: nothing that makes an object, points elsewhere or lies about its
    /// length is read, and nothing of it is kept.
    #[test]
    fn what_is_no_plain_value_is_refused() {
        let deep = format!("{}i:1;{}", "a:1:{i:0;".repeat(20), "}".repeat(20));
        let many = format!("a:1001:{{{}}}", "i:0;N;".repeat(1_001));
        let nested = format!(
            "a:2:{{{}}}",
            format!("i:0;a:600:{{{}}}", "i:0;N;".repeat(600)).repeat(2)
        );
        let long = format!("s:{}:\"{}\";", MAX_BYTES, "x".repeat(MAX_BYTES));
        for (hostile, why) in [
            ("O:8:\"stdClass\":0:{}", Unreadable::Object),
            ("C:3:\"Foo\":0:{}", Unreadable::Object),
            (
                "a:1:{i:0;O:3:\"Foo\":1:{s:1:\"a\";i:1;}}",
                Unreadable::Object,
            ),
            ("E:7:\"A:B\";", Unreadable::Object),
            ("a:2:{i:0;i:1;i:1;R:2;}", Unreadable::Object),
            ("r:1;", Unreadable::Object),
            ("s:99999999999999999999999:\"a\";", Unreadable::TooMuch),
            ("s:900:\"a\";", Unreadable::Malformed),
            ("s:1:\"ab\";", Unreadable::Malformed),
            ("a:1:{i:0;i:1;}i:2;", Unreadable::Malformed),
            ("a:999999999:{}", Unreadable::TooMuch),
            ("a:2:{i:0;i:1;}", Unreadable::Malformed),
            ("a:1:{b:0;i:1;}", Unreadable::Malformed),
            ("i:+1;", Unreadable::Malformed),
            ("d:NAN;", Unreadable::Malformed),
            ("d:1e999;", Unreadable::Malformed),
            ("s:2:\"\u{e9}x\";", Unreadable::Malformed),
            ("s:4:\"i:1;\";", Unreadable::TooMuch),
            (deep.as_str(), Unreadable::TooMuch),
            (many.as_str(), Unreadable::TooMuch),
            (nested.as_str(), Unreadable::TooMuch),
            (long.as_str(), Unreadable::TooMuch),
        ] {
            let shown: String = hostile.chars().take(60).collect();
            assert_eq!(Plain::read(hostile), Err(why), "{shown}");
        }
    }

    #[test]
    fn a_date_is_read_only_when_it_says_one_day() {
        let read = |text: &str| date(text).map(|at| at.to_rfc3339());
        for (text, at) in [
            ("20240506", "2024-05-06T00:00:00+00:00"),
            ("2024-05-06", "2024-05-06T00:00:00+00:00"),
            ("2024-05-06 07:08", "2024-05-06T07:08:00+00:00"),
            ("2024-05-06T07:08:09+02:00", "2024-05-06T05:08:09+00:00"),
        ] {
            assert_eq!(read(text).as_deref(), Some(at), "{text}");
        }
        for text in [
            "06/05/2024",
            "5 May 2024",
            "20241356",
            "00000000",
            "0000-00-00 00:00:00",
            "1714975689",
            "",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    proptest! {
        #[test]
        fn no_text_makes_it_panic(text in "[aObisdNRrCE:;{}\"0-9.é-]{0,60}") {
            let _ = Plain::read(&text);
            let _ = date(&text);
        }
    }
}
