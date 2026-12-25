//! Exploit tests for the fifteenth security review, theme side (F3, F16): a theme could still
//! defeat the keyboard focus ring — by moving the focused element away in a focus rule, by an
//! ancestor's clipping, by a neighbour painted over it, or by painting the box under it in the
//! ring's own colour.

use corlith_theme::css::filter;

fn local(path: &str) -> Result<String, String> {
    Ok(format!("/theme-assets/t/abc/{path}"))
}

fn refused(css: &str) -> bool {
    filter(css.as_bytes(), &local).is_err()
}

fn app_css() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/src/styles/app.css"),
    )
    .expect("the frontend's stylesheet")
}

/// The body of the first rule of `css` whose selector list is exactly `selectors`.
fn rule<'a>(css: &'a str, selectors: &str) -> &'a str {
    let at = css
        .find(&format!("{selectors} {{"))
        .unwrap_or_else(|| panic!("no rule for {selectors}"));
    let body = &css[at..];
    &body[..body.find('}').expect("closed")]
}

/// F3: a rule about focus may not move, reposition, clip or hide the focused element.
#[test]
fn f3_focus_rules_may_not_move_the_focused_element_away() {
    for css in [
        "a:focus-visible{translate:-200vw 0}",
        "a:focus{transform:translateX(-200vw)}",
        "a:focus-visible{scale:0}",
        "a:focus-visible{rotate:90deg}",
        "a:focus-visible{position:absolute}",
        "a:focus-visible{left:-9999px}",
        "a:focus-visible{inset:auto}",
        "a:focus-visible{margin-left:-200vw}",
        "a:focus-visible{z-index:-1}",
        "li:focus-within{overflow:hidden}",
        "li:focus-within{contain:paint}",
        "a:focus{display:none}",
    ] {
        assert!(refused(css), "F3: accepted {css}");
    }
    // The same properties are a theme's to use elsewhere.
    for css in [
        "nav li{overflow:hidden}",
        "a{translate:2px 0}",
        "a:focus-visible{color:red}",
    ] {
        assert!(!refused(css), "refused {css}");
    }
}

/// F3, F16: the guarantee is by construction — the focused element cannot be moved by any
/// theme rule, the themed root is a stacking context below the indicator drawn beside it, and
/// the indicator is two-tone (white inside black), whatever colour is under it.
#[test]
fn f3_the_focus_indicator_is_outside_the_themes_reach() {
    let css = app_css();
    let focus = rule(&css, ".corlith-site :focus-visible");
    for declaration in [
        "transform: none !important",
        "translate: none !important",
        "scale: none !important",
        "rotate: none !important",
    ] {
        assert!(focus.contains(declaration), "F3: {declaration} missing");
    }
    let layer = &css[css.find("@layer corlith-protect {").expect("the layer")..];
    let root = rule(layer, ".corlith-site");
    assert!(root.contains("isolation: isolate !important"), "{root}");
    assert!(root.contains("z-index: 0 !important"), "{root}");
    let ring = rule(&css, ".corlith-focus-ring");
    for declaration in [
        "position: fixed",
        "z-index: 2147483647",
        "pointer-events: none",
        "0 0 0 2px #fff",
        "0 0 0 4px #000",
    ] {
        assert!(
            ring.contains(declaration),
            "F16: {declaration} missing: {ring}"
        );
    }
    // A theme cannot reach it: Corlith's classes are refused, and every selector is put
    // inside the themed root's scope (the indicator is beside the root, not in it).
    assert!(refused(".corlith-focus-ring{display:none}"));
    let scoped = filter(b"div{display:none}", &local).expect("filters");
    assert!(
        scoped.contains(&format!(".{} div", corlith_theme::css::SCOPE_CLASS)),
        "{scoped}"
    );
}
