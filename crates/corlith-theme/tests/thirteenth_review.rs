//! Exploit tests for the thirteenth security review, theme side.

use corlith_core::ValidationErrors;
use corlith_theme::css::filter;
use corlith_theme::settings::{account_token_stylesheet, contrast_problems};
use corlith_theme::{ThemeSpec, Tokens};

fn local(path: &str) -> Result<String, String> {
    Ok(format!("/theme-assets/t/abc/{path}"))
}

fn refused(css: &str) -> bool {
    filter(css.as_bytes(), &local).is_err()
}

/// D8: `all` with `!important` reset the focus outline and every motion longhand, beating
/// Corlith's protections (and the root element was not covered by the reduced-motion rule:
/// see the frontend's `app.css` test).
#[test]
fn d8_protections_cannot_be_reset_with_all() {
    for css in [
        ":root :focus-visible{all:unset!important}",
        "a{all:inherit!important}",
        "html *{all:inherit !important}",
        ".x{ALL:revert!important}",
    ] {
        assert!(refused(css), "D8: accepted {css}");
    }
    // Without `!important` it loses to Corlith's own important rules, so it may stay.
    assert!(!refused("a{all:unset}"));
}

/// D25: a root selector followed by `~` or `+` reached the themed root's siblings.
#[test]
fn d25_the_roots_siblings_are_out_of_reach() {
    for css in [
        "html ~ *{color:red}",
        "body + div{color:red}",
        ":root~*{color:red}",
        "html+aside{display:none}",
        // Option classes starting a selector qualify the root (`.corlith-themed.theme-x`):
        // they are the root too, so the same holds after them.
        ".theme-a ~ *{color:red}",
        ".theme-a+aside{display:none}",
        ".theme-a.theme-b-c ~ div{color:red}",
    ] {
        assert!(refused(css), "D25: accepted {css}");
    }
    assert!(!refused("html > .a{color:red}"));
    assert!(!refused("html .a ~ .b{color:red}"));
    assert!(!refused(".theme-a > .b{color:red}"));
    assert!(!refused(".theme-a .b ~ .c{color:red}"));
}

/// D24: the accent (the focus ring's colour) was never checked against the background.
#[test]
fn d24_the_focus_ring_colour_must_show_on_the_background() {
    let tokens = Tokens {
        accent: "#ffffff".into(),
        background: "#ffffff".into(),
        accent_text: "#000000".into(),
        ..Tokens::default()
    };
    let problems = contrast_problems(&tokens);
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains("`accent` on `background`")),
        "D24: {problems:?}"
    );
    assert!(contrast_problems(&Tokens::default()).is_empty());
}

/// D9: credential pages got the theme's fonts, and a theme font could take the name of a font
/// Corlith's own stacks fall back to.
#[test]
fn d9_credential_pages_get_colours_only_and_no_font_takes_a_system_name() {
    let sheet = account_token_stylesheet(
        &Tokens {
            body_font: "Harbour Sans".into(),
            ..Tokens::default()
        },
        None,
    );
    assert!(!sheet.contains("@font-face"), "{sheet}");
    assert!(!sheet.contains("font"), "D9: {sheet}");
    assert!(sheet.contains("--corlith-accent:#1f4fd1"), "{sheet}");
    for family in ["Cascadia Code", "Segoe UI", "arial", "Sans-Serif"] {
        let spec: ThemeSpec = toml::from_str(&format!(
            "[[fonts]]\nfamily = \"{family}\"\nfile = \"fonts/f.woff2\"\n"
        ))
        .expect("spec");
        let mut errors = ValidationErrors::new();
        spec.validate(&mut errors);
        assert!(
            errors.iter().any(|(_, messages)| messages
                .iter()
                .any(|message| message.contains("Corlith's own pages use"))),
            "D9: {family} accepted"
        );
    }
}
