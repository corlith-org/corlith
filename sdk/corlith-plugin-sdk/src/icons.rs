//! The icons of the site, which a document may show (`icon`, `links`, an option of a form): our own
//! drawings on a grid of 24, as lines in the colour of the words. No brand's mark is among them. A
//! package names one; the host sends the drawing with the document, so a page carries no more than
//! it shows. Names are only ever added.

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
    ("bookmark", "M6 3h12v18l-6-5-6 5z"),
    ("calendar", "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4"),
    (
        "camera",
        "M3 8h4l2-3h6l2 3h4v11H3zM12 10a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    ),
    ("card", "M3 5h18v14H3zM3 10h18M7 15h4"),
    ("cart", "M2 4h3l3 11h10l3-8H6M9 20h.01M17 20h.01"),
    ("chat", "M4 4h16v12h-9l-5 4v-4H4z"),
    ("check", "M4 13l5 5L20 6"),
    ("chevron_down", "M5 9l7 7 7-7"),
    ("chevron_left", "M15 5l-7 7 7 7"),
    ("chevron_right", "M9 5l7 7-7 7"),
    ("chevron_up", "M5 15l7-7 7 7"),
    ("clock", "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l4 2"),
    ("copy", "M8 8h12v12H8zM16 8V4H4v12h4"),
    ("cross", "M5 5l14 14M19 5L5 19"),
    ("download", "M12 3v12M6 10l6 6 6-6M4 21h16"),
    ("edit", "M4 20l1-5L16 4l4 4L9 19zM14 6l4 4"),
    ("external", "M13 4h7v7M20 4l-9 9M9 5H4v15h15v-5"),
    (
        "eye",
        "M2 12c5-9 15-9 20 0-5 9-15 9-20 0zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    ),
    ("file", "M6 3h8l5 5v13H6zM14 3v5h5"),
    ("flag", "M5 21V4h13l-3 4 3 4H5"),
    ("folder", "M3 6h7l2 3h9v10H3z"),
    (
        "gift",
        "M4 11h16v10H4zM3 7h18v4H3zM12 7v14M12 7C7 7 7 2 9 3s3 4 3 4 1-3 3-4 2 4-3 4",
    ),
    (
        "globe",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c-5 5-5 13 0 18M12 3c5 5 5 13 0 18",
    ),
    ("grid", "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z"),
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
    ("key", "M12 12a4.5 4.5 0 1 0 0 .01zM12 12h9v4M17 12v3"),
    (
        "leaf",
        "M5 19C2 9 10 4 20 4c0 11-5 18-15 15zM5 19c3-6 6-8 10-10",
    ),
    (
        "link",
        "M10 14l4-4M8 11l-3 3a3.5 3.5 0 0 0 5 5l3-3M16 13l3-3a3.5 3.5 0 0 0-5-5l-3 3",
    ),
    ("list", "M9 6h12M9 12h12M9 18h12M4 6h.01M4 12h.01M4 18h.01"),
    ("lock", "M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4"),
    ("mail", "M3 5h18v14H3zM3 7l9 6 9-6"),
    ("map", "M3 6l6-3 6 3 6-3v15l-6 3-6-3-6 3zM9 3v15M15 6v15"),
    ("menu", "M4 6h16M4 12h16M4 18h16"),
    (
        "microphone",
        "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3",
    ),
    ("minus", "M5 12h14"),
    (
        "music",
        "M9 18V5l11-2v13M9 18a3 2.5 0 1 1-6 0 3 2.5 0 0 1 6 0zM20 16a3 2.5 0 1 1-6 0 3 2.5 0 0 1 6 0z",
    ),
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
    ("print", "M7 9V3h10v6M7 17H3V9h18v8h-4M7 14h10v7H7z"),
    (
        "question",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM9 10c0-4 6-4 6 0 0 2-3 2-3 4M12 17h.01",
    ),
    (
        "quote",
        "M4 17c3-1 4-3 4-6H4V6h6v5c0 5-2 8-6 8zM14 17c3-1 4-3 4-6h-4V6h6v5c0 5-2 8-6 8z",
    ),
    ("search", "M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM15 15l6 6"),
    ("send", "M3 11l18-8-6 18-4-7zM11 14l10-11"),
    (
        "share",
        "M18 3a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM6 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM18 16a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM8.2 10.8l7.6-4.1M8.2 13.2l7.6 4.1",
    ),
    (
        "shield",
        "M12 3l8 3c0 7-2 12-8 15-6-3-8-8-8-15zM8 12l3 3 5-6",
    ),
    (
        "sliders",
        "M4 7h9M17 7h3M4 17h3M11 17h9M15 5a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM9 15a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
    ),
    ("star", "M12 3l3 6 6 1-5 4 2 7-6-4-6 4 2-7-5-4 6-1z"),
    (
        "sun",
        "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M19 5l-1 1M6 18l-1 1",
    ),
    ("tag", "M3 3h9l9 9-9 9-9-9zM8 8h.01"),
    ("thumb_up", "M3 11h4v10H3zM7 11l5-8c3 0 2 4 1 6h7l-2 12H7"),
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
    ("video", "M3 6h12v12H3zM15 10l6-3v10l-6-3z"),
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
