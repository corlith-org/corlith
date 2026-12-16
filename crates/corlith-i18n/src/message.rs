//! What the server says to people: a [`Message`] (an id in the interface catalogue and its
//! arguments) or plain text, together a [`Text`].
//!
//! A `Text` made from a message keeps the message, so whoever shows it can show it in the
//! viewer's language ([`Text::localized`]); it also carries its English wording, which is what
//! it dereferences to, how it is logged and what code that only knows `&str` sees. Serialising
//! a `Text` writes it in the language of the request the task serves
//! ([`crate::current`]); storing one and reading it back later (a flash message across a
//! redirect) goes through [`stored`], which keeps the message itself.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, Serializer};

/// Most arguments one message may carry.
pub const MAX_ARGS: usize = 16;
/// Longest text argument kept, in bytes (longer text is cut at a character boundary).
pub const MAX_ARG_BYTES: usize = 4096;

/// One argument of a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arg {
    /// Plain text (a title, a name): shown as text, never as markup.
    Text(String),
    /// A number: chooses plural forms and is written the language's way.
    Number(serde_json::Number),
    /// A moment: written as a date and time the language's way.
    Time(DateTime<Utc>),
}

impl Arg {
    fn text(mut value: String) -> Self {
        if value.len() > MAX_ARG_BYTES {
            let mut end = MAX_ARG_BYTES;
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            value.truncate(end);
        }
        Self::Text(value)
    }
}

impl From<&str> for Arg {
    fn from(value: &str) -> Self {
        Self::text(value.to_owned())
    }
}

impl From<String> for Arg {
    fn from(value: String) -> Self {
        Self::text(value)
    }
}

impl From<&String> for Arg {
    fn from(value: &String) -> Self {
        Self::text(value.clone())
    }
}

impl From<&Text> for Arg {
    fn from(value: &Text) -> Self {
        Self::text(value.english.clone())
    }
}

macro_rules! integer_args {
    ($($ty:ty),*) => {$(
        impl From<$ty> for Arg {
            fn from(value: $ty) -> Self {
                Self::Number(serde_json::Number::from(value))
            }
        }
        impl From<&$ty> for Arg {
            fn from(value: &$ty) -> Self {
                Self::Number(serde_json::Number::from(*value))
            }
        }
    )*};
}
integer_args!(i32, i64, u32, u64, usize, u8, u16);

impl From<f64> for Arg {
    fn from(value: f64) -> Self {
        serde_json::Number::from_f64(value)
            .map_or_else(|| Self::text(value.to_string()), Self::Number)
    }
}

impl From<DateTime<Utc>> for Arg {
    fn from(value: DateTime<Utc>) -> Self {
        Self::Time(value)
    }
}

impl From<&DateTime<Utc>> for Arg {
    fn from(value: &DateTime<Utc>) -> Self {
        Self::Time(*value)
    }
}

/// A message of the interface catalogue: its id and its arguments. Build one with
/// [`msg!`](crate::msg).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, Arg>,
}

impl Message {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            args: BTreeMap::new(),
        }
    }

    /// With the argument `name` (at most [`MAX_ARGS`]; more are dropped).
    #[must_use]
    pub fn arg(mut self, name: &str, value: impl Into<Arg>) -> Self {
        if self.args.len() < MAX_ARGS || self.args.contains_key(name) {
            self.args.insert(name.to_owned(), value.into());
        }
        self
    }
}

/// `msg!("id")`, `msg!("id", name = value, count = n)`: a [`Message`]. Argument names are the
/// message's variables (`{ $name }`); values are text, numbers or times ([`Arg`]).
#[macro_export]
macro_rules! msg {
    ($id:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::Message::new($id)$(.arg(stringify!($name), $value))*
    };
}

/// Text shown to people: a message (shown in the viewer's language) or plain text (shown as
/// it is). Dereferences to its English wording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text {
    english: String,
    message: Option<Message>,
}

impl Text {
    /// Plain text, shown as it is in every language (user content, names, codes).
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            english: text.into(),
            message: None,
        }
    }

    /// The message's text, its English wording from the framework's catalogue.
    pub fn message(message: Message) -> Self {
        Self {
            english: crate::english().format(&message),
            message: Some(message),
        }
    }

    /// `message` where a catalogue has it, else `text` (in every language): how a package's
    /// manifest text (a permission's title) is translated by the package's own catalogue.
    pub fn translatable(message: Message, text: impl Into<String>) -> Self {
        Self {
            english: text.into(),
            message: Some(message),
        }
    }

    /// The English wording (or the plain text).
    pub fn as_str(&self) -> &str {
        &self.english
    }

    /// The message, when this is one.
    pub fn as_message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    /// In `messages`' language (plain text as it is).
    pub fn localized(&self, messages: &crate::Messages) -> String {
        match &self.message {
            Some(message) if messages.has(&message.id) => messages.format(message),
            _ => self.english.clone(),
        }
    }

    /// In the language of the request this task serves ([`crate::current`]).
    pub fn current(&self) -> String {
        match &self.message {
            Some(_) => self.localized(&crate::current()),
            None => self.english.clone(),
        }
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.english
    }
}

impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        &self.english
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        &self.english
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.english)
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.english == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.english == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        &self.english == other
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}

impl From<&String> for Text {
    fn from(text: &String) -> Self {
        Self::plain(text.clone())
    }
}

impl From<std::borrow::Cow<'_, str>> for Text {
    fn from(text: std::borrow::Cow<'_, str>) -> Self {
        Self::plain(text.into_owned())
    }
}

impl From<Message> for Text {
    fn from(message: Message) -> Self {
        Self::message(message)
    }
}

impl From<&Text> for Text {
    fn from(text: &Text) -> Self {
        text.clone()
    }
}

/// Written in the current request's language.
impl Serialize for Text {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.current())
    }
}

/// Read as plain text.
impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::plain)
    }
}

/// `#[serde(with = "corlith_i18n::stored")]`: a [`Text`] kept for later (a session, a queue):
/// the message itself when it is one, so it is shown in the language of whoever reads it.
pub mod stored {
    use super::{Message, Text};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Plain(String),
        Message { text: String, message: Message },
    }

    pub fn serialize<S: Serializer>(text: &Text, serializer: S) -> Result<S::Ok, S::Error> {
        match &text.message {
            Some(message) => Stored::Message {
                text: text.english.clone(),
                message: message.clone(),
            },
            None => Stored::Plain(text.english.clone()),
        }
        .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Text, D::Error> {
        Ok(match Stored::deserialize(deserializer)? {
            Stored::Plain(text) => Text::plain(text),
            Stored::Message { text, message } => Text {
                english: text,
                message: Some(message),
            },
        })
    }

    /// The same for a list.
    pub mod list {
        use super::super::Text;
        use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};

        #[derive(Deserialize)]
        struct One(#[serde(with = "super")] Text);

        pub fn serialize<S: Serializer>(texts: &[Text], serializer: S) -> Result<S::Ok, S::Error> {
            #[derive(serde::Serialize)]
            struct Ref<'a>(#[serde(with = "super")] &'a Text);
            let mut seq = serializer.serialize_seq(Some(texts.len()))?;
            for text in texts {
                seq.serialize_element(&Ref(text))?;
            }
            seq.end()
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Vec<Text>, D::Error> {
            Ok(Vec::<One>::deserialize(deserializer)?
                .into_iter()
                .map(|one| one.0)
                .collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_bounded() {
        let mut message = Message::new("x");
        for index in 0..40 {
            message = message.arg(&format!("a{index}"), index);
        }
        assert_eq!(message.args.len(), MAX_ARGS);
        let long = "é".repeat(MAX_ARG_BYTES);
        let Arg::Text(kept) = Arg::from(long.as_str()) else {
            panic!("text")
        };
        assert!(kept.len() <= MAX_ARG_BYTES && kept.chars().all(|c| c == 'é'));
        assert_eq!(Arg::from(f64::NAN), Arg::Text("NaN".into()));
        assert!(matches!(Arg::from(1.5), Arg::Number(_)));
        assert!(matches!(Arg::from(&3u64), Arg::Number(_)));
        assert!(matches!(Arg::from(Utc::now()), Arg::Time(_)));
    }

    #[test]
    fn plain_text_compares_and_stores_as_text() {
        let text = Text::from("Saved.");
        assert_eq!(text, "Saved.");
        assert_eq!(&*text, "Saved.");
        assert_eq!(text.to_string(), "Saved.");
        assert!(text.as_message().is_none());
        assert_eq!(["a".into(), Text::from("b")].join(", "), "a, b");
        #[derive(Serialize, Deserialize)]
        struct Kept(#[serde(with = "stored")] Text);
        let json = serde_json::to_value(Kept(text.clone())).expect("json");
        assert_eq!(json, serde_json::json!("Saved."));
        let back: Kept = serde_json::from_value(json).expect("back");
        assert_eq!(back.0, text);
        let plain: Text = serde_json::from_value(serde_json::json!("x")).expect("plain");
        assert_eq!(plain, Text::plain("x"));
    }

    #[test]
    fn a_stored_message_keeps_its_id_and_arguments() {
        #[derive(Serialize, Deserialize)]
        struct Kept(#[serde(with = "stored::list")] Vec<Text>);
        let message = crate::msg!("test-greeting", name = "Ada");
        let text = Text::from(message.clone());
        let json = serde_json::to_value(Kept(vec![text.clone(), Text::plain("p")])).expect("json");
        assert_eq!(json[0]["message"]["id"], "test-greeting");
        assert_eq!(json[0]["message"]["args"]["name"]["text"], "Ada");
        assert_eq!(json[1], "p");
        let back: Kept = serde_json::from_value(json).expect("back");
        assert_eq!(back.0[0].as_message(), Some(&message));
        assert_eq!(back.0[0], text);
    }

    #[test]
    fn a_message_no_catalogue_has_falls_back_to_its_text() {
        let text = Text::translatable(Message::new("pkg-acme-title"), "Acme title");
        assert_eq!(text, "Acme title");
        assert_eq!(text.current(), "Acme title");
        assert_eq!(text.localized(crate::english()), "Acme title");
    }
}
