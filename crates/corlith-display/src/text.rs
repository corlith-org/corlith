//! Plain text that configuration or a hook reply supplies (labels, notes, link text): one
//! line, no control or invisible formatting characters, bounded. Always text, never markup:
//! the frontend shows it as text whatever it contains.

use corlith_core::{Text, msg};

/// `text` cleaned for display as one line of plain text, or why it cannot be: control
/// characters, bidirectional overrides and other invisible formatting characters are
/// refused (not removed: a value that needed cleaning was not written for display), runs of
/// whitespace become one space, and the result has at most `max_chars` characters.
pub fn clean(text: &str, max_chars: usize) -> Result<String, Text> {
    refuse(text, max_chars).map_err(|refusal| {
        Text::from(match refusal {
            Refusal::Hidden(code) => msg!("display-text-hidden-character", code = code),
            Refusal::TooLong => msg!("display-text-too-long", max = max_chars),
        })
    })
}

/// Why [`clean`] refuses a text (so a caller can name the setting in its own message).
#[derive(Debug)]
pub enum Refusal {
    /// A hidden character, as its code point in hex (`202E`).
    Hidden(String),
    TooLong,
}

/// [`clean`], with the reason as data.
pub fn refuse(text: &str, max_chars: usize) -> Result<String, Refusal> {
    if let Some(bad) = text.chars().find(|c| is_hidden(*c)) {
        return Err(Refusal::Hidden(format!("{:04X}", u32::from(bad))));
    }
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() > max_chars {
        return Err(Refusal::TooLong);
    }
    Ok(cleaned)
}

/// Control characters (line breaks are whitespace and are folded instead) and the
/// invisible formatting characters text can hide behind: bidirectional controls,
/// zero-width characters, the byte order mark, interlinear annotations and tags.
fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(u32::from(c),
            0x00AD
            | 0x061C
            | 0x115F | 0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F)
}

/// `text` cut to at most `max_chars` characters at a word boundary when one is near, with
/// an ellipsis when anything was cut.
pub fn trimmed(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max_chars).collect();
    let at_word = cut
        .rfind(char::is_whitespace)
        .filter(|&at| at * 2 > cut.len())
        .map_or(cut.as_str(), |at| &cut[..at]);
    format!("{}\u{2026}", at_word.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_one_bounded_line_without_hidden_characters() {
        assert_eq!(clean("  Hello\n  world ", 20).as_deref(), Ok("Hello world"));
        assert!(clean("abc", 2).is_err());
        for hostile in [
            "a\u{202E}b",
            "a\u{200B}b",
            "a\u{0000}b",
            "a\u{FEFF}",
            "\u{E0041}",
            "x\u{2066}y",
            "\u{007F}",
        ] {
            assert!(clean(hostile, 100).is_err(), "{hostile:?}");
        }
        // Markup is text like any other: it is never interpreted, so it is kept.
        assert_eq!(clean("<b>x</b>", 20).as_deref(), Ok("<b>x</b>"));
    }

    #[test]
    fn trimming_prefers_word_boundaries() {
        assert_eq!(trimmed("short", 10), "short");
        assert_eq!(
            trimmed("hello wonderful world", 17),
            "hello wonderful\u{2026}"
        );
        // A boundary far back is not worth losing most of the text for.
        assert_eq!(trimmed("hello wonderful world", 12), "hello wonder\u{2026}");
        assert_eq!(trimmed("abcdefghij", 4), "abcd\u{2026}");
        assert_eq!(trimmed("ééééé", 2), "éé\u{2026}");
    }
}
