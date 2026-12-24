//! Exploit tests for the fourteenth security review, theme side.

use corlith_theme::Tokens;
use corlith_theme::css::{PSEUDO_ELEMENTS, filter};
use corlith_theme::settings::{account_token_stylesheet, contrast, contrast_problems};

fn local(path: &str) -> Result<String, String> {
    Ok(format!("/theme-assets/t/abc/{path}"))
}

fn refused(css: &str) -> bool {
    filter(css.as_bytes(), &local).is_err()
}

/// The frontend's own stylesheet, whose `corlith-protect` layer every theme must lose to.
fn app_css() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/src/styles/app.css"),
    )
    .expect("the frontend's stylesheet")
}

/// The rule of `css` whose selector list is exactly `selectors` (the text between them and
/// the closing brace).
fn rule<'a>(css: &'a str, selectors: &str) -> &'a str {
    let at = css
        .find(&format!("{selectors} {{"))
        .unwrap_or_else(|| panic!("no rule for {selectors}"));
    let body = &css[at..];
    &body[..body.find('}').expect("closed")]
}

// -- E2 -------------------------------------------------------------------------------------

/// E2: the focus ring was guaranteed only for the `outline` declarations; a theme could clip
/// it away (`clip-path`), hold it at width 0 with a transition delay (transitions outrank
/// every important declaration), fade or filter the focused element — and `::marker` and
/// `::first-letter` escaped the reduced-motion rule.
#[test]
fn e2_the_focus_ring_is_painted_whatever_a_theme_does() {
    let css = app_css();
    let focus = rule(&css, ".corlith-site :focus-visible");
    for declaration in [
        "clip-path: none !important",
        "transition: none !important",
        "opacity: 1 !important",
        "visibility: visible !important",
        "filter: none !important",
    ] {
        assert!(
            focus.contains(declaration),
            "E2: the focus rule does not set `{declaration}`: {focus}"
        );
    }
    let reduced = &css[css
        .find("@media (prefers-reduced-motion: reduce)")
        .expect("the reduced-motion rule")..];
    let reduced = &reduced[..reduced.find('}').expect("closed")];
    for pseudo in PSEUDO_ELEMENTS {
        assert!(
            reduced.contains(&format!(".corlith-site *::{pseudo}")),
            "E2: ::{pseudo} (a theme may style it) escapes reduced motion"
        );
    }
    for declaration in [
        "animation-delay: 0s !important",
        "transition-delay: 0s !important",
    ] {
        assert!(reduced.contains(declaration), "E2: {declaration} missing");
    }
}

/// E2, defence in depth: a theme rule about focus may not hide, clip, fade or delay anything.
#[test]
fn e2_focus_rules_may_not_hide_or_delay_the_ring() {
    for css in [
        "a:focus-visible{clip-path:inset(50%)}",
        "a:focus{transition:outline-width 0s 9s}",
        "a:focus-visible{transition-delay:9s}",
        "button:focus{opacity:0}",
        "a:focus-visible{visibility:hidden}",
        "a:focus-visible{filter:opacity(0)}",
        ".menu:focus-within{opacity:0}",
        ":is(a:focus) span{clip-path:inset(0)}",
    ] {
        assert!(refused(css), "E2: accepted {css}");
    }
    assert!(!refused("a:focus-visible{color:red}"));
    assert!(!refused("a{clip-path:inset(0)}"));
}

// -- E4 -------------------------------------------------------------------------------------

/// The value `sheet` declares for `--<variable>`.
fn declared<'a>(sheet: &'a str, variable: &str) -> Option<&'a str> {
    let at = sheet.find(&format!("--{variable}:"))? + variable.len() + 3;
    sheet[at..].split(';').next()
}

/// E4: on credential pages the theme sets the background, but Corlith's error and
/// required-field colours were the frontend's defaults (switching with the visitor's colour
/// scheme) and never checked against it: a field error could be invisible.
#[test]
fn e4_corlith_state_colours_are_readable_on_any_accepted_background() {
    for (background, text) in [
        ("#f6aea9", "#000000"),
        ("#a1221a", "#ffffff"),
        ("#15181c", "#ffffff"),
        ("#ffffff", "#000000"),
        ("#808080", "#000000"),
    ] {
        let tokens = Tokens {
            background: background.into(),
            surface: background.into(),
            text: text.into(),
            muted: text.into(),
            link: text.into(),
            accent: text.into(),
            accent_text: background.into(),
            ..Tokens::default()
        };
        assert!(
            contrast_problems(&tokens).is_empty(),
            "{background}: {:?}",
            contrast_problems(&tokens)
        );
        let sheet = account_token_stylesheet(&tokens, None);
        for variable in ["color-danger-fg", "color-success-fg"] {
            let colour = declared(&sheet, variable)
                .unwrap_or_else(|| panic!("E4: {variable} is not set on {background}: {sheet}"));
            let ratio = contrast(colour, background).expect("colours");
            assert!(
                ratio >= 4.5,
                "E4: {variable} {colour} on {background} is {ratio:.2}:1"
            );
        }
        for (fg, bg) in [
            ("color-danger-fg", "color-danger-bg"),
            ("color-success-fg", "color-success-bg"),
            ("color-info-fg", "color-info-bg"),
            ("color-warning-fg", "color-warning-bg"),
            ("color-on-primary", "color-primary"),
            ("color-on-danger", "color-danger"),
        ] {
            let (Some(fg_colour), Some(bg_colour)) = (declared(&sheet, fg), declared(&sheet, bg))
            else {
                panic!("E4: {fg} or {bg} is not set: {sheet}");
            };
            let ratio = contrast(fg_colour, bg_colour).expect("colours");
            assert!(
                ratio >= 4.5,
                "E4: {fg} on {bg} is {ratio:.2}:1 ({background})"
            );
        }
    }
}

/// E4: links sit on the surface (the header band) as well as the background.
#[test]
fn e4_links_are_checked_on_the_surface() {
    let tokens = Tokens {
        surface: "#1f4fd1".into(),
        ..Tokens::default()
    };
    assert!(
        contrast_problems(&tokens)
            .iter()
            .any(|problem| problem.contains("`link` on `surface`")),
        "E4: {:?}",
        contrast_problems(&tokens)
    );
}

/// E4, over the colour space: whatever background a theme may choose (with any text colour the
/// contrast checks accept on it), the colours Corlith writes on the page stay readable.
#[test]
fn e4_every_accepted_background_keeps_errors_readable() {
    let mut checked = 0;
    for r in (0..=255).step_by(17) {
        for g in (0..=255).step_by(17) {
            for b in (0..=255).step_by(17) {
                let background = format!("#{r:02x}{g:02x}{b:02x}");
                for text in ["#000000", "#ffffff"] {
                    let tokens = Tokens {
                        background: background.clone(),
                        surface: background.clone(),
                        text: text.into(),
                        muted: text.into(),
                        link: text.into(),
                        accent: text.into(),
                        accent_text: background.clone(),
                        ..Tokens::default()
                    };
                    if !contrast_problems(&tokens).is_empty() {
                        continue;
                    }
                    checked += 1;
                    let sheet = account_token_stylesheet(&tokens, None);
                    for variable in ["color-danger-fg", "color-success-fg"] {
                        let colour = declared(&sheet, variable).expect("declared");
                        let ratio = contrast(colour, &background).expect("colours");
                        assert!(ratio >= 4.5, "E4: {variable} {colour} on {background}");
                    }
                }
            }
        }
    }
    assert!(checked > 1000, "{checked}");
}
