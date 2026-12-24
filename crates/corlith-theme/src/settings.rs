//! A site's settings of one theme: typed design tokens, the theme's options and a logo.
//!
//! Settings are configuration (`theme.settings.<id>`), checked against the theme's
//! declaration on every save and import, and again whenever they are applied: a value the
//! current version of the theme no longer knows is left out (its default stands in).
//! Colour pairs that carry text are held to WCAG 2.2 AA (4.5:1) when saved: a setting that
//! would make text hard to read is refused, not merely warned about.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use corlith_core::{Identifier, Text, ValidationErrors, msg};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spec::{
    COLOUR_TOKENS, FONT_STACKS, FONT_TOKENS, OptionKind, ThemeSpec, Tokens, is_colour,
};

/// The configuration document prefix: `theme.settings.<theme id>`.
pub const SETTINGS_PREFIX: &str = "theme.settings.";
/// WCAG 2.2 AA for normal text.
pub const MIN_TEXT_CONTRAST: f64 = 4.5;

/// The pairs of colour tokens that carry text, as (foreground, background).
pub const TEXT_PAIRS: &[(&str, &str)] = &[
    ("text", "background"),
    ("text", "surface"),
    ("muted", "background"),
    ("muted", "surface"),
    ("link", "background"),
    // Links sit on the surface too (the header band; fourteenth review E4).
    ("link", "surface"),
    ("accent_text", "accent"),
];

/// The non-text pairs that must reach WCAG's 3:1 for user interface components: the accent
/// colours the keyboard focus ring, on the background and on surfaces, the credential pages
/// included (thirteenth review D24).
pub const NON_TEXT_PAIRS: &[(&str, &str)] = &[("accent", "background"), ("accent", "surface")];

/// The contrast every [`NON_TEXT_PAIRS`] pair needs (WCAG 1.4.11).
pub const MIN_NON_TEXT_CONTRAST: f64 = 3.0;

/// What a site sets for one theme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeSettings {
    /// Token values (colours `#rrggbb`, fonts by name); a token left out keeps the theme's
    /// default.
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    /// Colours of the dark set (`#rrggbb` by colour token name), for visitors who ask for a
    /// dark colour scheme. With a theme that has no dark set of its own, any entry here makes
    /// one; a token left out keeps the dark default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: BTreeMap<String, String>,
    /// Option values by option name.
    #[serde(default)]
    pub options: BTreeMap<Identifier, Value>,
    /// A public image of the media library, shown in the header as the site's logo.
    #[serde(default)]
    pub logo: Option<String>,
}

/// The relative luminance of `#rrggbb` (WCAG 2.2).
pub fn luminance(colour: &str) -> Option<f64> {
    if !is_colour(colour) {
        return None;
    }
    let channel = |at: usize| -> Option<f64> {
        let value = f64::from(u8::from_str_radix(colour.get(at..at + 2)?, 16).ok()?) / 255.0;
        Some(if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        })
    };
    Some(0.2126 * channel(1)? + 0.7152 * channel(3)? + 0.0722 * channel(5)?)
}

/// The contrast ratio of two `#rrggbb` colours (1 to 21).
pub fn contrast(a: &str, b: &str) -> Option<f64> {
    let (a, b) = (luminance(a)?, luminance(b)?);
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    Some((light + 0.05) / (dark + 0.05))
}

/// Each text pair of `tokens` below [`MIN_TEXT_CONTRAST`], as a sentence.
pub fn contrast_problems(tokens: &Tokens) -> Vec<Text> {
    let mut problems = Vec::new();
    for (front, back) in TEXT_PAIRS {
        let (Some(fg), Some(bg)) = (tokens.get(front), tokens.get(back)) else {
            continue;
        };
        if let Some(ratio) = contrast(fg, bg)
            && ratio < MIN_TEXT_CONTRAST
        {
            problems.push(
                msg!(
                    "theme-contrast-text",
                    front = *front,
                    back = *back,
                    ratio = format!("{:.2}", (ratio * 100.0).floor() / 100.0),
                    min = MIN_TEXT_CONTRAST.to_string()
                )
                .into(),
            );
        }
    }
    for (front, back) in NON_TEXT_PAIRS {
        let (Some(fg), Some(bg)) = (tokens.get(front), tokens.get(back)) else {
            continue;
        };
        if let Some(ratio) = contrast(fg, bg)
            && ratio < MIN_NON_TEXT_CONTRAST
        {
            problems.push(
                msg!(
                    "theme-contrast-focus",
                    front = *front,
                    back = *back,
                    ratio = format!("{:.2}", (ratio * 100.0).floor() / 100.0),
                    min = MIN_NON_TEXT_CONTRAST.to_string()
                )
                .into(),
            );
        }
    }
    problems
}

impl ThemeSettings {
    /// Check these settings against `spec` (errors keyed `tokens.<name>`, `options.<name>`,
    /// `logo`). The logo's existence and visibility are the caller's to check.
    pub fn validate(&self, spec: &ThemeSpec) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        let fonts = spec.font_choices();
        for (name, value) in &self.tokens {
            if COLOUR_TOKENS.contains(&name.as_str()) {
                if !is_colour(value) {
                    errors.add(format!("tokens.{name}"), msg!("theme-colour-form"));
                }
            } else if FONT_TOKENS.contains(&name.as_str()) {
                if !fonts.iter().any(|font| font == value) {
                    errors.add(
                        format!("tokens.{name}"),
                        msg!("theme-font-one-of", fonts = fonts.join(", ")),
                    );
                }
            } else {
                errors.add(format!("tokens.{name}"), msg!("theme-not-a-setting"));
            }
        }
        for (name, value) in &self.dark {
            if !COLOUR_TOKENS.contains(&name.as_str()) {
                errors.add(format!("dark.{name}"), msg!("theme-not-a-setting"));
            } else if !is_colour(value) {
                errors.add(format!("dark.{name}"), msg!("theme-colour-form"));
            }
        }
        for (name, value) in &self.options {
            match spec.options.get(name) {
                Some(option) if option.accepts(value) => {}
                Some(_) => {
                    errors.add(format!("options.{name}"), msg!("theme-not-an-option-value"));
                }
                None => {
                    errors.add(format!("options.{name}"), msg!("theme-not-an-option"));
                }
            }
        }
        if let Some(logo) = &self.logo
            && !is_uuid(logo)
        {
            errors.add("logo", msg!("theme-logo"));
        }
        if errors.is_empty() {
            for problem in contrast_problems(&self.applied_tokens(spec)) {
                errors.add("tokens", problem);
            }
            if let Some(dark) = self.applied_dark(spec) {
                for problem in contrast_problems(&dark) {
                    errors.add("dark", problem);
                }
            }
        }
        errors
    }

    /// The theme's defaults with every valid setting applied, contrast unchecked.
    fn applied_tokens(&self, spec: &ThemeSpec) -> Tokens {
        let mut tokens = spec.tokens.clone();
        let fonts = spec.font_choices();
        for (name, value) in &self.tokens {
            let fits = if COLOUR_TOKENS.contains(&name.as_str()) {
                is_colour(value)
            } else {
                FONT_TOKENS.contains(&name.as_str()) && fonts.iter().any(|font| font == value)
            };
            if fits {
                tokens.set(name, value.clone());
            }
        }
        tokens
    }

    /// The dark set with every valid setting applied, contrast unchecked; `None` when neither
    /// the theme nor the site has one.
    fn applied_dark(&self, spec: &ThemeSpec) -> Option<Tokens> {
        if spec.dark.is_empty() && self.dark.is_empty() {
            return None;
        }
        let mut tokens = spec.dark_defaults();
        for (name, value) in &self.dark {
            if COLOUR_TOKENS.contains(&name.as_str()) && is_colour(value) {
                tokens.set(name, value.clone());
            }
        }
        Some(tokens)
    }

    /// The dark colours in force, if there is a dark set: settings that would make text hard to
    /// read are not applied (the theme's own dark set stands, and none when it has none).
    pub fn effective_dark(&self, spec: &ThemeSpec) -> Option<Tokens> {
        let tokens = self.applied_dark(spec)?;
        if contrast_problems(&tokens).is_empty() {
            return Some(tokens);
        }
        (!spec.dark.is_empty())
            .then(|| spec.dark_defaults())
            .filter(|tokens| contrast_problems(tokens).is_empty())
    }

    /// The tokens in force: the theme's defaults with every valid setting applied.
    pub fn effective_tokens(&self, spec: &ThemeSpec) -> Tokens {
        let tokens = self.applied_tokens(spec);
        // Applied settings never undo the contrast the defaults had: if the result fails,
        // the theme's own (checked) defaults are used.
        if contrast_problems(&tokens).is_empty() {
            tokens
        } else {
            spec.tokens.clone()
        }
    }

    /// The option values in force (defaults for anything unset or no longer valid).
    pub fn effective_options(&self, spec: &ThemeSpec) -> BTreeMap<Identifier, Value> {
        spec.options
            .iter()
            .map(|(name, option)| {
                let value = self
                    .options
                    .get(name)
                    .filter(|value| option.accepts(value))
                    .cloned()
                    .unwrap_or_else(|| option.default_value());
                (name.clone(), value)
            })
            .collect()
    }

    /// The classes the options put on the page root: `theme-<option>-<value>` for a choice,
    /// `theme-<option>` for a boolean that is on.
    pub fn classes(&self, spec: &ThemeSpec) -> Vec<String> {
        let mut classes = Vec::new();
        for (name, value) in self.effective_options(spec) {
            let Some(option) = spec.options.get(&name) else {
                continue;
            };
            match (option.kind, value) {
                (OptionKind::Choice, Value::String(choice)) => {
                    classes.push(format!("theme-{name}-{choice}"));
                }
                (OptionKind::Boolean, Value::Bool(true)) => classes.push(format!("theme-{name}")),
                _ => {}
            }
        }
        classes
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.chars().enumerate().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The CSS stack of font token value `name` (a generic stack, or a declared family, which is
/// written only when it is a plain family name: thirteenth review D29).
pub fn font_stack(name: &str) -> String {
    let fallback = FONT_STACKS.first().map_or("sans-serif", |(_, stack)| stack);
    match FONT_STACKS.iter().find(|(stack, _)| *stack == name) {
        Some((_, stack)) => (*stack).to_owned(),
        None if crate::spec::is_family(name) && !crate::spec::is_reserved_family(name) => {
            format!("\"{name}\",{fallback}")
        }
        None => fallback.to_owned(),
    }
}

/// The frontend's own colour variables each colour token stands for on the public pages.
const APP_COLOURS: [(&str, &str); 5] = [
    ("text", "text"),
    ("muted", "muted"),
    ("background", "bg"),
    ("surface", "surface"),
    ("link", "link"),
];

/// Corlith's own state colours (the frontend's `tokens.css`) as (variable, on a light page, on
/// a dark page): borders, buttons, and each notice's text and fill (the focus ring takes the
/// theme's checked `accent`). Each
/// scheme's pairs (`*-fg` on `*-bg`, `on-primary` on `primary`, `on-danger` on `danger`) reach
/// WCAG AA among themselves.
const STATE_COLOURS: [(&str, &str, &str); 13] = [
    ("border", "#c9ced6", "#3c434d"),
    ("primary", "#0b57d0", "#8ab4f8"),
    ("on-primary", "#ffffff", "#0b1d3a"),
    ("danger", "#b3261e", "#f2b8b5"),
    ("on-danger", "#ffffff", "#3c0d0a"),
    ("success-bg", "#e6f4ea", "#0f2e1a"),
    ("success-fg", "#13652e", "#81c995"),
    ("info-bg", "#e8f0fe", "#0f2240"),
    ("info-fg", "#0b4aa8", "#aecbfa"),
    ("warning-bg", "#fef7e0", "#3a2a05"),
    ("warning-fg", "#7a4a00", "#fdd663"),
    ("danger-bg", "#fce8e6", "#3c1412"),
    ("danger-fg", "#a1221a", "#f6aea9"),
];

/// State colours written straight on the page (field errors, the required marker, invalid
/// inputs, `.text-danger`, `.text-success`), each with the fill it also sits on in notices.
const ON_PAGE: [(&str, &str); 2] = [("danger-fg", "danger-bg"), ("success-fg", "success-bg")];

/// Corlith's state colours for a page in `tokens`' colours (fourteenth review E4): the scheme
/// that fits the background (light colours for a dark one), and each colour written on the
/// page itself held to [`MIN_TEXT_CONTRAST`] on the background and on the surface — one that
/// falls short is replaced by the theme's `text` (which the contrast checks hold on both), and
/// its notice fill by the background when they would no longer reach it together. Without
/// this the frontend's defaults, which follow the visitor's colour scheme rather than the
/// theme, could leave an error message unreadable on a theme's background.
pub fn state_colours(tokens: &Tokens) -> Vec<(&'static str, String)> {
    let (Some(background), Some(surface), Some(text)) = (
        tokens.get("background"),
        tokens.get("surface"),
        tokens.get("text"),
    ) else {
        return Vec::new();
    };
    let ratio = |a: &str, b: &str| contrast(a, b).unwrap_or(0.0);
    let dark = is_dark(background);
    let mut chosen: BTreeMap<&'static str, String> = STATE_COLOURS
        .iter()
        .map(|(variable, light, night)| (*variable, (if dark { night } else { light }).to_string()))
        .collect();
    for (fg, fill) in ON_PAGE {
        let Some(colour) = chosen.get(fg).cloned() else {
            continue;
        };
        let readable = |colour: &str| {
            ratio(colour, background) >= MIN_TEXT_CONTRAST
                && ratio(colour, surface) >= MIN_TEXT_CONTRAST
        };
        let colour = if readable(&colour) {
            colour
        } else {
            text.to_owned()
        };
        if chosen
            .get(fill)
            .is_none_or(|filled| ratio(&colour, filled) < MIN_TEXT_CONTRAST)
        {
            chosen.insert(fill, background.to_owned());
        }
        chosen.insert(fg, colour);
    }
    chosen.into_iter().collect()
}

fn is_dark(background: &str) -> bool {
    let ratio = |other: &str| contrast(background, other).unwrap_or(0.0);
    ratio("#ffffff") > ratio("#000000")
}

/// The colour declarations of `tokens` (each a checked `#rrggbb`): the `--corlith-*` custom
/// properties of [`COLOUR_TOKENS`], the frontend's own colour variables they stand for
/// ([`APP_COLOURS`]), so Corlith's own components inside the site use the theme's colours in
/// every colour scheme (the frontend's light and dark defaults would otherwise mix with the
/// theme's), and Corlith's state colours chosen for them ([`state_colours`]). Every colour
/// Corlith paints on the theme's background is either one of the theme's, held to the contrast
/// checks, or chosen and checked against them.
///
/// What the browser itself draws (radio marks, scroll bars, `Canvas`) follows the theme too, and
/// not the visitor's system.
fn colour_declarations(css: &mut String, tokens: &Tokens) {
    for name in COLOUR_TOKENS {
        if let Some(value) = tokens.get(name)
            && is_colour(value)
        {
            let _ = write!(css, "--corlith-{}:{value};", name.replace('_', "-"));
        }
    }
    for (token, variable) in APP_COLOURS {
        if let Some(value) = tokens.get(token)
            && is_colour(value)
        {
            let _ = write!(css, "--color-{variable}:{value};");
        }
    }
    for (variable, value) in state_colours(tokens) {
        if is_colour(&value) {
            let _ = write!(css, "--color-{variable}:{value};");
        }
    }
    if let Some(background) = tokens.get("background") {
        let scheme = if is_dark(background) { "dark" } else { "light" };
        let _ = write!(css, "color-scheme:{scheme};");
    }
}

/// The dark colours, for visitors whose system asks for a dark scheme.
fn dark_rule(css: &mut String, dark: Option<&Tokens>) {
    if let Some(dark) = dark {
        css.push_str("@media (prefers-color-scheme:dark){.corlith-site{");
        colour_declarations(css, dark);
        css.push_str("}}");
    }
}

/// The token stylesheet of the credential pages (`account` pages: sign-in, registration,
/// password reset, verification): the theme's colours only ([`colour_declarations`]) — no
/// font, no `@font-face`, nothing else. On those pages a theme affects exactly the colour
/// custom properties, held to the contrast checks; text is set in Corlith's own fonts, so no
/// theme font can render (or rewrite, through its glyphs) what a credential page says
/// (thirteenth review D9).
pub fn account_token_stylesheet(tokens: &Tokens, dark: Option<&Tokens>) -> String {
    let mut css = String::from(".corlith-site{");
    colour_declarations(&mut css, tokens);
    css.push('}');
    dark_rule(&mut css, dark);
    css
}

/// The token stylesheet Corlith writes for a theme and its settings: the custom properties
/// Corlith's own components (and the theme's stylesheets) read, and a `@font-face` for each
/// declared font at its fingerprinted address (`font_urls`, by file). Applies to every public
/// page, the credential pages included: everything in it is a checked value.
pub fn token_stylesheet(
    spec: &ThemeSpec,
    tokens: &Tokens,
    dark: Option<&Tokens>,
    font_urls: &BTreeMap<String, String>,
) -> String {
    let mut css = String::from(".corlith-site{");
    colour_declarations(&mut css, tokens);
    let _ = write!(
        css,
        "--corlith-font-body:{};--corlith-font-heading:{}}}",
        font_stack(&tokens.body_font),
        font_stack(&tokens.heading_font)
    );
    dark_rule(&mut css, dark);
    for font in &spec.fonts {
        let Some(url) = font_urls.get(&font.file) else {
            continue;
        };
        // Checked when the theme was compiled; checked again where it is written.
        if !crate::spec::is_family(&font.family) || crate::spec::is_reserved_family(&font.family) {
            continue;
        }
        let format = match font
            .file
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("woff2") => "woff2",
            Some("woff") => "woff",
            Some("otf") => "opentype",
            _ => "truetype",
        };
        let _ = write!(
            css,
            "@font-face{{font-family:\"{}\";src:url(\"{url}\") format(\"{format}\");font-weight:{};font-style:{};font-display:swap}}",
            font.family,
            font.weight,
            font.style.name()
        );
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ThemeSpec {
        toml::from_str(
            r##"
            [[fonts]]
            family = "Harbour Sans"
            file = "fonts/h.woff2"
            [options.density]
            type = "choice"
            title = "Density"
            choices = ["comfortable", "compact"]
            [options.rounded]
            type = "boolean"
            title = "Rounded"
            "##,
        )
        .expect("parses")
    }

    #[test]
    fn contrast_matches_known_values() {
        let ratio = contrast("#000000", "#ffffff").expect("colours");
        assert!((ratio - 21.0).abs() < 0.001);
        let ratio = contrast("#777777", "#ffffff").expect("colours");
        assert!((4.47..4.49).contains(&ratio), "{ratio}");
        assert!(contrast("red", "#ffffff").is_none());
        assert!(contrast_problems(&Tokens::default()).is_empty());
    }

    #[test]
    fn settings_are_checked_against_the_theme() {
        let spec = spec();
        let settings: ThemeSettings = serde_json::from_value(serde_json::json!({
            "tokens": { "text": "#000000", "body_font": "Harbour Sans", "heading_font": "Comic", "shadow": "#000000" },
            "options": { "density": "airy", "unknown": true, "rounded": "yes" },
            "logo": "../../etc/passwd",
        }))
        .expect("shape");
        let errors = settings.validate(&spec);
        for field in [
            "tokens.heading_font",
            "tokens.shadow",
            "options.density",
            "options.unknown",
            "options.rounded",
            "logo",
        ] {
            assert!(!errors.get(field).is_empty(), "{field}");
        }
        assert!(errors.get("tokens.text").is_empty());
        assert!(errors.get("tokens.body_font").is_empty());
    }

    #[test]
    fn low_contrast_settings_are_refused_and_never_applied() {
        let spec = spec();
        let settings = ThemeSettings {
            tokens: BTreeMap::from([("text".to_owned(), "#dddddd".to_owned())]),
            ..ThemeSettings::default()
        };
        let errors = settings.validate(&spec);
        assert!(errors.get("tokens")[0].contains("contrast"));
        // A stored document that fails (imported, or the theme's defaults changed) is not
        // applied: the theme's defaults stand.
        assert_eq!(settings.effective_tokens(&spec), spec.tokens);
    }

    #[test]
    fn classes_and_token_stylesheet() {
        let spec = spec();
        let settings = ThemeSettings {
            tokens: BTreeMap::from([("body_font".to_owned(), "Harbour Sans".to_owned())]),
            options: BTreeMap::from([
                (
                    Identifier::new("density").expect("name"),
                    Value::from("compact"),
                ),
                (Identifier::new("rounded").expect("name"), Value::from(true)),
            ]),
            logo: None,
            ..ThemeSettings::default()
        };
        assert!(settings.validate(&spec).is_empty());
        assert_eq!(
            settings.classes(&spec),
            vec![
                "theme-density-compact".to_owned(),
                "theme-rounded".to_owned()
            ]
        );
        let css = token_stylesheet(
            &spec,
            &settings.effective_tokens(&spec),
            None,
            &BTreeMap::from([(
                "fonts/h.woff2".to_owned(),
                "/theme-assets/t/0123/fonts/h.woff2".to_owned(),
            )]),
        );
        assert!(css.starts_with(".corlith-site{--corlith-text:#1d2330;"));
        // The frontend's own colours follow the theme's (both colour schemes).
        assert!(css.contains("--color-text:#1d2330;"), "{css}");
        assert!(css.contains("--color-bg:"), "{css}");
        assert!(css.contains("--color-muted:"), "{css}");
        assert!(css.contains("--corlith-font-body:\"Harbour Sans\",system-ui"));
        assert!(css.contains(
            "@font-face{font-family:\"Harbour Sans\";src:url(\"/theme-assets/t/0123/fonts/h.woff2\") format(\"woff2\");font-weight:400"
        ));
        assert!(
            ThemeSettings::default()
                .classes(&spec)
                .contains(&"theme-density-comfortable".to_owned())
        );
    }

    /// What the browser draws itself fits the theme's ground, whatever the visitor's system.
    #[test]
    fn the_browser_draws_in_the_scheme_of_the_theme() {
        for (background, text, scheme) in [
            ("#fbfbf8", "#1c2430", "light"),
            ("#101418", "#f0f0f0", "dark"),
        ] {
            let mut tokens = Tokens::default();
            tokens.set("background", background.to_owned());
            tokens.set("text", text.to_owned());
            for css in [
                account_token_stylesheet(&tokens, None),
                token_stylesheet(&spec(), &tokens, None, &BTreeMap::new()),
            ] {
                assert!(css.contains(&format!(";color-scheme:{scheme};")), "{css}");
            }
        }
    }

    #[test]
    fn credential_pages_get_the_same_colours_and_nothing_else() {
        let spec = spec();
        let tokens = ThemeSettings {
            tokens: BTreeMap::from([("body_font".to_owned(), "Harbour Sans".to_owned())]),
            ..ThemeSettings::default()
        }
        .effective_tokens(&spec);
        let account = account_token_stylesheet(&tokens, None);
        // Colours only: the theme's and the frontend's own, as on the other public pages (no
        // mix of the theme's colours with the frontend's dark-scheme defaults).
        assert!(account.contains("--corlith-text:#1d2330;"), "{account}");
        assert!(account.contains("--color-text:#1d2330;"), "{account}");
        assert!(account.contains("--color-bg:"), "{account}");
        assert!(!account.contains("font"), "{account}");
        assert!(!account.contains("--color-focus"), "{account}");
        // Exactly the colour part of the public pages' sheet.
        let public = token_stylesheet(&spec, &tokens, None, &BTreeMap::new());
        let colours = account.trim_end_matches('}');
        assert!(public.starts_with(colours), "{public}\n{account}");
        assert!(public[colours.len()..].starts_with("--corlith-font-body:"));
    }

    /// The dark set: absent unless the theme or the site gives one, held to the same contrast
    /// pairs as the light one, and written for visitors who ask for a dark scheme.
    #[test]
    fn the_dark_set_is_checked_and_written_apart() {
        let mut spec = spec();
        let none = ThemeSettings::default();
        assert!(none.effective_dark(&spec).is_none());
        let readable = ThemeSettings {
            dark: BTreeMap::from([("text".to_owned(), "#ffffff".to_owned())]),
            ..ThemeSettings::default()
        };
        assert!(readable.validate(&spec).is_empty());
        let dark = readable.effective_dark(&spec).expect("a dark set");
        assert_eq!(dark.text, "#ffffff");
        assert_eq!(dark.background, "#15181c");
        let light = readable.effective_tokens(&spec);
        let css = token_stylesheet(&spec, &light, Some(&dark), &BTreeMap::new());
        let (day, night) = css
            .split_once("@media (prefers-color-scheme:dark){")
            .expect("a dark rule");
        assert!(day.contains("color-scheme:light;"), "{day}");
        assert!(night.contains("--corlith-text:#ffffff;"), "{night}");
        assert!(night.contains("color-scheme:dark;"), "{night}");
        // Dark text on the dark ground is refused, and never applied.
        let unreadable = ThemeSettings {
            dark: BTreeMap::from([("text".to_owned(), "#222222".to_owned())]),
            ..ThemeSettings::default()
        };
        assert!(unreadable.validate(&spec).get("dark")[0].contains("contrast"));
        assert!(unreadable.effective_dark(&spec).is_none());
        spec.dark = BTreeMap::from([("background".to_owned(), "#000000".to_owned())]);
        let kept = unreadable.effective_dark(&spec).expect("the theme's");
        assert_eq!(kept, spec.dark_defaults());
        spec.dark = BTreeMap::from([("text".to_owned(), "#222222".to_owned())]);
        let mut errors = ValidationErrors::new();
        spec.validate(&mut errors);
        assert!(!errors.get("theme.dark").is_empty());
    }
}
