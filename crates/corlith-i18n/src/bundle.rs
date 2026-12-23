//! [`Messages`]: the server's formatter for one language, with its fallbacks.

use std::fmt;
use std::sync::Arc;

use fluent_bundle::types::FluentNumber;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use unic_langid::LanguageIdentifier;

use crate::locale::{self, Moment};
use crate::message::{Arg, Message};

type Bundle = fluent_bundle::concurrent::FluentBundle<Arc<FluentResource>>;

/// The messages of one language as the server formats them: the language's bundle, then
/// its fallbacks (English last), each holding the framework's catalogue, the packages' and
/// the site's overrides, later resources replacing earlier ones' messages.
#[derive(Clone)]
pub struct Messages {
    inner: Arc<Inner>,
}

struct Inner {
    code: String,
    rtl: bool,
    /// Each with the code of its language.
    bundles: Vec<(String, Bundle)>,
}

impl fmt::Debug for Messages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Messages")
            .field("language", &self.inner.code)
            .field("rtl", &self.inner.rtl)
            .field("bundles", &self.inner.bundles.len())
            .finish()
    }
}

fn bundle(code: &str, rtl: bool, resources: &[Arc<FluentResource>]) -> Bundle {
    let language: LanguageIdentifier = code.parse().unwrap_or_default();
    let mut bundle = Bundle::new_concurrent(vec![language]);
    // Placeables are isolated (FSI … PDI) in right-to-left languages only: left-to-right
    // text keeps exactly the characters of its messages.
    bundle.set_use_isolating(rtl);
    bundle.set_formatter(Some(locale::format_value));
    if let Err(error) = bundle.add_builtins() {
        tracing::warn!(?error, "could not add Fluent's built-in functions");
    }
    if let Err(error) = bundle.add_function("DATETIME", locale::datetime) {
        tracing::warn!(?error, "could not add DATETIME");
    }
    for resource in resources {
        bundle.add_resource_overriding(Arc::clone(resource));
    }
    bundle
}

impl Messages {
    /// `layers`: per language tried, in order (the language first, English last), its
    /// language code and resources (later ones replace earlier ones' messages).
    pub fn new(code: &str, rtl: bool, layers: &[(&str, Vec<Arc<FluentResource>>)]) -> Self {
        let bundles = layers
            .iter()
            .map(|(language, resources)| {
                let bundle = bundle(language, rtl && *language == code, resources);
                ((*language).to_owned(), bundle)
            })
            .collect();
        Self {
            inner: Arc::new(Inner {
                code: code.to_owned(),
                rtl,
                bundles,
            }),
        }
    }

    /// The language's code.
    pub fn language(&self) -> &str {
        &self.inner.code
    }

    /// Written right to left.
    pub fn rtl(&self) -> bool {
        self.inner.rtl
    }

    /// Whether some bundle has `id` (`id.attribute` for an attribute).
    pub fn has(&self, id: &str) -> bool {
        self.language_of(id).is_some()
    }

    /// The code of the language [`Messages::format`] takes `id` from (`id.attribute` for an
    /// attribute): another one than [`Messages::language`] where that has no such message.
    pub fn language_of(&self, id: &str) -> Option<&str> {
        let (id, attribute) = split(id);
        let has = |(_, bundle): &&(String, Bundle)| {
            bundle
                .get_message(id)
                .is_some_and(|message| match attribute {
                    Some(attribute) => message.get_attribute(attribute).is_some(),
                    None => message.value().is_some(),
                })
        };
        let (language, _) = self.inner.bundles.iter().find(has)?;
        Some(language)
    }

    /// `message` in this language (its id when no bundle has it).
    pub fn format(&self, message: &Message) -> String {
        let (id, attribute) = split(&message.id);
        let mut args = FluentArgs::with_capacity(message.args.len());
        for (name, value) in &message.args {
            args.set(name.clone(), value_of(value));
        }
        for (_, bundle) in &self.inner.bundles {
            let Some(found) = bundle.get_message(id) else {
                continue;
            };
            let pattern = match attribute {
                Some(attribute) => found.get_attribute(attribute).map(|a| a.value()),
                None => found.value(),
            };
            let Some(pattern) = pattern else {
                continue;
            };
            let mut errors = Vec::new();
            let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
            if !errors.is_empty() {
                tracing::debug!(id = %message.id, ?errors, "a message did not format cleanly");
            }
            return text.into_owned();
        }
        message.id.clone()
    }

    /// The message `id` without arguments.
    pub fn text(&self, id: &str) -> String {
        self.format(&Message::new(id))
    }
}

fn split(id: &str) -> (&str, Option<&str>) {
    match id.split_once('.') {
        Some((id, attribute)) => (id, Some(attribute)),
        None => (id, None),
    }
}

fn value_of(arg: &Arg) -> FluentValue<'static> {
    match arg {
        Arg::Text(text) => FluentValue::String(text.clone().into()),
        Arg::Number(number) => number.as_f64().map_or(FluentValue::Error, |value| {
            FluentValue::Number(FluentNumber::from(value))
        }),
        Arg::Time(time) => FluentValue::Custom(Box::new(Moment::new(*time))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg;

    fn resource(source: &str) -> Arc<FluentResource> {
        Arc::new(FluentResource::try_new(source.to_owned()).expect("parses"))
    }

    fn messages() -> Messages {
        let english = resource(
            "only-english = Only in English\nitems = { $count ->\n    [one] One item\n   *[other] { $count } items\n}\nhello = Hello, { $name }\n    .title = Greeting\nwhen = At { DATETIME($time, dateStyle: \"long\", timeStyle: \"none\") }\nat = At { DATETIME($time, timeStyle: \"short\") }\nboth = { $time }\nbad = { DATETIME($name) }\n",
        );
        let french = resource(
            "items = { $count ->\n    [one] { $count } élément\n   *[other] { $count } éléments\n}\nhello = Bonjour, { $name }\n",
        );
        let override_ = resource("hello = Salut, { $name }\n");
        Messages::new(
            "fr",
            false,
            &[("fr", vec![french, override_]), ("en", vec![english])],
        )
    }

    #[test]
    fn says_which_language_a_message_is_in() {
        let messages = messages();
        assert_eq!(messages.language_of("hello"), Some("fr"));
        assert_eq!(messages.language_of("only-english"), Some("en"));
        assert_eq!(messages.language_of("hello.title"), Some("en"));
        assert_eq!(messages.language_of("nowhere"), None);
    }

    #[test]
    fn formats_in_the_language_then_falls_back() {
        let messages = messages();
        assert_eq!(messages.language(), "fr");
        assert!(!messages.rtl());
        assert_eq!(messages.format(&msg!("hello", name = "Ada")), "Salut, Ada");
        assert_eq!(messages.text("only-english"), "Only in English");
        assert_eq!(messages.text("hello.title"), "Greeting");
        assert_eq!(messages.text("missing"), "missing");
        assert_eq!(messages.text("hello.missing"), "hello.missing");
        assert!(messages.has("hello") && messages.has("hello.title") && !messages.has("nope"));
        assert!(format!("{messages:?}").contains("fr"));
    }

    #[test]
    fn plurals_numbers_and_dates_follow_the_language() {
        let messages = messages();
        assert_eq!(messages.format(&msg!("items", count = 1)), "1 élément");
        // French puts 0 and 1 in "one".
        assert_eq!(messages.format(&msg!("items", count = 0)), "0 élément");
        assert_eq!(
            messages.format(&msg!("items", count = 1500)),
            "1\u{202f}500 éléments"
        );
        let time: chrono::DateTime<chrono::Utc> = "2026-03-01T08:05:00Z".parse().expect("time");
        // Only English has these: they are written the English way.
        assert_eq!(
            messages.format(&msg!("when", time = time)),
            "At March 1, 2026"
        );
        assert_eq!(messages.format(&msg!("at", time = time)), "At 08:05 UTC");
        assert_eq!(
            messages.format(&msg!("both", time = time)),
            "March 1, 2026 08:05 UTC"
        );
        let french = Messages::new(
            "fr",
            false,
            &[(
                "fr",
                vec![resource(
                    "when = Le { DATETIME($time, timeStyle: \"none\") }\n",
                )],
            )],
        );
        assert_eq!(french.format(&msg!("when", time = time)), "Le 1 mars 2026");
        assert_eq!(messages.format(&msg!("bad", name = "x")), "DATETIME()");
        let english = Messages::new(
            "en",
            false,
            &[(
                "en",
                vec![resource(
                    "items = { $count ->\n    [one] One item\n   *[other] { $count } items\n}\n",
                )],
            )],
        );
        assert_eq!(english.format(&msg!("items", count = 1)), "One item");
        assert_eq!(english.format(&msg!("items", count = 0)), "0 items");
        assert_eq!(
            english.format(&msg!("items", count = 12345)),
            "12,345 items"
        );
    }

    #[test]
    fn right_to_left_languages_isolate_placeables() {
        let messages = Messages::new(
            "ar",
            true,
            &[("ar", vec![resource("hi = مرحبا { $name }\n")])],
        );
        assert!(messages.rtl());
        assert_eq!(
            messages.format(&msg!("hi", name = "Ada")),
            "مرحبا \u{2068}Ada\u{2069}"
        );
    }

    #[test]
    fn reference_bombs_stop_at_the_placeable_budget() {
        let mut source = String::from("l0 = xxxxxxxxxx\n");
        for level in 1..=30 {
            source.push_str(&format!(
                "l{level} = {{ l{} }}{{ l{} }}\n",
                level - 1,
                level - 1
            ));
        }
        let messages = Messages::new("en", false, &[("en", vec![resource(&source)])]);
        let text = messages.text("l30");
        assert!(text.len() < 10_000, "{}", text.len());
    }
}
