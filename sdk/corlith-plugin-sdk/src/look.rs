//! How a form is drawn: chosen from what the site's theme has, never written by a package.
//!
//! A [`FormLook`] is a handful of names. Colours are pairs of the theme that carry text
//! ([`Colours::pairs`]), which the site holds to WCAG 2.2 AA whenever a theme or its settings are
//! saved: whatever is chosen here can be read, also after the theme changed.
//!
//! As text ([`FormLook::code`]) a look is one line that names only what differs from the theme's
//! own: `colours=accent;corners=round`. That is the value of a setting of the type `look`, so each
//! piece can have its own, a look is copied as text, and leaving it empty takes it back.

use serde::{Deserialize, Serialize};

/// A choice with names, which are what documents and [`FormLook::code`] say.
macro_rules! names {
    ($(#[$about:meta])* $name:ident { $(#[$first_about:meta])* $first:ident = $first_text:literal, $($(#[$each_about:meta])* $each:ident = $each_text:literal,)+ }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $(#[$first_about])*
            #[default]
            $first,
            $($(#[$each_about])* $each,)+
        }

        impl $name {
            /// Every choice, the one that is left out first.
            pub const ALL: &[Self] = &[Self::$first, $(Self::$each),+];

            pub fn name(self) -> &'static str {
                match self {
                    Self::$first => $first_text,
                    $(Self::$each => $each_text,)+
                }
            }

            pub fn named(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|each| each.name() == name)
            }
        }
    };
}

names! {
    /// How much of a row a field takes. On a narrow screen every field has a row of its own.
    Width {
        Whole = "whole",
        Half = "half",
        Third = "third",
        TwoThirds = "two_thirds",
    }
}

names! {
    /// How wide the box is within the field's place: a post code needs less than a street.
    Extent {
        Full = "full",
        Medium = "medium",
        Small = "small",
    }
}

names! {
    /// How the options of `radio` and `checkboxes` are laid out. On a narrow screen always as a
    /// list, except those in a line.
    Arrange {
        List = "list",
        /// Next to each other, as many as fit.
        Inline = "inline",
        Two = "two",
        Three = "three",
    }
}

names! {
    /// The colours a form stands on and is written in.
    Colours {
        /// Those of the page.
        Page = "page",
        /// The theme's second background.
        Surface = "surface",
        /// The theme's accent.
        Accent = "accent",
        /// The page's own, changed over: light on dark where the page is dark on light.
        Reversed = "reversed",
    }
}

names! {
    Boxes {
        Outlined = "outlined",
        Filled = "filled",
        Underlined = "underlined",
    }
}

names! {
    Corners {
        /// As the site has them.
        Theme = "theme",
        Square = "square",
        Rounded = "rounded",
        Round = "round",
    }
}

names! {
    Spacing {
        Normal = "normal",
        Tight = "tight",
        Loose = "loose",
    }
}

names! {
    Labels {
        Above = "above",
        /// Before the box; above it on a narrow screen.
        Beside = "beside",
    }
}

names! {
    /// The height and the letters of boxes and buttons.
    Controls {
        Medium = "medium",
        Small = "small",
        Large = "large",
    }
}

names! {
    ButtonLook {
        Filled = "filled",
        Outlined = "outlined",
    }
}

names! {
    ButtonPlace {
        Start = "start",
        Centre = "centre",
        End = "end",
        /// As wide as the form.
        Whole = "whole",
    }
}

names! {
    Frame {
        None = "none",
        Line = "line",
    }
}

impl Colours {
    /// The pairs of the theme's colours this rests on: what is written, what it stands on, and
    /// whether it is text (4.5:1) or the edge of something (3:1).
    pub fn pairs(self) -> &'static [(&'static str, &'static str, bool)] {
        const PAGE: (&str, &str, bool) = ("text", "background", true);
        const BUTTON: (&str, &str, bool) = ("accent_text", "accent", true);
        match self {
            Self::Page => &[PAGE, BUTTON, ("accent", "background", false)],
            Self::Surface => &[
                ("text", "surface", true),
                ("muted", "surface", true),
                BUTTON,
                ("accent", "surface", false),
            ],
            // The boxes have the page's colours, so that they stand out from the accent.
            Self::Accent => &[BUTTON, PAGE, ("background", "accent", false)],
            Self::Reversed => &[("background", "text", true), PAGE],
        }
    }
}

/// How a form is drawn. What is left out is as the site's theme has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormLook {
    pub colours: Colours,
    pub boxes: Boxes,
    pub corners: Corners,
    pub spacing: Spacing,
    pub labels: Labels,
    pub controls: Controls,
    pub button: ButtonLook,
    pub button_place: ButtonPlace,
    pub frame: Frame,
}

/// Longest text a look is read from.
const MAX_CODE: usize = 300;

macro_rules! parts {
    ($($field:ident: $kind:ident),+ $(,)?) => {
        impl FormLook {
            /// What can be chosen: each part with the names of its choices, the one that is left
            /// out first.
            pub fn parts() -> Vec<(&'static str, Vec<&'static str>)> {
                vec![$((stringify!($field), $kind::ALL.iter().map(|each| each.name()).collect())),+]
            }

            /// The choices made, as `(part, choice)`.
            fn chosen(&self) -> [(&'static str, &'static str, bool); 9] {
                [$((stringify!($field), self.$field.name(), self.$field != $kind::default())),+]
            }

            /// Choose `choice` for `part`; `false` when there is no such part or choice.
            pub fn choose(&mut self, part: &str, choice: &str) -> bool {
                match part {
                    $(stringify!($field) => match $kind::named(choice) {
                        Some(found) => self.$field = found,
                        None => return false,
                    },)+
                    _ => return false,
                }
                true
            }
        }
    };
}

parts! {
    colours: Colours,
    boxes: Boxes,
    corners: Corners,
    spacing: Spacing,
    labels: Labels,
    controls: Controls,
    button: ButtonLook,
    button_place: ButtonPlace,
    frame: Frame,
}

impl FormLook {
    /// Filled boxes, rounded corners and room.
    pub fn modern() -> Self {
        Self {
            boxes: Boxes::Filled,
            corners: Corners::Rounded,
            spacing: Spacing::Loose,
            controls: Controls::Large,
            ..Self::default()
        }
    }

    /// Square boxes with a line around them, close together.
    pub fn classic() -> Self {
        Self {
            corners: Corners::Square,
            spacing: Spacing::Tight,
            controls: Controls::Small,
            frame: Frame::Line,
            ..Self::default()
        }
    }

    /// The look as one line of text, empty for the theme's own.
    pub fn code(&self) -> String {
        let made: Vec<String> = self
            .chosen()
            .iter()
            .filter(|(_, _, made)| *made)
            .map(|(part, choice, _)| format!("{part}={choice}"))
            .collect();
        made.join(";")
    }

    /// The look `code` names; `None` when it names anything else. Spaces and line breaks around
    /// its parts are passed over: it is copied by hand.
    pub fn from_code(code: &str) -> Option<Self> {
        if code.len() > MAX_CODE {
            return None;
        }
        let mut look = Self::default();
        let mut seen: Vec<&str> = Vec::new();
        for pair in code
            .split(';')
            .map(str::trim)
            .filter(|pair| !pair.is_empty())
        {
            let (part, choice) = pair.split_once('=')?;
            let (part, choice) = (part.trim(), choice.trim());
            if seen.contains(&part) || !look.choose(part, choice) {
                return None;
            }
            seen.push(part);
        }
        Some(look)
    }
}

/// How one field is drawn. Never checked against what is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    #[serde(skip_serializing_if = "is_first")]
    pub width: Width,
    #[serde(skip_serializing_if = "is_first")]
    pub size: Extent,
    /// Of `radio` and `checkboxes`.
    #[serde(skip_serializing_if = "is_first")]
    pub arrange: Arrange,
    /// The label is read out and not seen. What the field asks for must then be in sight some
    /// other way: a placeholder or a description, or the options of a choice.
    #[serde(skip_serializing_if = "is_first")]
    pub label_hidden: bool,
}

fn is_first<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Layout {
    pub(super) fn is_plain(&self) -> bool {
        is_first(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_copied_as_text_and_taken_back_by_none() {
        assert_eq!(FormLook::default().code(), "");
        assert_eq!(FormLook::from_code(""), Some(FormLook::default()));
        for look in [FormLook::modern(), FormLook::classic()] {
            assert_eq!(FormLook::from_code(&look.code()), Some(look));
        }
        assert_eq!(
            FormLook::from_code(" colours = accent ;\n corners=round; "),
            Some(FormLook {
                colours: Colours::Accent,
                corners: Corners::Round,
                ..FormLook::default()
            })
        );
        // Every choice of every part, on its own.
        for (part, choices) in FormLook::parts() {
            for (at, choice) in choices.iter().enumerate() {
                let code = format!("{part}={choice}");
                let look = FormLook::from_code(&code).expect(&code);
                assert_eq!(look.code(), if at == 0 { "" } else { &code });
                let json = serde_json::to_value(look).expect("json");
                assert_eq!(json[part], *choice, "{part}");
            }
        }
    }

    #[test]
    fn a_look_is_names_and_nothing_else() {
        let long = "corners=round;".repeat(40);
        for bad in [
            "colours=#ff0000",
            "colours=accent;colours=page",
            "corners=round;}body{display:none",
            "corners=round\u{0}",
            "class=btn",
            "style=color:red",
            "corners",
            "corners=",
            "Corners=round",
            &long,
        ] {
            assert_eq!(FormLook::from_code(bad), None, "{bad:?}");
        }
        for bad in [
            r#"{"colours":"red"}"#,
            r#"{"css":"x"}"#,
            r#"{"corners":"4px"}"#,
        ] {
            assert!(serde_json::from_str::<FormLook>(bad).is_err(), "{bad}");
        }
    }
}
