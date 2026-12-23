//! The icons of the site that an option of a form can have beside it: our own drawings on a grid of
//! 24, as lines in the colour of the words. A package names one; the host sends the drawing with the
//! document, so a page carries no more than it shows.

/// The name of each icon and its lines.
pub const ICONS: &[(&str, &str)] = &[
    ("arrow_down", "M12 4v16M5 13l7 7 7-7"),
    ("arrow_left", "M20 12H4M11 5l-7 7 7 7"),
    ("arrow_right", "M4 12h16M13 5l7 7-7 7"),
    ("arrow_up", "M12 20V4M5 11l7-7 7 7"),
    ("bell", "M6 17V11a6 6 0 0 1 12 0v6l2 1H4zM10 21h4"),
    (
        "book",
        "M12 6c-2-2-5-2-9-2v14c4 0 7 0 9 2 2-2 5-2 9-2V4c-4 0-7 0-9 2zM12 6v14",
    ),
    ("calendar", "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4"),
    (
        "camera",
        "M3 8h4l2-3h6l2 3h4v11H3zM12 10a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    ),
    ("cart", "M2 4h3l3 11h10l3-8H6M9 20h.01M17 20h.01"),
    ("chat", "M4 4h16v12h-9l-5 4v-4H4z"),
    ("check", "M4 13l5 5L20 6"),
    ("chevron_down", "M5 9l7 7 7-7"),
    ("chevron_left", "M15 5l-7 7 7 7"),
    ("chevron_right", "M9 5l7 7-7 7"),
    ("chevron_up", "M5 15l7-7 7 7"),
    ("clock", "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l4 2"),
    ("cross", "M5 5l14 14M19 5L5 19"),
    ("download", "M12 3v12M6 10l6 6 6-6M4 21h16"),
    ("external", "M13 4h7v7M20 4l-9 9M9 5H4v15h15v-5"),
    ("file", "M6 3h8l5 5v13H6zM14 3v5h5"),
    (
        "gift",
        "M4 11h16v10H4zM3 7h18v4H3zM12 7v14M12 7C7 7 7 2 9 3s3 4 3 4 1-3 3-4 2 4-3 4",
    ),
    (
        "globe",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c-5 5-5 13 0 18M12 3c5 5 5 13 0 18",
    ),
    (
        "heart",
        "M12 20C2 13 3 5 8 5c2 0 4 2 4 3 0-1 2-3 4-3 5 0 6 8-4 15z",
    ),
    ("home", "M3 12l9-8 9 8M6 10v10h12V10M10 20v-6h4v6"),
    ("image", "M3 5h18v14H3zM3 16l5-5 5 5 3-3 5 5M16 9h.01"),
    (
        "information",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v6M12 7h.01",
    ),
    (
        "leaf",
        "M5 19C2 9 10 4 20 4c0 11-5 18-15 15zM5 19c3-6 6-8 10-10",
    ),
    (
        "link",
        "M10 14l4-4M8 11l-3 3a3.5 3.5 0 0 0 5 5l3-3M16 13l3-3a3.5 3.5 0 0 0-5-5l-3 3",
    ),
    ("lock", "M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4"),
    ("mail", "M3 5h18v14H3zM3 7l9 6 9-6"),
    ("menu", "M4 6h16M4 12h16M4 18h16"),
    ("minus", "M5 12h14"),
    ("pause", "M8 5v14M16 5v14"),
    (
        "phone",
        "M5 3h4l2 5-3 2a12 12 0 0 0 6 6l2-3 5 2v4c0 2-2 2-3 2C10 20 4 14 3 6c0-1 0-3 2-3z",
    ),
    (
        "pin",
        "M12 21c-5-5-7-8-7-11a7 7 0 0 1 14 0c0 3-2 6-7 11zM12 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
    ),
    ("play", "M7 4l13 8-13 8z"),
    ("plus", "M12 5v14M5 12h14"),
    (
        "quote",
        "M4 17c3-1 4-3 4-6H4V6h6v5c0 5-2 8-6 8zM14 17c3-1 4-3 4-6h-4V6h6v5c0 5-2 8-6 8z",
    ),
    ("search", "M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM15 15l6 6"),
    (
        "shield",
        "M12 3l8 3c0 7-2 12-8 15-6-3-8-8-8-15zM8 12l3 3 5-6",
    ),
    ("star", "M12 3l3 6 6 1-5 4 2 7-6-4-6 4 2-7-5-4 6-1z"),
    (
        "sun",
        "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 5l-1 1M6 18l-1 1",
    ),
    ("tag", "M3 3h9l9 9-9 9-9-9zM8 8h.01"),
    (
        "truck",
        "M2 6h12v11H2zM14 10h4l4 4v3h-8M6 17a2 2 0 1 0 .01 0zM18 17a2 2 0 1 0 .01 0z",
    ),
    (
        "user",
        "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM4 21c0-8 16-8 16 0",
    ),
    (
        "users",
        "M9 5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7zM2 20c0-7 14-7 14 0M16 5a3.5 3.5 0 0 1 0 7M18 14c3 1 4 3 4 6",
    ),
    ("warning", "M12 3l10 18H2zM12 10v5M12 18h.01"),
];

/// The lines of the icon `name`.
pub fn icon(name: &str) -> Option<&'static str> {
    let at = ICONS.binary_search_by_key(&name, |(name, _)| name).ok()?;
    ICONS.get(at).map(|(_, lines)| *lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_lines_and_found_by_name() {
        for (name, lines) in ICONS {
            assert_eq!(icon(name), Some(*lines), "{name}: keep the list in order");
            assert!(crate::admin::is_icon(name), "{name}");
            let drawn = |c: char| c.is_ascii_digit() || "MmLlHhVvCcSsAaZz .-".contains(c);
            assert!(lines.chars().all(drawn), "{name}");
        }
        for bad in ["", "Star", "star ", "<svg>", "arrow-right"] {
            assert_eq!(icon(bad), None, "{bad:?}");
        }
    }
}
