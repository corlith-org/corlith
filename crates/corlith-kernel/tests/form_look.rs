//! How a plugin's form may be drawn: every colour a look can choose is one a theme is checked for,
//! and the administration offers the names the interface has.

use corlith_plugin::ui::{Colours, FormLook};
use corlith_theme::settings::{NON_TEXT_PAIRS, TEXT_PAIRS};

#[test]
fn a_look_rests_on_colours_every_theme_is_checked_for() {
    for colours in Colours::ALL {
        for (front, back, text) in colours.pairs() {
            // Contrast is the same both ways round.
            let known = |pairs: &[(&str, &str)]| {
                pairs.contains(&(*front, *back)) || pairs.contains(&(*back, *front))
            };
            assert!(
                known(TEXT_PAIRS) || (!text && known(NON_TEXT_PAIRS)),
                "{colours:?}: nobody checks {front} on {back}"
            );
        }
    }
}

#[test]
fn the_administration_offers_what_there_is() {
    let source = include_str!("../../../frontend/src/lib/formLook.ts");
    let listed = source
        .split_once("LOOK_PARTS = {")
        .and_then(|(_, rest)| rest.split_once("} as const"))
        .map(|(listed, _)| listed)
        .expect("the list");
    let written: String = FormLook::parts()
        .iter()
        .map(|(part, choices)| {
            let choices: Vec<String> = choices.iter().map(|each| format!("\"{each}\"")).collect();
            format!("\n  {part}: [{}],", choices.join(", "))
        })
        .collect();
    assert_eq!(listed.trim_end(), written);
    for (name, look) in [
        ("MODERN", FormLook::modern()),
        ("CLASSIC", FormLook::classic()),
    ] {
        let line = format!("{name} = \"{}\";", look.code());
        assert!(source.contains(&line), "{line}");
    }
}
