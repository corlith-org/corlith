//! The `[theme]` section of a theme package's manifest.
//!
//! ```toml
//! kind = "theme"
//! id = "harbour"
//! name = "Harbour"
//! version = "1.0.0"
//! api_version = "0.2"
//!
//! [theme]
//! stylesheets = ["theme.css"]                  # files under assets/, in order
//! zones = ["header", "navigation", "sidebar_end", "footer"]
//! arrangements = { item = "sidebar_end" }      # per page kind; others are "single"
//!
//! [[theme.fonts]]
//! family = "Harbour Sans"
//! file = "fonts/harbour-sans.woff2"
//! weight = 400
//!
//! [theme.tokens]                               # defaults of the settings
//! text = "#1b1f24"
//! background = "#ffffff"
//! body_font = "Harbour Sans"
//!
//! [theme.options.density]
//! type = "choice"
//! title = "Density"
//! choices = ["comfortable", "compact"]
//! default = "comfortable"
//! ```
//!
//! Everything is data: a theme has no code, no capabilities, no hooks, no routes and no
//! permissions (the plugin manifest refuses them for a theme package).

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Identifier, ValidationErrors, msg};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::vocabulary::{Arrangement, PageKind, Zone};

/// Most stylesheets one theme lists.
pub const MAX_STYLESHEETS: usize = 8;
/// Most fonts one theme declares.
pub const MAX_FONTS: usize = 16;
/// Most options one theme declares.
pub const MAX_OPTIONS: usize = 16;
/// Most choices of one option.
pub const MAX_CHOICES: usize = 16;
const MAX_TITLE: usize = 120;
const MAX_DESCRIPTION: usize = 500;
const MAX_FAMILY: usize = 64;

/// A theme's declaration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeSpec {
    /// Stylesheets under `assets/`, applied in this order.
    #[serde(default)]
    pub stylesheets: Vec<String>,
    /// The zones its pages have (the page content is always there).
    #[serde(default)]
    pub zones: Vec<Zone>,
    /// The arrangement of each kind of page (`single` when not named).
    #[serde(default)]
    pub arrangements: BTreeMap<PageKind, Arrangement>,
    /// Font files the theme brings (each becomes a `@font-face` Corlith writes).
    #[serde(default)]
    pub fonts: Vec<FontSpec>,
    /// Defaults of the design tokens (the settings site builders may change).
    #[serde(default)]
    pub tokens: Tokens,
    /// Colours for visitors who ask for a dark colour scheme (`[theme.dark]`: colour tokens by
    /// name; a token left out takes Corlith's own dark value). Empty: the theme has no dark set
    /// of its own, and a site may still give one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: BTreeMap<String, String>,
    /// The theme's own options, shown as classes on the page root.
    #[serde(default)]
    pub options: BTreeMap<Identifier, OptionSpec>,
}

/// One font file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontSpec {
    /// Letters, digits, spaces and hyphens.
    pub family: String,
    /// Path under `assets/` (WOFF2, WOFF, TrueType or OpenType).
    pub file: String,
    #[serde(default = "normal_weight")]
    pub weight: u16,
    #[serde(default)]
    pub style: FontStyle,
}

fn normal_weight() -> u16 {
    400
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

impl FontStyle {
    pub fn name(self) -> &'static str {
        match self {
            FontStyle::Normal => "normal",
            FontStyle::Italic => "italic",
        }
    }
}

/// Generic font stacks every theme may name besides its own families.
pub const FONT_STACKS: &[(&str, &str)] = &[
    (
        "system",
        "system-ui,-apple-system,\"Segoe UI\",Roboto,\"Helvetica Neue\",Arial,sans-serif",
    ),
    ("sans", "\"Helvetica Neue\",Arial,sans-serif"),
    ("serif", "Georgia,\"Times New Roman\",serif"),
    ("mono", "ui-monospace,Menlo,Consolas,monospace"),
];

/// The design tokens: colours as `#rrggbb`, fonts as a declared family or a generic stack
/// ([`FONT_STACKS`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Tokens {
    pub text: String,
    pub muted: String,
    pub background: String,
    pub surface: String,
    pub accent: String,
    pub accent_text: String,
    pub link: String,
    pub body_font: String,
    pub heading_font: String,
}

impl Default for Tokens {
    /// Corlith's own built-in look (every pair passes WCAG AA).
    fn default() -> Self {
        Self {
            text: "#1d2330".to_owned(),
            muted: "#4b5565".to_owned(),
            background: "#ffffff".to_owned(),
            surface: "#f3f5f8".to_owned(),
            accent: "#1f4fd1".to_owned(),
            accent_text: "#ffffff".to_owned(),
            link: "#1f4fd1".to_owned(),
            body_font: "system".to_owned(),
            heading_font: "system".to_owned(),
        }
    }
}

/// The colour tokens, by name.
pub const COLOUR_TOKENS: &[&str] = &[
    "text",
    "muted",
    "background",
    "surface",
    "accent",
    "accent_text",
    "link",
];
/// Corlith's own dark colour set (the frontend's `tokens.css`): what a dark set starts from.
/// Every pair passes the contrast checks.
pub const DARK_COLOURS: &[(&str, &str)] = &[
    ("text", "#e8eaed"),
    ("muted", "#aab2bd"),
    ("background", "#15181c"),
    ("surface", "#1f2329"),
    ("accent", "#8ab4f8"),
    ("accent_text", "#0b1d3a"),
    ("link", "#8ab4f8"),
];

/// The font tokens, by name.
pub const FONT_TOKENS: &[&str] = &["body_font", "heading_font"];

impl Tokens {
    /// The value of token `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        Some(match name {
            "text" => &self.text,
            "muted" => &self.muted,
            "background" => &self.background,
            "surface" => &self.surface,
            "accent" => &self.accent,
            "accent_text" => &self.accent_text,
            "link" => &self.link,
            "body_font" => &self.body_font,
            "heading_font" => &self.heading_font,
            _ => return None,
        })
    }

    /// Set token `name` (unknown names are ignored: callers check them first).
    pub fn set(&mut self, name: &str, value: String) {
        match name {
            "text" => self.text = value,
            "muted" => self.muted = value,
            "background" => self.background = value,
            "surface" => self.surface = value,
            "accent" => self.accent = value,
            "accent_text" => self.accent_text = value,
            "link" => self.link = value,
            "body_font" => self.body_font = value,
            "heading_font" => self.heading_font = value,
            _ => {}
        }
    }
}

/// One option of the theme's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionSpec {
    #[serde(rename = "type")]
    pub kind: OptionKind,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The values of a `choice` (identifiers).
    #[serde(default)]
    pub choices: Vec<Identifier>,
    /// A choice's value or a boolean.
    #[serde(default)]
    pub default: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptionKind {
    /// One of `choices`; shown as the class `theme-<option>-<value>`.
    Choice,
    /// On or off; shown as the class `theme-<option>` when on.
    Boolean,
}

impl OptionSpec {
    /// Whether `value` is valid for this option.
    pub fn accepts(&self, value: &Value) -> bool {
        match self.kind {
            OptionKind::Choice => value
                .as_str()
                .is_some_and(|value| self.choices.iter().any(|choice| choice.as_str() == value)),
            OptionKind::Boolean => value.is_boolean(),
        }
    }

    /// The value when nothing is set.
    pub fn default_value(&self) -> Value {
        match (&self.default, self.kind) {
            (Some(value), _) if self.accepts(value) => value.clone(),
            (_, OptionKind::Choice) => self
                .choices
                .first()
                .map_or(Value::Null, |choice| Value::String(choice.to_string())),
            (_, OptionKind::Boolean) => Value::Bool(false),
        }
    }
}

/// Whether `value` is a colour token value: `#rrggbb` in lower case.
pub fn is_colour(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Font family names a theme may not declare (compared ignoring case): the families
/// Corlith's own pages fall back to and CSS's generic families. A theme font under one of
/// these names would replace that font in Corlith's own stacks wherever the theme's tokens
/// are loaded (thirteenth review D9).
pub const RESERVED_FAMILIES: &[&str] = &[
    "-apple-system",
    "arial",
    "cascadia code",
    "consolas",
    "cursive",
    "emoji",
    "fangsong",
    "fantasy",
    "georgia",
    "helvetica",
    "helvetica neue",
    "math",
    "menlo",
    "monospace",
    "roboto",
    "sans-serif",
    "segoe ui",
    "serif",
    "sfmono-regular",
    "system-ui",
    "times new roman",
    "ui-monospace",
    "ui-rounded",
    "ui-sans-serif",
    "ui-serif",
];

/// Whether `family` is one of the [`RESERVED_FAMILIES`].
pub fn is_reserved_family(family: &str) -> bool {
    let lower = family.to_ascii_lowercase();
    RESERVED_FAMILIES.contains(&lower.as_str())
}

/// Whether `family` is a plain font family name.
pub fn is_family(family: &str) -> bool {
    !family.trim().is_empty()
        && family.len() <= MAX_FAMILY
        && family.trim() == family
        && family
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
        && !family.contains("  ")
}

/// Whether a path under `assets/` is plain: `/`-separated segments of `[A-Za-z0-9._-]`,
/// none of them `.` or `..`, none starting with a dot. Theme files are addressed in URLs
/// without encoding, so nothing else is accepted.
pub fn is_plain_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 200
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

fn text(errors: &mut ValidationErrors, field: &str, value: &str, max: usize, required: bool) {
    if required && value.trim().is_empty() {
        errors.add(field, msg!("theme-must-not-be-empty"));
    }
    if value.len() > max {
        errors.add(field, msg!("theme-text-too-long", max = max));
    }
    if value.chars().any(|c| {
        c.is_control()
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    }) {
        errors.add(field, msg!("theme-bidi-characters"));
    }
}

impl ThemeSpec {
    /// The dark colour set before any site setting: Corlith's own ([`DARK_COLOURS`]) with the
    /// theme's `dark` colours over it. Fonts are the light set's.
    pub fn dark_defaults(&self) -> Tokens {
        let mut tokens = self.tokens.clone();
        for (name, value) in DARK_COLOURS {
            tokens.set(name, (*value).to_owned());
        }
        for (name, value) in &self.dark {
            if COLOUR_TOKENS.contains(&name.as_str()) && is_colour(value) {
                tokens.set(name, value.clone());
            }
        }
        tokens
    }

    /// Check the declaration alone (the files it names are checked when the theme is
    /// compiled). Errors are keyed `theme.<part>`.
    pub fn validate(&self, errors: &mut ValidationErrors) {
        if self.stylesheets.len() > MAX_STYLESHEETS {
            errors.add(
                "theme.stylesheets",
                msg!("theme-stylesheets-count", max = MAX_STYLESHEETS),
            );
        }
        let mut seen = BTreeSet::new();
        for sheet in &self.stylesheets {
            if !is_plain_path(sheet) || !sheet.to_ascii_lowercase().ends_with(".css") {
                errors.add(
                    "theme.stylesheets",
                    msg!("theme-stylesheet-path", sheet = sheet.as_str()),
                );
            }
            if !seen.insert(sheet.to_ascii_lowercase()) {
                errors.add(
                    "theme.stylesheets",
                    msg!("theme-stylesheet-twice", sheet = sheet.as_str()),
                );
            }
        }
        let mut zones = BTreeSet::new();
        for zone in &self.zones {
            if !zones.insert(*zone) {
                errors.add("theme.zones", msg!("theme-zone-twice", zone = zone.name()));
            }
        }
        for (kind, arrangement) in &self.arrangements {
            for zone in [Zone::SidebarStart, Zone::SidebarEnd] {
                if arrangement.shows(zone) && !zones.contains(&zone) {
                    errors.add(
                        "theme.arrangements",
                        msg!(
                            "theme-arrangement-zone",
                            kind = kind.name(),
                            arrangement = arrangement.name(),
                            zone = zone.name()
                        ),
                    );
                }
            }
        }
        if self.fonts.len() > MAX_FONTS {
            errors.add("theme.fonts", msg!("theme-fonts-count", max = MAX_FONTS));
        }
        let mut faces = BTreeSet::new();
        for font in &self.fonts {
            if !is_family(&font.family) {
                errors.add(
                    "theme.fonts",
                    msg!("theme-font-family", family = font.family.as_str()),
                );
            } else if is_reserved_family(&font.family) {
                errors.add(
                    "theme.fonts",
                    msg!("theme-font-reserved", family = font.family.as_str()),
                );
            }
            if FONT_STACKS
                .iter()
                .any(|(name, _)| font.family.eq_ignore_ascii_case(name))
            {
                errors.add(
                    "theme.fonts",
                    msg!("theme-font-generic", family = font.family.as_str()),
                );
            }
            if !is_plain_path(&font.file) {
                errors.add(
                    "theme.fonts",
                    msg!("theme-font-path", file = font.file.as_str()),
                );
            }
            if !(100..=900).contains(&font.weight) || font.weight % 100 != 0 {
                errors.add(
                    "theme.fonts",
                    msg!("theme-font-weight", family = font.family.as_str()),
                );
            }
            if !faces.insert((
                font.family.to_ascii_lowercase(),
                font.weight,
                font.style.name(),
            )) {
                errors.add(
                    "theme.fonts",
                    msg!(
                        "theme-font-twice",
                        family = font.family.as_str(),
                        weight = font.weight,
                        style = font.style.name()
                    ),
                );
            }
        }
        for name in COLOUR_TOKENS {
            let value = self.tokens.get(name).unwrap_or_default();
            if !is_colour(value) {
                errors.add(format!("theme.tokens.{name}"), msg!("theme-colour-form"));
            }
        }
        for name in FONT_TOKENS {
            let value = self.tokens.get(name).unwrap_or_default();
            if !self.font_choices().iter().any(|choice| choice == value) {
                errors.add(format!("theme.tokens.{name}"), msg!("theme-font-choice"));
            }
        }
        for problem in crate::settings::contrast_problems(&self.tokens) {
            errors.add("theme.tokens", problem);
        }
        for (name, value) in &self.dark {
            if !COLOUR_TOKENS.contains(&name.as_str()) {
                errors.add(format!("theme.dark.{name}"), msg!("theme-not-a-setting"));
            } else if !is_colour(value) {
                errors.add(format!("theme.dark.{name}"), msg!("theme-colour-form"));
            }
        }
        if !self.dark.is_empty() {
            for problem in crate::settings::contrast_problems(&self.dark_defaults()) {
                errors.add("theme.dark", problem);
            }
        }
        if self.options.len() > MAX_OPTIONS {
            errors.add(
                "theme.options",
                msg!("theme-options-count", max = MAX_OPTIONS),
            );
        }
        for (name, option) in &self.options {
            let field = format!("theme.options.{name}");
            text(errors, &field, &option.title, MAX_TITLE, true);
            text(errors, &field, &option.description, MAX_DESCRIPTION, false);
            match option.kind {
                OptionKind::Choice => {
                    if option.choices.is_empty() || option.choices.len() > MAX_CHOICES {
                        errors.add(&field, msg!("theme-choice-count", max = MAX_CHOICES));
                    }
                    let unique: BTreeSet<_> = option.choices.iter().collect();
                    if unique.len() != option.choices.len() {
                        errors.add(&field, msg!("theme-value-twice"));
                    }
                }
                OptionKind::Boolean => {
                    if !option.choices.is_empty() {
                        errors.add(&field, msg!("theme-boolean-choices"));
                    }
                }
            }
            if let Some(default) = &option.default
                && !option.accepts(default)
            {
                errors.add(&field, msg!("theme-default-not-a-value"));
            }
        }
    }

    /// The names a font token may take: the theme's families, then the generic stacks.
    pub fn font_choices(&self) -> Vec<String> {
        let mut families: Vec<String> = Vec::new();
        for font in &self.fonts {
            if !families.contains(&font.family) {
                families.push(font.family.clone());
            }
        }
        families.extend(FONT_STACKS.iter().map(|(name, _)| (*name).to_owned()));
        families
    }

    /// The arrangement of `kind`.
    pub fn arrangement(&self, kind: PageKind) -> Arrangement {
        self.arrangements.get(&kind).copied().unwrap_or_default()
    }

    /// What this declaration has that `old` did not: stylesheets, fonts, zones and
    /// options. A theme upgrade that adds any of them waits for review, like a plugin
    /// upgrade that declares a new hook or route (changed contents of files it already had
    /// do not: they pass the same checks at every compile).
    pub fn added_since(&self, old: Option<&ThemeSpec>) -> Vec<String> {
        let empty = ThemeSpec::default();
        let old = old.unwrap_or(&empty);
        let mut added = Vec::new();
        for sheet in &self.stylesheets {
            if !old.stylesheets.contains(sheet) {
                added.push(format!("theme stylesheet `{sheet}`"));
            }
        }
        for font in &self.fonts {
            if !old
                .fonts
                .iter()
                .any(|known| known.file == font.file && known.family == font.family)
            {
                added.push(format!("theme font `{}` ({})", font.family, font.file));
            }
        }
        for zone in &self.zones {
            if !old.zones.contains(zone) {
                added.push(format!("theme zone `{}`", zone.name()));
            }
        }
        for name in self.options.keys() {
            if !old.options.contains_key(name) {
                added.push(format!("theme option `{name}`"));
            }
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> ThemeSpec {
        toml::from_str(text).expect("parses")
    }

    fn problems(spec: &ThemeSpec) -> Vec<String> {
        let mut errors = ValidationErrors::new();
        spec.validate(&mut errors);
        errors
            .iter()
            .flat_map(|(field, messages)| messages.iter().map(move |m| format!("{field}: {m}")))
            .collect()
    }

    #[test]
    fn a_complete_declaration_is_valid() {
        let spec = parse(
            r##"
            stylesheets = ["theme.css", "css/print.css"]
            zones = ["header", "navigation", "sidebar_end", "footer"]
            arrangements = { item = "sidebar_end", home = "single" }
            [[fonts]]
            family = "Harbour Sans"
            file = "fonts/harbour-sans.woff2"
            [tokens]
            body_font = "Harbour Sans"
            heading_font = "serif"
            [options.density]
            type = "choice"
            title = "Density"
            choices = ["comfortable", "compact"]
            default = "compact"
            [options.rounded]
            type = "boolean"
            title = "Rounded corners"
            "##,
        );
        assert_eq!(problems(&spec), Vec::<String>::new());
        assert_eq!(spec.arrangement(PageKind::Item), Arrangement::SidebarEnd);
        assert_eq!(spec.arrangement(PageKind::Term), Arrangement::Single);
        assert_eq!(
            spec.options[&Identifier::new("density").expect("name")].default_value(),
            "compact"
        );
        assert_eq!(
            spec.options[&Identifier::new("rounded").expect("name")].default_value(),
            false
        );
    }

    #[test]
    fn unknown_keys_and_zones_are_refused() {
        assert!(toml::from_str::<ThemeSpec>("script = \"x.js\"").is_err());
        assert!(toml::from_str::<ThemeSpec>("zones = [\"content\"]").is_err());
        assert!(toml::from_str::<ThemeSpec>("[tokens]\nfilter = \"x\"").is_err());
    }

    #[test]
    fn bad_values_are_reported() {
        let spec = parse(
            r##"
            stylesheets = ["../x.css", "a.js", "a.css", "A.css"]
            arrangements = { item = "two_sidebars" }
            [[fonts]]
            family = "Bad\"Name"
            file = "/etc/passwd"
            weight = 450
            [tokens]
            text = "red"
            body_font = "Comic"
            [options.x]
            type = "choice"
            title = ""
            "##,
        );
        let found = problems(&spec).join("\n");
        for expected in [
            "`../x.css` must be a plain path",
            "`a.js` must be a plain path",
            "is listed twice",
            "whose zone `sidebar_start`",
            "a family is letters",
            "`/etc/passwd` must be a plain path",
            "weight is 100",
            "theme.tokens.text: must be a colour",
            "theme.tokens.body_font: must be one of",
            "theme.options.x: must not be empty",
            "a choice has 1 to",
        ] {
            assert!(
                found.contains(expected),
                "missing {expected:?} in:\n{found}"
            );
        }
    }

    #[test]
    fn low_contrast_defaults_are_refused() {
        let spec = parse("[tokens]\ntext = \"#cccccc\"\nbackground = \"#ffffff\"");
        assert!(problems(&spec).join("\n").contains("contrast"));
    }

    #[test]
    fn additions_are_named() {
        let old = parse("stylesheets = [\"a.css\"]\nzones = [\"header\"]");
        let new = parse(
            "stylesheets = [\"a.css\", \"b.css\"]\nzones = [\"header\", \"footer\"]\n[options.o]\ntype = \"boolean\"\ntitle = \"O\"",
        );
        assert_eq!(
            new.added_since(Some(&old)),
            vec![
                "theme stylesheet `b.css`".to_owned(),
                "theme zone `footer`".to_owned(),
                "theme option `o`".to_owned()
            ]
        );
        assert!(old.added_since(Some(&new)).is_empty());
        assert_eq!(old.added_since(None).len(), 2);
    }

    #[test]
    fn plain_paths() {
        assert!(is_plain_path("fonts/a-b_c.woff2"));
        for bad in [
            "", "/a", "a/", "a//b", "../a", "a/../b", ".hidden", "a b", "a%2e", "a\\b", "é.png",
        ] {
            assert!(!is_plain_path(bad), "{bad:?}");
        }
    }
}
