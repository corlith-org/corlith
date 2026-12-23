//! A JSON object (how the site's own app submits forms) as the form the SDK's `Request::form()`
//! reads: texts as they are, numbers and booleans as text, `null` as empty, lists as repeated
//! keys, objects within as JSON text.
//!
//! It is written while it is read, and what is written has a bound: a list repeats its key for
//! every entry, so a small body could stand for a form thousands of times its size (fiftieth
//! review, 50-BB1). Nor is it parsed into values first, each of which takes far more than its text.

use std::borrow::Cow;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Number;

use super::bodies::MAX_JSON_BYTES;
use super::forms::{MAX_VALUES, encoded};

/// Largest form: a letter may take three times its bytes.
const MAX_FORM_BYTES: usize = 3 * MAX_JSON_BYTES;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Read {
    Form(String),
    /// It is no JSON object: the plugin's own to read.
    Other,
    /// It would be larger, or hold more values, than any form.
    TooLarge,
}

pub(super) fn read(json: &[u8]) -> Read {
    let mut form = Form::default();
    let mut reader = serde_json::Deserializer::from_slice(json);
    let read = Fields(&mut form)
        .deserialize(&mut reader)
        .and_then(|()| reader.end());
    match read {
        _ if form.is_full => Read::TooLarge,
        Ok(()) => Read::Form(form.text),
        Err(_) => Read::Other,
    }
}

#[derive(Default)]
struct Form {
    text: String,
    values: usize,
    is_full: bool,
}

impl Form {
    fn add<E: Error>(&mut self, name: &str, value: &str) -> Result<(), E> {
        let least = self.text.len() + name.len() + value.len();
        if least > MAX_FORM_BYTES || self.values == MAX_VALUES {
            self.is_full = true;
            return Err(E::custom("too large"));
        }
        if self.values > 0 {
            self.text.push('&');
        }
        self.values += 1;
        encoded(name, &mut self.text);
        self.text.push('=');
        encoded(value, &mut self.text);
        Ok(())
    }
}

/// The object as a whole.
struct Fields<'a>(&'a mut Form);

impl<'de> DeserializeSeed<'de> for Fields<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Fields<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(name) = map.next_key::<Cow<'de, str>>()? {
            map.next_value_seed(Field {
                form: &mut *self.0,
                name: &name,
                in_list: false,
            })?;
        }
        Ok(())
    }
}

/// One value of it, or an entry of a list that is one.
struct Field<'a> {
    form: &'a mut Form,
    name: &'a str,
    in_list: bool,
}

impl<'de> DeserializeSeed<'de> for Field<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Field<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value")
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        self.form.add(self.name, text)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<(), E> {
        self.form.add(self.name, &value.to_string())
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<(), E> {
        self.form.add(self.name, &value.to_string())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<(), E> {
        self.form.add(self.name, &value.to_string())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<(), E> {
        self.form.add(self.name, &decimal(value))
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.form.add(self.name, "")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        if self.in_list {
            let mut text = String::new();
            Json(&mut text).visit_seq(list)?;
            return self.form.add(self.name, &text);
        }
        while list
            .next_element_seed(Field {
                form: &mut *self.form,
                name: self.name,
                in_list: true,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<(), A::Error> {
        let mut text = String::new();
        Json(&mut text).visit_map(map)?;
        self.form.add(self.name, &text)
    }
}

fn decimal(value: f64) -> String {
    Number::from_f64(value).map_or_else(String::new, |number| number.to_string())
}

/// Writes what is read as JSON again, without the spaces: at most a few times what was read, as a
/// control character or a number may be written longer.
struct Json<'a>(&'a mut String);

impl Json<'_> {
    fn text<E: Error>(self, text: &str) -> Result<(), E> {
        self.0
            .push_str(&serde_json::to_string(text).map_err(E::custom)?);
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Json<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Json<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value")
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        self.text(text)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<(), E> {
        self.0.push_str(&value.to_string());
        Ok(())
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<(), E> {
        self.0.push_str(&value.to_string());
        Ok(())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<(), E> {
        self.0.push_str(&value.to_string());
        Ok(())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<(), E> {
        self.0.push_str(&decimal(value));
        Ok(())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.0.push_str("null");
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        self.0.push('[');
        let start = self.0.len();
        loop {
            let end = self.0.len();
            if end > start {
                self.0.push(',');
            }
            if list.next_element_seed(Json(&mut *self.0))?.is_none() {
                self.0.truncate(end);
                break;
            }
        }
        self.0.push(']');
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.0.push('{');
        let start = self.0.len();
        while let Some(name) = map.next_key::<Cow<'de, str>>()? {
            if self.0.len() > start {
                self.0.push(',');
            }
            Json(&mut *self.0).text(&name)?;
            self.0.push(':');
            map.next_value_seed(Json(&mut *self.0))?;
        }
        self.0.push('}');
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(json: &str) -> String {
        match read(json.as_bytes()) {
            Read::Form(form) => form,
            other => panic!("{json}: {other:?}"),
        }
    }

    #[test]
    fn an_object_is_a_form() {
        assert_eq!(
            form(
                r#" { "name": "Ada & Bob", "n": 3, "on": true, "none": null, "tags": ["a", "b c"],
                    "o": { "k": 1, "l": [1.5, "\"", null, {}, []] }, "in": [[1, 2], { "x": -1 }] } "#
            ),
            "name=Ada+%26+Bob&n=3&on=true&none=&tags=a&tags=b+c\
             &o=%7B%22k%22%3A1%2C%22l%22%3A%5B1.5%2C%22%5C%22%22%2Cnull%2C%7B%7D%2C%5B%5D%5D%7D\
             &in=%5B1%2C2%5D&in=%7B%22x%22%3A-1%7D"
        );
        assert_eq!(form("{}"), "");
        assert_eq!(form(r#"{"a":[]}"#), "");
        for other in ["", "[]", "3", "{", r#"{"a":1} x"#, r#"{"a":1,}"#, "\u{1}"] {
            assert_eq!(read(other.as_bytes()), Read::Other, "{other}");
        }
        let deep = format!("{{\"a\":{}{}}}", "[".repeat(5_000), "]".repeat(5_000));
        assert_eq!(read(deep.as_bytes()), Read::Other);
    }

    #[test]
    fn what_is_written_has_a_bound() {
        let half = MAX_JSON_BYTES / 2;
        for json in [
            // A long name with a long list.
            format!("{{\"{}\":[0{}]}}", "k".repeat(half), ",0".repeat(half / 2)),
            format!("{{\"k\":[0{}]}}", ",0".repeat(MAX_VALUES)),
            format!("{{{}\"z\":0}}", "\"\":0,".repeat(MAX_VALUES)),
            // Names in percent codes.
            format!("{{\"{}\":[0,0,0,0,0,0,0,0]}}", "é".repeat(half / 2)),
        ] {
            assert_eq!(read(json.as_bytes()), Read::TooLarge, "{}", &json[..20]);
        }
        // As much as fits, in letters that take three times their bytes, and nested to the brim.
        let letters = format!("{{\"a\":\"{}\"}}", "é".repeat(MAX_JSON_BYTES / 2 - 10));
        assert!(form(&letters).len() <= MAX_FORM_BYTES);
        let nested = format!(
            "{{\"a\":[[{{}}{}]]}}",
            ",{\"\":0}".repeat(MAX_JSON_BYTES / 8 - 10)
        );
        assert!(form(&nested).len() <= 4 * MAX_FORM_BYTES);
    }
}
