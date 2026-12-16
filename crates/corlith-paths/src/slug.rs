//! Slugs: the cleaned text of one path segment, and alias paths made of them.
//!
//! A segment keeps only letters and digits of any script (with the combining marks that
//! belong to them), lower-cased and in Unicode normalisation form C; every run of anything
//! else becomes one `-`, and none leads or trails. With transliteration on, Latin letters
//! lose their diacritics (`é` → `e`, `ß` → `ss`, `æ` → `ae`) and Greek and Cyrillic are
//! romanised; other scripts are kept as they are. Invisible formatting characters
//! (bidirectional overrides, zero-width joiners) are never letters, so they never survive.
//!
//! Cleaning is idempotent: a cleaned segment cleans to itself (a property test checks it).

use corlith_core::{Message, Text, msg};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::canonical::{canonicalise, encode, is_forbidden};

/// Most characters of one segment.
pub const MAX_SEGMENT_CHARS: usize = 100;
/// Most characters of a whole alias path, slashes included.
pub const MAX_PATH_CHARS: usize = 255;
/// Most segments of an alias path.
pub const MAX_SEGMENTS: usize = 10;

/// Why an alias was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AliasError {
    /// Nothing is left after cleaning.
    Empty,
    TooManySegments,
    TooLong,
    /// The first segment belongs to the site's own routes.
    Reserved(String),
}

impl AliasError {
    /// What is wrong, as a message.
    pub fn message(&self) -> Message {
        match self {
            Self::Empty => msg!("paths-alias-empty"),
            Self::TooManySegments => msg!("paths-alias-too-many-segments", max = MAX_SEGMENTS),
            Self::TooLong => msg!("paths-alias-too-long", max = MAX_PATH_CHARS),
            Self::Reserved(prefix) => msg!("paths-alias-reserved", prefix = prefix.as_str()),
        }
    }
}

impl std::fmt::Display for AliasError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", Text::from(self.message()))
    }
}

impl std::error::Error for AliasError {}

/// Latin letters whose decomposition does not remove what makes them non-ASCII.
fn latin_special(c: char) -> Option<&'static str> {
    Some(match c {
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'ø' => "o",
        'đ' | 'ð' => "d",
        'þ' => "th",
        'ł' => "l",
        'ı' => "i",
        'ŋ' => "n",
        'ħ' => "h",
        'ŧ' => "t",
        'ſ' => "s",
        'ĳ' => "ij",
        _ => return None,
    })
}

fn greek(c: char) -> Option<&'static str> {
    Some(match c {
        'α' => "a",
        'β' => "v",
        'γ' => "g",
        'δ' => "d",
        'ε' => "e",
        'ζ' => "z",
        'η' => "i",
        'θ' => "th",
        'ι' => "i",
        'κ' => "k",
        'λ' => "l",
        'μ' => "m",
        'ν' => "n",
        'ξ' => "x",
        'ο' => "o",
        'π' => "p",
        'ρ' => "r",
        'σ' | 'ς' => "s",
        'τ' => "t",
        'υ' => "y",
        'φ' => "f",
        'χ' => "ch",
        'ψ' => "ps",
        'ω' => "o",
        _ => return None,
    })
}

fn cyrillic(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' | 'ґ' => "g",
        'д' => "d",
        'е' | 'э' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' | 'і' => "i",
        'й' | 'ы' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' | 'ў' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ю' => "yu",
        'я' => "ya",
        'ї' => "yi",
        'є' => "ye",
        _ => return None,
    })
}

/// Whether `c` is in the Latin blocks whose letters lose their diacritics, or is one of the
/// generic combining diacritics.
fn is_latin(c: char) -> bool {
    matches!(u32::from(c), 0x00C0..=0x024F | 0x1E00..=0x1EFF | 0x0300..=0x036F)
}

/// `text` (lower case) with Latin diacritics removed and Greek and Cyrillic romanised;
/// everything else unchanged.
pub fn transliterate(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if let Some(mapped) = latin_special(c)
            .or_else(|| greek(c))
            .or_else(|| cyrillic(c))
        {
            out.push_str(mapped);
        } else if is_latin(c) {
            out.extend(c.to_string().nfkd().filter(|d| !is_combining_mark(*d)));
        } else if matches!(u32::from(c), 0x0370..=0x03FF | 0x1F00..=0x1FFF) {
            // Accented Greek: the base letter of its decomposition.
            for d in c.to_string().nfd().filter(|d| !is_combining_mark(*d)) {
                out.push_str(greek(d).unwrap_or(""));
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn clean_once(text: &str, transliterating: bool) -> String {
    let lower: String = text.nfc().collect::<String>().to_lowercase();
    let text = if transliterating {
        transliterate(&lower)
    } else {
        lower
    };
    let mut out = String::with_capacity(text.len());
    // Whether the last character kept is a letter, digit or mark (so a mark may follow).
    let mut after_letter = false;
    for c in text.chars() {
        // Characters the resolver refuses as invisible (Hangul fillers are letters,
        // variation selectors marks) separate words like any other: an alias holding one
        // could never be reached (tenth review A15).
        if is_forbidden(c) {
            if after_letter {
                out.push('-');
            }
            after_letter = false;
        } else if c.is_alphanumeric() {
            out.push(c);
            after_letter = true;
        } else if is_combining_mark(c) && after_letter {
            out.push(c);
        } else {
            if after_letter {
                out.push('-');
            }
            after_letter = false;
        }
    }
    let trimmed: String = out
        .trim_matches('-')
        .chars()
        .take(MAX_SEGMENT_CHARS)
        .collect();
    let composed: String = trimmed.trim_end_matches('-').nfc().collect();
    // A mark the truncation separated from its letter is not kept on its own.
    composed
        .trim_start_matches(is_combining_mark)
        .trim_matches('-')
        .to_owned()
}

/// One segment cleaned (see the module documentation); empty when nothing is left.
pub fn clean_segment(text: &str, transliterating: bool) -> String {
    let mut current = clean_once(text, transliterating);
    // Lower-casing can produce characters that clean further (a letter whose lower case
    // has a combining mark): repeat to the fixed point, which a few rounds always reach.
    for _ in 0..4 {
        let next = clean_once(&current, transliterating);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// An alias path cleaned from what an author typed (or a pattern produced): split at `/`,
/// each segment cleaned, empty segments dropped, joined as `/a/b`. Refused when nothing is
/// left, when it has more than [`MAX_SEGMENTS`] segments or more than [`MAX_PATH_CHARS`]
/// characters.
pub fn clean_alias(text: &str, transliterating: bool) -> Result<String, AliasError> {
    let segments: Vec<String> = text
        .split('/')
        .map(|segment| clean_segment(segment, transliterating))
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        return Err(AliasError::Empty);
    }
    if segments.len() > MAX_SEGMENTS {
        return Err(AliasError::TooManySegments);
    }
    let path = format!("/{}", segments.join("/"));
    if path.chars().count() > MAX_PATH_CHARS {
        return Err(AliasError::TooLong);
    }
    reachable(path)
}

/// `path` if a request for it resolves to it: its encoded spelling canonicalises back to it
/// (tenth review A15). Cleaning never yields anything else; this holds the invariant should
/// cleaning and the resolver ever disagree.
fn reachable(path: String) -> Result<String, AliasError> {
    if canonicalise(&encode(&path)).as_deref() == Some(path.as_str()) {
        Ok(path)
    } else {
        Err(AliasError::Empty)
    }
}

/// [`clean_alias`] for generated text: too many segments keep the first [`MAX_SEGMENTS`],
/// and a path too long is cut at a segment or, inside the last one, at a character.
pub fn fit_alias(text: &str, transliterating: bool) -> Result<String, AliasError> {
    let mut segments: Vec<String> = text
        .split('/')
        .map(|segment| clean_segment(segment, transliterating))
        .filter(|segment| !segment.is_empty())
        .take(MAX_SEGMENTS)
        .collect();
    if segments.is_empty() {
        return Err(AliasError::Empty);
    }
    loop {
        let path = format!("/{}", segments.join("/"));
        let length = path.chars().count();
        if length <= MAX_PATH_CHARS {
            return reachable(path);
        }
        let Some(last) = segments.pop() else {
            return Err(AliasError::Empty);
        };
        let over = length - MAX_PATH_CHARS;
        let keep = last.chars().count().saturating_sub(over);
        let cut = clean_segment(&last.chars().take(keep).collect::<String>(), false);
        if !cut.is_empty() {
            segments.push(cut);
        }
        if segments.is_empty() {
            return Err(AliasError::Empty);
        }
    }
}

/// `path` with `-<n>` appended to its last segment, cut so the whole stays within
/// [`MAX_PATH_CHARS`] (and the segment within [`MAX_SEGMENT_CHARS`]).
pub fn with_suffix(path: &str, n: u32) -> String {
    let suffix = format!("-{n}");
    let (head, last) = path.rsplit_once('/').unwrap_or(("", path));
    let room_segment = MAX_SEGMENT_CHARS.saturating_sub(suffix.len());
    let room_path = MAX_PATH_CHARS
        .saturating_sub(head.chars().count() + 1)
        .saturating_sub(suffix.len());
    let keep = room_segment.min(room_path);
    let base: String = last.chars().take(keep).collect();
    let base = base.trim_end_matches('-');
    format!("{head}/{base}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_are_cleaned() {
        assert_eq!(clean_segment("Hello, World!", true), "hello-world");
        assert_eq!(clean_segment("  --Über Straße-- ", true), "uber-strasse");
        assert_eq!(clean_segment("Crème brûlée", true), "creme-brulee");
        assert_eq!(clean_segment("Crème brûlée", false), "crème-brûlée");
        assert_eq!(clean_segment("Привет мир", true), "privet-mir");
        assert_eq!(clean_segment("Καλημέρα", true), "kalimera");
        assert_eq!(clean_segment("日本語 ページ", true), "日本語-ページ");
        assert_eq!(clean_segment("नमस्ते दुनिया", true), "नमस्ते-दुनिया");
        assert_eq!(clean_segment("a\u{202e}b\u{200b}c", true), "a-b-c");
        assert_eq!(clean_segment("../../etc", true), "etc");
        assert_eq!(clean_segment("ΑΔΜΙΝ", true), "admin");
        assert_eq!(clean_segment("İstanbul", true), "istanbul");
        assert_eq!(clean_segment("!!!", true), "");
        let long = "a".repeat(500);
        assert_eq!(
            clean_segment(&long, true).chars().count(),
            MAX_SEGMENT_CHARS
        );
    }

    #[test]
    fn alias_paths() {
        assert_eq!(
            clean_alias("/About Us/Our Team/", true).as_deref(),
            Ok("/about-us/our-team")
        );
        assert_eq!(
            clean_alias("about//team", true).as_deref(),
            Ok("/about/team")
        );
        assert_eq!(clean_alias("/../%2e%2e/x", true).as_deref(), Ok("/2e-2e/x"));
        assert_eq!(clean_alias("///", true), Err(AliasError::Empty));
        assert_eq!(
            clean_alias(&"a/".repeat(11), true),
            Err(AliasError::TooManySegments)
        );
        let long = format!("/{}/{}/{}", "a".repeat(99), "b".repeat(99), "c".repeat(99));
        assert_eq!(clean_alias(&long, true), Err(AliasError::TooLong));
        let fitted = fit_alias(&long, true).expect("fits");
        assert!(fitted.chars().count() <= MAX_PATH_CHARS, "{fitted}");
        assert!(fitted.starts_with(&format!("/{}/{}/c", "a".repeat(99), "b".repeat(99))));
    }

    #[test]
    fn suffixes_fit() {
        assert_eq!(with_suffix("/about/team", 2), "/about/team-2");
        let long = format!("/{}", "a".repeat(100));
        let suffixed = with_suffix(&long, 12);
        assert!(suffixed.ends_with("-12"));
        assert!(suffixed.chars().count() <= MAX_PATH_CHARS);
        assert!(
            suffixed
                .rsplit('/')
                .next()
                .expect("segment")
                .chars()
                .count()
                <= MAX_SEGMENT_CHARS
        );
    }
}
