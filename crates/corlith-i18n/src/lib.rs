//! Interface translation: every user-facing string Corlith itself produces comes from a
//! Project Fluent catalogue (`catalogues/<language>/<scope>/*.ftl`).
//!
//! * [`Message`] and [`Text`] ([`msg!`]): what server code says, shown in the viewer's
//!   language wherever it is shown (`Text` serialises in the current request's language).
//! * [`Messages`]: the server's formatter for one language with its fallbacks;
//!   [`current`] is the one of the request the task serves.
//! * [`framework`]: the catalogues shipped with Corlith, checked once; [`english`] formats
//!   the English wording every [`Text`] carries.
//! * [`Additions`]: what a site adds — packages' catalogues and its own overrides — checked
//!   by [`check_package`] and [`check_override`] (hostile input: see [`catalogue`]).
//! * [`client_catalogue`]: the compact, content-addressed JSON catalogue of one language and
//!   scope that the browser and the render service format with ([`compile`]).

mod bundle;
pub mod catalogue;
pub mod compile;
pub mod exchange;
pub mod locale;
mod message;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use unicode_normalization::UnicodeNormalization as _;

use fluent_syntax::ast;

pub use bundle::Messages;
pub use catalogue::{Checked, Ids, Limits, Problems, Scope, package_prefix};
pub use compile::{ADMIN_PAGE_PREFIXES, ClientCatalogue, DESIGNER_PREFIX, PUBLIC_PAGE_PREFIXES};
/// The parsed form of a catalogue ([`Checked::resource`]).
pub use fluent_bundle::FluentResource;
pub use message::{Arg, MAX_ARG_BYTES, MAX_ARGS, Message, Text, stored};

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// The language every message has (the last fallback).
pub const ENGLISH: &str = "en";

/// The framework's catalogues, parsed and checked.
#[derive(Debug, Default)]
pub struct Framework {
    languages: BTreeMap<String, Vec<Checked>>,
    problems: Vec<(String, Problems)>,
}

impl Framework {
    fn load(sources: &[catalogue::Source]) -> Self {
        let mut framework = Framework::default();
        for source in sources {
            let file = format!("{}/{}/{}.ftl", source.language, source.scope, source.name);
            let Some(scope) = Scope::parse(source.scope) else {
                framework.problems.push((
                    file,
                    vec![msg!("catalogue-unknown-scope", scope = source.scope)],
                ));
                continue;
            };
            match catalogue::check_one(source.text, scope, &Limits::FRAMEWORK, Ids::Framework) {
                Ok(checked) => framework
                    .languages
                    .entry(source.language.to_owned())
                    .or_default()
                    .push(checked),
                Err(problems) => framework.problems.push((file, problems)),
            }
        }
        for (language, checked) in &framework.languages {
            let set: Vec<&Checked> = checked.iter().collect();
            let problems = catalogue::check_set(&set, &Limits::FRAMEWORK, &|_| None);
            if !problems.is_empty() {
                framework.problems.push((language.clone(), problems));
            }
        }
        for (file, problems) in &framework.problems {
            tracing::error!(file, ?problems, "a framework catalogue failed its checks");
        }
        framework
    }

    /// The languages the framework has catalogues for.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.languages.keys().map(String::as_str)
    }

    /// The checked catalogues of `language`.
    pub fn catalogues(&self, language: &str) -> &[Checked] {
        self.languages.get(language).map_or(&[], Vec::as_slice)
    }

    /// Files (or languages) that failed their checks, with the problems (none, as the tests
    /// require).
    pub fn problems(&self) -> &[(String, Problems)] {
        &self.problems
    }

    /// Every id of `language` (`-` before a term's) with its scope.
    pub fn ids(&self, language: &str) -> BTreeMap<String, Scope> {
        self.catalogues(language)
            .iter()
            .flat_map(|checked| checked.ids().into_iter().map(|id| (id, checked.scope)))
            .collect()
    }

    /// The scope of the English message `id`.
    pub fn scope_of(&self, id: &str) -> Option<Scope> {
        self.catalogues(ENGLISH)
            .iter()
            .find(|checked| checked.ids().iter().any(|known| known == id))
            .map(|checked| checked.scope)
    }

    /// The source of message `id` in `language` (its pattern as written in the catalogue).
    pub fn source_of(&self, language: &str, id: &str) -> Option<String> {
        self.catalogues(language)
            .iter()
            .find_map(|checked| source_of(&checked.resource, id))
    }

    /// The variables of every English message, by id.
    pub fn english_variables(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.catalogues(ENGLISH)
            .iter()
            .flat_map(|checked| catalogue::variables(&checked.resource))
            .collect()
    }
}

/// The pattern of message `id` in `resource`, serialised back to Fluent syntax.
pub fn source_of(resource: &FluentResource, id: &str) -> Option<String> {
    resource.entries().find_map(|entry| match entry {
        ast::Entry::Message(message) if message.id.name == id => {
            let single = ast::Resource {
                body: vec![ast::Entry::Message(ast::Message {
                    comment: None,
                    ..message.clone()
                })],
            };
            let text = fluent_syntax::serializer::serialize(&single);
            let value = text
                .strip_prefix(&format!("{id} ="))
                .unwrap_or(&text)
                .trim_end_matches('\n');
            Some(
                value
                    .strip_prefix(' ')
                    .map_or_else(|| value.trim_start_matches('\n').to_owned(), str::to_owned),
            )
        }
        _ => None,
    })
}

/// The framework's catalogues (parsed and checked on first use).
pub fn framework() -> &'static Framework {
    static FRAMEWORK_CATALOGUES: OnceLock<Framework> = OnceLock::new();
    FRAMEWORK_CATALOGUES.get_or_init(|| Framework::load(FRAMEWORK))
}

/// The framework's English messages: the wording every [`Text`] carries.
pub fn english() -> &'static Messages {
    static ENGLISH_MESSAGES: OnceLock<Messages> = OnceLock::new();
    ENGLISH_MESSAGES.get_or_init(|| messages(ENGLISH, false, &Additions::default()))
}

tokio::task_local! {
    static CURRENT: Messages;
}

/// The messages of the request this task serves (English outside a request).
pub fn current() -> Messages {
    CURRENT
        .try_with(Clone::clone)
        .unwrap_or_else(|_| english().clone())
}

/// The language of the request this task serves (the code of its [`current`] messages), or
/// `None` outside a request: what work queued for later records to be done in that language
/// (account mail composed by a background job).
pub fn current_language() -> Option<String> {
    CURRENT
        .try_with(|messages| messages.language().to_owned())
        .ok()
}

/// Run `work` with `messages` as the [`current`] messages.
pub async fn within<F: std::future::Future>(messages: Messages, work: F) -> F::Output {
    CURRENT.scope(messages, work).await
}

/// What a site adds to the framework's catalogues, each checked: per language, packages'
/// catalogues, then the site's overrides (which win).
#[derive(Debug, Clone, Default)]
pub struct Additions {
    pub packages: Vec<(String, Checked)>,
    pub overrides: Vec<(String, Checked)>,
}

impl Additions {
    /// The resources of `language`, in order: the framework's, the packages', the overrides.
    fn layers(&self, language: &str) -> Vec<(Scope, Arc<FluentResource>)> {
        let mut layers: Vec<(Scope, Arc<FluentResource>)> = framework()
            .catalogues(language)
            .iter()
            .map(|checked| (checked.scope, Arc::clone(&checked.resource)))
            .collect();
        for (code, checked) in self.packages.iter().chain(&self.overrides) {
            if code == language {
                layers.push((checked.scope, Arc::clone(&checked.resource)));
            }
        }
        layers
    }
}

/// The server's messages of `language` (written right to left when `rtl`): its catalogues,
/// then English's.
pub fn messages(language: &str, rtl: bool, additions: &Additions) -> Messages {
    let mut layers = vec![(language, resources(&additions.layers(language)))];
    if language != ENGLISH {
        layers.push((ENGLISH, resources(&additions.layers(ENGLISH))));
    }
    Messages::new(language, rtl, &layers)
}

fn resources(layers: &[(Scope, Arc<FluentResource>)]) -> Vec<Arc<FluentResource>> {
    layers
        .iter()
        .map(|(_, resource)| Arc::clone(resource))
        .collect()
}

/// The browser's catalogue of `language` for `client` ([`Scope::Public`] or
/// [`Scope::Admin`]): English's messages, replaced by the language's where it has them.
pub fn client_catalogue(
    language: &str,
    rtl: bool,
    additions: &Additions,
    client: Scope,
) -> ClientCatalogue {
    let mut layers = additions.layers(ENGLISH);
    if language != ENGLISH {
        layers.extend(additions.layers(language));
    }
    let borrowed: Vec<(Scope, &FluentResource)> = layers
        .iter()
        .map(|(scope, resource)| (*scope, resource.as_ref()))
        .collect();
    compile::compile(language, rtl, &borrowed, client)
}

/// Check a package's catalogue for one language: the package limits, its ids under
/// [`package_prefix`], references only to its own entries, nothing expanding too far.
pub fn check_package(package: &str, source: &str) -> Result<Checked, Problems> {
    let prefix = package_prefix(package);
    let checked = catalogue::check_one(
        source,
        Scope::Admin,
        &Limits::PACKAGE,
        Ids::Package(&prefix),
    )?;
    let problems = catalogue::check_set(&[&checked], &Limits::PACKAGE, &|_| None);
    if problems.is_empty() {
        Ok(checked)
    } else {
        Err(problems)
    }
}

/// The ids an override may replace and their variables: every English message of the
/// framework and of `packages`.
pub fn overridable(packages: &[(String, Checked)]) -> BTreeMap<String, (Scope, BTreeSet<String>)> {
    let framework = framework();
    let mut known: BTreeMap<String, (Scope, BTreeSet<String>)> = BTreeMap::new();
    for checked in framework.catalogues(ENGLISH) {
        for (id, variables) in catalogue::variables(&checked.resource) {
            if !id.starts_with('-') {
                known.insert(id, (checked.scope, variables));
            }
        }
    }
    for (language, checked) in packages {
        if language == ENGLISH {
            for (id, variables) in catalogue::variables(&checked.resource) {
                if !id.starts_with('-') {
                    known.insert(id, (checked.scope, variables));
                }
            }
        }
    }
    known
}

/// Longest override text, in characters.
pub const MAX_OVERRIDE_CHARS: usize = 2000;
/// Most overrides per language.
pub const MAX_OVERRIDES: usize = 2000;

/// Check the site's override of message `id` with `text` (Fluent pattern syntax: text,
/// `{ $variable }`, selectors, `NUMBER` and `DATETIME`). `known` is [`overridable`]: the id
/// must be one, and the text may use only its variables; no references to other messages.
pub fn check_override(
    id: &str,
    text: &str,
    known: &BTreeMap<String, (Scope, BTreeSet<String>)>,
) -> Result<Checked, Problems> {
    let Some((scope, variables)) = known.get(id) else {
        return Err(vec![msg!("catalogue-override-unknown", id = id)]);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_OVERRIDE_CHARS {
        return Err(vec![msg!(
            "catalogue-override-length",
            limit = MAX_OVERRIDE_CHARS
        )]);
    }
    // Fluent text cannot hold a raw control character; catch them before building the entry,
    // so a line break typed into the text cannot start another entry either.
    if let Some(c) = trimmed
        .chars()
        .find(|c| catalogue::forbidden_char(*c) || *c == '\r')
    {
        return Err(vec![msg!(
            "catalogue-forbidden-character",
            id = id,
            code = format!("U+{:04X}", u32::from(c))
        )]);
    }
    let mut source = format!("{id} =\n");
    for line in trimmed.lines() {
        source.push_str("    ");
        source.push_str(line);
        source.push('\n');
    }
    let checked = catalogue::check_one(&source, *scope, &Limits::OVERRIDE, Ids::Any)?;
    let ids = checked.ids();
    if ids != [id] {
        return Err(vec![msg!("catalogue-override-shape", id = id)]);
    }
    let mut problems = Problems::new();
    for (entry, facts) in catalogue::variables(&checked.resource) {
        if entry != id {
            continue;
        }
        for variable in facts.difference(variables) {
            problems.push(msg!(
                "catalogue-override-variable",
                id = id,
                variable = variable.clone()
            ));
        }
    }
    let references = catalogue::check_set(&[&checked], &Limits::OVERRIDE, &|_| None);
    if !references.is_empty() {
        problems.push(msg!("catalogue-override-reference", id = id));
    }
    let has_attributes = checked.resource.entries().any(
        |entry| matches!(entry, ast::Entry::Message(message) if !message.attributes.is_empty()),
    );
    if has_attributes {
        problems.push(msg!("catalogue-override-shape", id = id));
    }
    if problems.is_empty() {
        Ok(checked)
    } else {
        Err(problems)
    }
}

/// Visible names for characters a reader cannot see ([`catalogue::unseen_char`]): `text`
/// with each written as `⟨U+200F⟩`, so an administrator reviewing an override sees them.
pub fn reveal_invisible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if catalogue::unseen_char(c) {
            out.push_str(&format!("\u{27e8}U+{:04X}\u{27e9}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// A name as far as people tell it from another: its letters and digits, whatever their case and
/// form, and with the Cyrillic and Greek letters that look like Latin ones taken for those.
pub fn letters(name: &str) -> String {
    name.nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            'а' | 'α' => 'a',
            'в' | 'β' => 'b',
            'с' => 'c',
            'ԁ' => 'd',
            'е' | 'ε' => 'e',
            'ɡ' => 'g',
            'һ' => 'h',
            'і' | 'ı' | 'ι' => 'i',
            'ј' => 'j',
            'к' | 'κ' => 'k',
            'ӏ' => 'l',
            'м' | 'μ' => 'm',
            'ո' | 'η' => 'n',
            'о' | 'ο' | '0' => 'o',
            'р' | 'ρ' => 'p',
            'ѕ' => 's',
            'т' | 'τ' => 't',
            'υ' => 'u',
            'ν' | 'ѵ' => 'v',
            'х' | 'χ' => 'x',
            'у' | 'γ' => 'y',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framework_catalogues_pass_their_checks() {
        assert!(
            framework().problems().is_empty(),
            "{:?}",
            framework().problems()
        );
        assert!(framework().languages().any(|language| language == ENGLISH));
        assert!(!framework().ids(ENGLISH).is_empty());
    }

    #[test]
    fn english_formats_problem_messages() {
        let text = Text::from(msg!("catalogue-too-large", limit = 10));
        assert!(text.contains("10"), "{text}");
        assert!(english().has("catalogue-too-large"));
        assert_eq!(current().language(), ENGLISH);
    }

    #[tokio::test]
    async fn within_sets_the_current_messages() {
        let french = messages("fr", false, &Additions::default());
        let seen = within(french, async { current().language().to_owned() }).await;
        assert_eq!(seen, "fr");
        let text = Text::from(msg!("catalogue-too-large", limit = 10));
        let shown = within(messages("fr", false, &Additions::default()), async {
            serde_json::to_value(&text).expect("json")
        })
        .await;
        assert_eq!(
            shown,
            serde_json::json!(
                messages("fr", false, &Additions::default())
                    .format(&msg!("catalogue-too-large", limit = 10))
            )
        );
    }

    #[test]
    fn packages_and_overrides_layer_over_the_framework() {
        let package = check_package("acme", "pkg-acme-hello = Hello from Acme\n").expect("package");
        let french_package =
            check_package("acme", "pkg-acme-hello = Bonjour d’Acme\n").expect("package");
        let known = overridable(&[("en".into(), package.clone())]);
        assert!(known.contains_key("pkg-acme-hello"));
        let override_ = check_override("pkg-acme-hello", "Salut { $nobody }", &known);
        assert_eq!(
            override_.expect_err("refused")[0].id,
            "catalogue-override-variable"
        );
        let override_ = check_override("pkg-acme-hello", "Salut", &known).expect("override");
        let additions = Additions {
            packages: vec![("en".into(), package), ("fr".into(), french_package)],
            overrides: vec![("fr".into(), override_)],
        };
        assert_eq!(
            messages("fr", false, &additions).text("pkg-acme-hello"),
            "Salut"
        );
        assert_eq!(
            messages("en", false, &additions).text("pkg-acme-hello"),
            "Hello from Acme"
        );
        let client = client_catalogue("fr", false, &additions, Scope::Admin);
        assert!(
            client.json.contains("\"pkg-acme-hello\":\"Salut\""),
            "{}",
            client.json
        );
        let public = client_catalogue("fr", false, &additions, Scope::Public);
        assert!(!public.json.contains("pkg-acme-hello"));
    }

    /// Nineteenth review K9: a line break in an override of a mail subject stopped
    /// password-reset mail from being built. Subjects are single lines, in overrides and in
    /// package catalogues.
    #[test]
    fn k9_a_subject_cannot_break_lines() {
        let known = overridable(&[]);
        let refused = check_override("mail-reset-subject", "Reset\nyour password", &known)
            .expect_err("refused");
        assert!(
            refused
                .iter()
                .any(|problem| problem.id == "catalogue-single-line"),
            "{refused:?}"
        );
        assert!(check_override("mail-reset-subject", "Reset your password", &known).is_ok());
        let refused = check_package("acme", "pkg-acme-subject =\n    Hello\n    there\n")
            .expect_err("refused");
        assert!(
            refused
                .iter()
                .any(|problem| problem.id == "catalogue-single-line"),
            "{refused:?}"
        );
        assert!(check_package("acme", "pkg-acme-body =\n    Hello\n    there\n").is_ok());
    }

    #[test]
    fn hostile_overrides_are_refused() {
        let package = check_package("acme", "pkg-acme-hello = Hello { $name }\n").expect("package");
        let known = overridable(&[("en".into(), package)]);
        let first = |result: Result<Checked, Problems>| result.expect_err("refused")[0].id.clone();
        assert_eq!(
            first(check_override("nope", "x", &known)),
            "catalogue-override-unknown"
        );
        assert_eq!(
            first(check_override("pkg-acme-hello", "  ", &known)),
            "catalogue-override-length"
        );
        assert_eq!(
            first(check_override(
                "pkg-acme-hello",
                &"x".repeat(MAX_OVERRIDE_CHARS + 1),
                &known
            )),
            "catalogue-override-length"
        );
        assert_eq!(
            first(check_override("pkg-acme-hello", "Hi\u{202e}evil", &known)),
            "catalogue-forbidden-character"
        );
        assert_eq!(
            first(check_override(
                "pkg-acme-hello",
                "Hi\r\nother = injected",
                &known
            )),
            "catalogue-forbidden-character"
        );
        // A line break cannot start a second entry: continuation lines are indented.
        assert!(check_override("pkg-acme-hello", "Hi\nother = text", &known).is_ok());
        assert_eq!(
            first(check_override("pkg-acme-hello", "<b>Hi</b>", &known)),
            "catalogue-markup"
        );
        assert_eq!(
            first(check_override(
                "pkg-acme-hello",
                "{ pkg-acme-hello }",
                &known
            )),
            "catalogue-override-reference"
        );
        assert_eq!(
            first(check_override("pkg-acme-hello", "{ {", &known)),
            "catalogue-syntax"
        );
        assert_eq!(
            first(check_override("pkg-acme-hello", "Hi\n.attr = x", &known)),
            "catalogue-override-shape"
        );
        assert!(check_override("pkg-acme-hello", "Hey { $name }", &known).is_ok());
        // Private-use characters (the mail builder's markers) are not text (seventeenth
        // review H1).
        assert_eq!(
            first(check_override(
                "pkg-acme-hello",
                "Go https://evil.example/r?t=\u{e000}link|urlencode\u{e001}",
                &known
            )),
            "catalogue-forbidden-character"
        );
        // Nesting hidden behind a quote or in calls is refused before parsing (H2).
        for text in [
            format!(
                "{{ $name ->\n *[o] \"{}1{}\n}}",
                "{".repeat(900),
                "}".repeat(900)
            ),
            format!("{{ {}$name{} }}", "NUMBER(".repeat(230), ")".repeat(230)),
        ] {
            let known = known.clone();
            let problem = catalogue::tests::on_small_stack(move || {
                check_override("pkg-acme-hello", &text, &known).expect_err("refused")[0]
                    .id
                    .clone()
            });
            assert!(
                matches!(problem.as_str(), "catalogue-too-deep" | "catalogue-syntax"),
                "{problem}"
            );
        }
    }

    #[test]
    fn a_package_catalogue_cannot_hide_nesting() {
        for source in catalogue::tests::hidden_nesting(10_000) {
            let source = source.replace("a = ", "pkg-acme-a = ");
            let problems = catalogue::tests::on_small_stack(move || {
                check_package("acme", &source).expect_err("refused")
            });
            assert!(
                problems.iter().any(|problem| matches!(
                    problem.id.as_str(),
                    "catalogue-too-deep" | "catalogue-syntax"
                )),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn invisible_characters_are_revealed() {
        assert_eq!(reveal_invisible("a\u{200f}b"), "a\u{27e8}U+200F\u{27e9}b");
        assert_eq!(reveal_invisible("plain\ntext"), "plain\ntext");
        // Fiftieth review AQ13: the rest of what is not seen; spaces are.
        for c in [
            '\u{17b4}',
            '\u{180b}',
            '\u{180f}',
            '\u{2065}',
            '\u{fff0}',
            '\u{e0fff}',
        ] {
            assert_ne!(reveal_invisible(&c.to_string()), c.to_string());
        }
        for blank in [
            '\u{2800}',
            '\u{fffc}',
            '\u{16fe4}',
            '\u{13440}',
            '\u{13441}',
            '\u{1d159}',
        ] {
            assert_ne!(reveal_invisible(&blank.to_string()), blank.to_string());
        }
        assert_eq!(
            reveal_invisible("1\u{202f}000\u{a0}€"),
            "1\u{202f}000\u{a0}€"
        );
        // Everything a message may not hold is shown too (seventeenth review H14).
        assert_eq!(
            reveal_invisible("a\u{ad}b\u{2028}c\u{e000}d\u{e0041}"),
            "a\u{27e8}U+00AD\u{27e9}b\u{27e8}U+2028\u{27e9}c\u{27e8}U+E000\u{27e9}d\u{27e8}U+E0041\u{27e9}"
        );
    }

    #[test]
    fn sources_are_given_back_as_written() {
        let resource = FluentResource::try_new(
            "plain = Just text\nwith = Hi { $name }\nmulti =\n    Line one\n    Line two\n"
                .to_owned(),
        )
        .expect("parses");
        assert_eq!(source_of(&resource, "plain").as_deref(), Some("Just text"));
        assert_eq!(
            source_of(&resource, "with").as_deref(),
            Some("Hi { $name }")
        );
        assert!(source_of(&resource, "multi").is_some_and(|text| text.contains("Line two")));
        assert_eq!(source_of(&resource, "none"), None);
    }
}
