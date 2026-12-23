//! What a card's display name may be written with (sixty-fifth review BF7, sixty-sixth review
//! BG1, BG2).

use corlith_core::{Error, Result, msg};
use corlith_i18n::catalogue::unseen_char;
use icu_properties::props::{
    CanonicalCombiningClass as Class, Emoji, EmojiModifier, ExtendedPictographic,
    GeneralCategory as Category, IndicSyllabicCategory as Syllable, JoiningType as Joining, Script,
    UnifiedIdeograph,
};
use icu_properties::{CodePointMapData, CodePointSetData};

/// The most marks drawn over or under one character. Burmese syllables take five and pointed
/// Hebrew four (with a stop mark), Tibetan stacks of Sanskrit sounds six; more than that is
/// drawn over the lines around the name.
const MOST_MARKS: usize = 6;

/// The flags of regions that are written as a black flag and tags, as Unicode recommends them for
/// use: England, Scotland, Wales. Every other one is drawn as the black flag alone.
const REGION_FLAGS: [&str; 3] = ["gbeng", "gbsct", "gbwls"];

/// Whether `name` may be a card's display name: one line of text people can see, and can tell
/// from another by seeing it. Refused are control characters, line breaks, every unseen character
/// ([`unseen_char`]) but where the script or the emoji is written with it ([`has_place`]), more
/// than [`MOST_MARKS`] marks on one character, and a name of nothing but marks and spaces.
///
/// The marks and controls that turn the direction of text (U+200E, U+200F, U+061C among them)
/// have no place in a name: they show nothing themselves, so a name with one looks like the name
/// without, or like another one reordered. A name in Hebrew or Arabic needs none of them: its own
/// letters give its direction.
///
/// What is judged is the characters, not the fonts: a registered variant a font does not have
/// looks like the character alone, and a picture followed by the selector for its usual look like
/// the picture. Uniqueness, look-alike letters and reserved names are not checked here (an owner
/// decision, see the roadmap).
pub(super) fn check_name(name: &str) -> Result<()> {
    let refused = |text| Err(Error::invalid("title", text));
    let characters: Vec<char> = name.chars().collect();
    let (mut marks, mut seen, mut at) = (0, false, 0);
    while let Some(&c) = characters.get(at) {
        let (before, after) = (&characters[..at], &characters[at + 1..]);
        at += 1;
        if c.is_control() || (unseen_char(c) && !has_place(before, c, after)) {
            let code = format!("{:04X}", u32::from(c));
            return refused(msg!("kernel-cards-name-character", code = code));
        }
        match category(c) {
            // A selector changes the character before it and is no mark on it.
            _ if unseen_char(c) => {}
            Category::NonspacingMark | Category::EnclosingMark => {
                marks += 1;
                if marks > MOST_MARKS {
                    return refused(msg!("kernel-cards-name-marks", most = MOST_MARKS));
                }
            }
            Category::SpacingMark => {}
            _ => {
                marks = 0;
                seen |= !c.is_whitespace();
                at += region_flag(c, after);
            }
        }
    }
    // An empty name is the entity layer's to refuse.
    if !seen && !name.trim().is_empty() {
        return refused(msg!("kernel-cards-name-unseen"));
    }
    Ok(())
}

/// How many characters after `c` belong to it as the flag of a region ([`REGION_FLAGS`]): its
/// tags and the one that closes them.
fn region_flag(c: char, after: &[char]) -> usize {
    let written = |flag: &&str| {
        let tags = flag.bytes().map(|letter| 0xE0000 + u32::from(letter));
        let closed = tags.chain([0xE007F]);
        after.len() > flag.len() && closed.zip(after).all(|(tag, c)| tag == u32::from(*c))
    };
    if c != '\u{1F3F4}' {
        return 0;
    }
    REGION_FLAGS
        .iter()
        .find(|flag| written(flag))
        .map_or(0, |flag| flag.len() + 1)
}

/// Whether the unseen character `c` stands where it changes how the name is written: a variation
/// selector directly after a character of a kind that has variants, the Mongolian vowel separator
/// between two letters of that script, a joiner between what it joins or keeps apart.
fn has_place(before: &[char], c: char, after: &[char]) -> bool {
    let (last, next) = (before.last().copied(), after.first().copied());
    let last_is = |is: fn(char) -> bool| last.is_some_and(is);
    let next_is = |is: fn(char) -> bool| next.is_some_and(is);
    match c {
        // A number on a key: the digit, this selector and the key drawn around it.
        '\u{FE0F}' if next == Some('\u{20E3}') => {
            last_is(|c| c.is_ascii_digit() || matches!(c, '#' | '*'))
        }
        '\u{FE0E}' | '\u{FE0F}' => last_is(is_picture),
        '\u{FE00}' if last_is(has_dotted_variants) => true,
        '\u{FE00}'..='\u{FE02}' | '\u{E0100}'..='\u{E01EF}' => {
            last_is(|c| CodePointSetData::new::<UnifiedIdeograph>().contains(c))
        }
        '\u{180B}'..='\u{180D}' | '\u{180F}' => last_is(is_mongolian),
        '\u{180E}' => {
            let letter = before
                .iter()
                .rev()
                .find(|c| !matches!(c, '\u{180B}'..='\u{180D}' | '\u{180F}'));
            letter.copied().is_some_and(is_mongolian) && next_is(is_mongolian)
        }
        '\u{200C}' | '\u{200D}' => joins(before, c == '\u{200D}', next),
        _ => false,
    }
}

/// Whether a joiner (`tie`: U+200D, else U+200C) after `before` and before `next` is one that
/// writing needs.
fn joins(before: &[char], tie: bool, next: Option<char>) -> bool {
    let virama = |c: char| CodePointMapData::<Class>::new().get(c) == Class::Virama;
    let joining = |c: char| CodePointMapData::<Joining>::new().get(c);
    let script = |c: char| CodePointMapData::<Script>::new().get(c);
    let Some(&last) = before.last() else {
        return false;
    };
    // Pictures drawn as one: a person and a laptop, whatever the look or the skin asked for.
    let mut pictures = before.iter().rev();
    let picture = pictures
        .find(|c| **c != '\u{FE0F}' && !CodePointSetData::new::<EmojiModifier>().contains(**c));
    if picture.copied().is_some_and(is_picture) {
        return tie && next.is_some_and(is_picture);
    }
    // The Indic scripts: after a virama U+200D asks for the half form of the letter (at the end of
    // a name, too, as Malayalam names were long written) and U+200C keeps the next letter apart;
    // before one U+200D keeps the letter whole, as in Bengali names.
    if virama(last) {
        return tie || next.is_some_and(is_letter);
    }
    if tie && next.is_some_and(virama) {
        return is_letter(last);
    }
    // Khmer: U+200C keeps the sign that shifts the register above the letter.
    let shifter = |c| CodePointMapData::<Syllable>::new().get(c) == Syllable::RegisterShifter;
    if !tie && next.is_some_and(shifter) {
        return is_letter(last);
    }
    // The scripts whose letters join, as Arabic does, looked at without the marks on the letters:
    // U+200C stands between two letters (Persian writes it between the parts of a word, whether
    // or not the letters would join), U+200D gives a letter its joined form where nothing follows
    // that joins (Persian initials).
    let Some(&last) = before
        .iter()
        .rev()
        .find(|c| joining(**c) != Joining::Transparent)
    else {
        return false;
    };
    let joined = |c: char| is_letter(c) && joining(c) != Joining::NonJoining;
    if tie {
        let forward = matches!(joining(last), Joining::DualJoining | Joining::LeftJoining);
        return is_letter(last)
            && forward
            && next.is_none_or(|next| joining(next) == Joining::NonJoining);
    }
    next.is_some_and(|next| {
        is_letter(last)
            && is_letter(next)
            && script(last) == script(next)
            && (joined(last) || joined(next))
    })
}

fn category(c: char) -> Category {
    CodePointMapData::<Category>::new().get(c)
}

fn is_letter(c: char) -> bool {
    matches!(
        category(c),
        Category::UppercaseLetter
            | Category::LowercaseLetter
            | Category::TitlecaseLetter
            | Category::ModifierLetter
            | Category::OtherLetter
    )
}

fn is_mongolian(c: char) -> bool {
    is_letter(c) && CodePointMapData::<Script>::new().get(c) == Script::Mongolian
}

/// The scripts with letters that U+FE00 gives another form (the dotted ones of Khamti and its
/// neighbours, those of Phags-pa and Manichaean).
fn has_dotted_variants(c: char) -> bool {
    let script = CodePointMapData::<Script>::new().get(c);
    is_letter(c)
        && matches!(
            script,
            Script::Myanmar | Script::PhagsPa | Script::Manichaean
        )
}

fn is_picture(c: char) -> bool {
    CodePointSetData::new::<ExtendedPictographic>().contains(c)
        && CodePointSetData::new::<Emoji>().contains(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the refusal of `name` says, by its message's key.
    fn refusal(name: &str) -> Option<String> {
        match check_name(name) {
            Ok(()) => None,
            Err(Error::Validation(errors)) => Some(format!("{:?}", errors.get("title"))),
            Err(other) => panic!("{name:?}: {other:?}"),
        }
    }

    /// BG1, BF7: names as people write them.
    #[test]
    fn names_as_people_write_them_are_taken() {
        for (what, name) in [
            ("Latin", "Ada Lovelace"),
            ("decomposed Vietnamese", "Nguye\u{302}\u{303}n Thi\u{323}"),
            (
                "decomposed Latin with three marks",
                "u\u{308}\u{304}\u{301}",
            ),
            (
                "Thai with a vowel and a tone",
                "\u{e17}\u{e35}\u{e48}\u{e23}\u{e31}\u{e01}",
            ),
            (
                "pointed Hebrew with a stop mark",
                "\u{5e9}\u{5c1}\u{5bc}\u{5b8}\u{5bd}\u{5dc}\u{5d5}\u{5b9}\u{5dd}",
            ),
            ("Hebrew and Latin", "\u{5d0}\u{5d3}\u{5d4} (Ada)"),
            (
                "Arabic with vowels",
                "\u{645}\u{64f}\u{62d}\u{64e}\u{645}\u{651}\u{64e}\u{62f}\u{64c}",
            ),
            (
                "a Tibetan stack of six",
                "\u{f62}\u{f90}\u{fb5}\u{fb1}\u{f71}\u{f74}\u{f83}",
            ),
            (
                "Tibetan",
                "\u{f56}\u{f66}\u{f92}\u{fb2}\u{f74}\u{f56}\u{f66}",
            ),
            (
                "a Burmese syllable of five",
                "\u{1019}\u{103d}\u{103e}\u{102d}\u{102f}\u{1037}",
            ),
            (
                "Persian parts of a word",
                "\u{639}\u{644}\u{6cc}\u{200c}\u{631}\u{636}\u{627}",
            ),
            (
                "Persian after a letter that joins nothing after it",
                "\u{67e}\u{648}\u{631}\u{200c}\u{645}\u{62d}\u{645}\u{62f}",
            ),
            (
                "Persian after a hamza and a vowel",
                "\u{62c}\u{632}\u{621}\u{64e}\u{200c}\u{62e}\u{648}\u{627}\u{646}",
            ),
            (
                "a Persian initial",
                "\u{647}\u{200d}. \u{627}. \u{633}\u{627}\u{6cc}\u{647}",
            ),
            ("a Persian initial alone", "\u{647}\u{200d}"),
            ("Sinhala", "\u{dc1}\u{dca}\u{200d}\u{dbb}\u{dd3}"),
            (
                "a half form in Marathi",
                "\u{926}\u{930}\u{94d}\u{200d}\u{92f}\u{93e}",
            ),
            (
                "letters kept apart in Hindi",
                "\u{915}\u{94d}\u{200c}\u{937}",
            ),
            (
                "Bengali",
                "\u{9b0}\u{200d}\u{9cd}\u{9af}\u{9be}\u{99a}\u{9c7}\u{9b2}",
            ),
            (
                "Malayalam as it was written",
                "\u{d30}\u{d3e}\u{d2e}\u{d28}\u{d4d}\u{200d}",
            ),
            ("Khmer with a shifter", "\u{179f}\u{200c}\u{17ca}\u{17b8}"),
            ("Mongolian with a selector", "\u{182d}\u{180b}\u{1820}"),
            ("Mongolian with a separator", "\u{1828}\u{180e}\u{1820}"),
            (
                "Mongolian with both",
                "\u{182d}\u{180b}\u{180e}\u{1820}\u{180b}",
            ),
            ("a registered variant", "\u{8fbb}\u{e0100}\u{6751}"),
            ("a standard variant", "\u{795e}\u{fe00}"),
            ("a dotted letter of Khamti", "\u{1000}\u{fe00}"),
            ("a drawn heart", "Ada \u{2764}\u{fe0f}"),
            ("a heart as text", "Ada \u{2764}\u{fe0e}"),
            ("a number on a key", "Ada 1\u{fe0f}\u{20e3}"),
            ("a person and a laptop", "Ada \u{1f469}\u{200d}\u{1f4bb}"),
            (
                "the same with a skin",
                "Ada \u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
            ),
            (
                "a selector before the joiner",
                "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
            ),
            ("a selector after it", "\u{1f3f4}\u{200d}\u{2620}\u{fe0f}"),
            (
                "the flag of Scotland",
                "Ada \u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
            ),
            ("the flag of a country", "Ada \u{1f1eb}\u{1f1f7}"),
            // The entity layer's to refuse.
            ("nothing", ""),
        ] {
            assert_eq!(refusal(name), None, "{what}: {name:?}");
        }
    }

    /// BG2, BF7: characters that show nothing, that are drawn over other lines, or that are all
    /// there is.
    #[test]
    fn names_that_cannot_be_told_apart_or_seen_are_refused() {
        let stacked = format!("Ada{}", "\u{301}".repeat(MOST_MARKS + 1));
        let around = format!("\u{2764}\u{fe0f}{}", "\u{301}".repeat(MOST_MARKS + 1));
        let joined = format!(
            "\u{915}{}",
            "\u{951}\u{951}\u{951}\u{94d}\u{200d}".repeat(2)
        );
        let character = "kernel-cards-name-character";
        for (what, name, message) in [
            ("a line break", "Ada\nLovelace", character),
            ("a control character", "Ada\u{85}", character),
            ("a zero-width space", "Ada\u{200b}", character),
            ("a soft hyphen", "Ada\u{ad}", character),
            ("a grapheme joiner", "Ada\u{34f}", character),
            ("a blank letter", "\u{3164}", character),
            ("an override", "Ada\u{202e}ecalevoL", character),
            ("an isolate", "\u{2067}Ada\u{2069}", character),
            ("a left-to-right mark", "Ada\u{200e}", character),
            (
                "a right-to-left mark",
                "\u{5d0}\u{5d3}\u{5d4}\u{200f}",
                character,
            ),
            (
                "an Arabic letter mark",
                "\u{639}\u{644}\u{6cc}\u{61c}",
                character,
            ),
            ("a joiner at the end", "Ada\u{200d}", character),
            ("a joiner at the start", "\u{200d}Ada", character),
            ("a joiner between Latin letters", "A\u{200d}da", character),
            (
                "a non-joiner between Latin letters",
                "A\u{200c}da",
                character,
            ),
            (
                "a non-joiner before a space",
                "\u{639}\u{644}\u{6cc}\u{200c} \u{631}",
                character,
            ),
            (
                "a non-joiner at the end of Persian",
                "\u{639}\u{644}\u{6cc}\u{200c}",
                character,
            ),
            (
                "a non-joiner between two scripts",
                "a\u{200c}\u{639}",
                character,
            ),
            (
                "a joiner between letters that join",
                "\u{639}\u{200d}\u{644}",
                character,
            ),
            (
                "a joiner after a letter that joins nothing",
                "\u{631}\u{200d}",
                character,
            ),
            (
                "two non-joiners",
                "\u{6cc}\u{200c}\u{200c}\u{631}",
                character,
            ),
            ("two joiners", "\u{647}\u{200d}\u{200d}", character),
            (
                "a non-joiner after a last virama",
                "\u{915}\u{94d}\u{200c}",
                character,
            ),
            (
                "a joiner after an Indic letter",
                "\u{915}\u{200d}\u{915}",
                character,
            ),
            (
                "a joiner after a picture",
                "Ada \u{1f469}\u{200d}",
                character,
            ),
            ("a joiner before a letter", "\u{1f469}\u{200d}a", character),
            (
                "a non-joiner between pictures",
                "\u{1f469}\u{200c}\u{1f4bb}",
                character,
            ),
            ("only joiners", "\u{200d}\u{200c} ", character),
            ("a selector after a letter", "Ada\u{fe0f}", character),
            ("a text selector after a letter", "Ada\u{fe0e}", character),
            ("a selector after a digit", "Ada 1\u{fe0f}", character),
            ("a key around a letter", "A\u{fe0f}\u{20e3}", character),
            ("two selectors", "\u{2764}\u{fe0f}\u{fe0f}", character),
            ("a selector alone", "\u{fe0f}", character),
            (
                "a registered selector after a letter",
                "Ada\u{e0100}",
                character,
            ),
            (
                "two registered selectors",
                "\u{8fbb}\u{e0100}\u{e0101}",
                character,
            ),
            ("a selector of no script", "\u{8fbb}\u{fe05}", character),
            (
                "a Mongolian selector after a letter",
                "Ada\u{180b}",
                character,
            ),
            ("a separator at the end", "\u{1828}\u{180e}", character),
            (
                "a separator between other letters",
                "A\u{180e}da",
                character,
            ),
            (
                "a separator after another letter",
                "A\u{180e}\u{1820}",
                character,
            ),
            ("tags after a letter", "Ada\u{e0067}\u{e007f}", character),
            (
                "a flag not closed",
                "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}",
                character,
            ),
            (
                "a flag closed by a letter",
                "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}A",
                character,
            ),
            (
                "a non-joiner before a full stop",
                "\u{639}\u{644}\u{6cc}\u{200c}\u{6d4}",
                character,
            ),
            (
                "a flag nobody draws",
                "\u{1f3f4}\u{e0075}\u{e0073}\u{e0074}\u{e0078}\u{e007f}",
                character,
            ),
            (
                "the tags of a flag after another picture",
                "\u{1f3f3}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
                character,
            ),
            ("a stack of marks", &stacked, "kernel-cards-name-marks"),
            ("a stack on a picture", &around, "kernel-cards-name-marks"),
            (
                "a stack with joiners in it",
                &joined,
                "kernel-cards-name-marks",
            ),
            ("one mark alone", "\u{301}", "kernel-cards-name-unseen"),
            (
                "a spacing mark alone",
                " \u{93e} ",
                "kernel-cards-name-unseen",
            ),
        ] {
            let said = refusal(name).unwrap_or_else(|| panic!("{what} is taken: {name:?}"));
            assert!(said.contains(message), "{what}: {said}");
        }
    }
}
