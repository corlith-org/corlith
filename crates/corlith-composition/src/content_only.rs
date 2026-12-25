//! Whether a change touches nothing but content: what a person without `design.use` may do to a
//! designed composition (docs/design/page-designer.md, sections 9 and 10).
//!
//! The server compares what is stored with what was sent. Content is words, pictures, links,
//! the values shown (a counter's number, a chart's rows) and the settings of a piece its
//! manifest marks as content. Everything else must be equal: the design, which parts there are,
//! where they are, and how each is set. Both sides are reduced to that rest ([`Rest`]) and
//! compared, so a kind or key added later is refused until it is named here as content.

use corlith_core::{Message, Text, msg};
use uuid::Uuid;

use crate::design::Design;
use crate::link::{LinkChoice, LinkTarget};
use crate::model::{Afterwards, Compared, Composition, IconChoice, Part, VideoSource};

/// Whether a setting of a piece is content: package, piece, key.
pub type IsContent<'a> = &'a dyn Fn(&str, &str, &str) -> bool;

/// A part without its content and without the parts inside it.
#[derive(PartialEq)]
struct Rest {
    depth: u8,
    /// How many parts each of its slots holds.
    slots: Vec<usize>,
    part: Part,
}

/// Every part of `parts`, depth first, reduced to what is not content.
fn reduce(parts: Vec<Part>, depth: u8, is_content: IsContent<'_>, out: &mut Vec<Rest>) {
    for mut part in parts {
        let inside: Vec<Vec<Part>> = part.slots_mut().into_iter().map(std::mem::take).collect();
        blank(&mut part, is_content);
        out.push(Rest {
            depth,
            slots: inside.iter().map(Vec::len).collect(),
            part,
        });
        for parts in inside {
            reduce(parts, depth.saturating_add(1), is_content, out);
        }
    }
}

fn blank_icon(icon: &mut IconChoice) {
    icon.set = None;
    icon.name.clear();
}

fn blank_side(side: &mut Compared) {
    side.file = Uuid::nil();
    side.alt.clear();
    side.label.clear();
}

/// Take the content out of `part`.
fn blank(part: &mut Part, is_content: IsContent<'_>) {
    match part {
        Part::Paragraph { text, .. } => text.clear(),
        Part::Heading { text, link, .. } => {
            text.clear();
            *link = None;
        }
        Part::List { items, icon, .. } => {
            items.clear();
            icon.iter_mut().for_each(blank_icon);
        }
        Part::Quote { text, citation, .. } => {
            text.clear();
            *citation = None;
        }
        Part::Code {
            text,
            language,
            file_name,
            ..
        } => {
            text.clear();
            (*language, *file_name) = (None, None);
        }
        Part::Separator { text, icon, .. } => {
            *text = None;
            icon.iter_mut().for_each(blank_icon);
        }
        Part::Image {
            file,
            alt,
            caption,
            link,
            small,
            ..
        } => {
            // On which screens it is shown is the design's.
            small.iter_mut().for_each(|small| small.file = Uuid::nil());
            *file = Uuid::nil();
            alt.clear();
            caption.clear();
            *link = None;
        }
        Part::File {
            file, description, ..
        } => {
            *file = Uuid::nil();
            *description = None;
        }
        Part::Embed { item, .. } => *item = Uuid::nil(),
        Part::Table { rows, .. } => rows.clear(),
        Part::Group { label, .. } | Part::Search { label, .. } => *label = None,
        Part::Box { link, .. } => *link = None,
        Part::Button {
            text,
            link,
            icon,
            second_text,
            ..
        } => {
            text.clear();
            *link = None;
            icon.iter_mut().for_each(blank_icon);
            *second_text = None;
        }
        Part::Icon {
            icon, alt, link, ..
        } => {
            blank_icon(icon);
            *alt = None;
            *link = None;
        }
        Part::Video {
            source,
            title,
            picture,
            captions,
            start,
            end,
            ..
        } => {
            *source = VideoSource::Own { file: Uuid::nil() };
            title.clear();
            (*picture, *captions) = (None, None);
            (*start, *end) = (None, None);
        }
        Part::Audio { file, title, .. } => {
            *file = Uuid::nil();
            title.clear();
        }
        Part::ShapeText { text, link, .. } => {
            text.clear();
            *link = None;
        }
        Part::Notice { title, text, .. } => {
            *title = None;
            text.clear();
        }
        Part::Tabs { label, items, .. } | Part::Slides { label, items, .. } => {
            label.clear();
            for item in items {
                item.title.clear();
                item.icon.iter_mut().for_each(blank_icon);
            }
        }
        Part::Flip { items, .. } => {
            for item in items {
                item.title.clear();
                item.icon.iter_mut().for_each(blank_icon);
            }
        }
        Part::Accordion { items, .. } => {
            for item in items {
                item.picture.iter_mut().for_each(|file| *file = Uuid::nil());
                item.title.clear();
                item.icon.iter_mut().for_each(blank_icon);
            }
        }
        Part::SidePanel {
            button,
            icon,
            label,
            ..
        } => {
            button.clear();
            label.clear();
            icon.iter_mut().for_each(blank_icon);
        }
        Part::Hint { text, .. } => text.clear(),
        Part::Counter {
            from,
            to,
            before,
            after,
            label,
            ..
        } => {
            (*from, *to) = (0, 0);
            (*before, *after, *label) = (None, None, None);
        }
        Part::Progress { value, label, .. } => {
            *value = 0;
            label.clear();
        }
        Part::Rating { value, label, .. } => {
            *value = 0;
            *label = None;
        }
        Part::Countdown { until, then, .. } => {
            until.clear();
            match then {
                Afterwards::Hide(_) => {}
                Afterwards::Text(text) => text.clear(),
                Afterwards::Link(link) => {
                    *link = LinkChoice {
                        target: LinkTarget::Path(String::new()),
                        new_tab: None,
                        rel: None,
                    };
                }
            }
        }
        Part::Chart { title, rows, .. } => {
            title.clear();
            for row in rows.iter_mut() {
                row.label.clear();
                row.value = 0;
            }
            // Rows are content; the colours given to them, in their order, are not.
            while rows.last().is_some_and(|row| row.colour.is_none()) {
                rows.pop();
            }
        }
        Part::IconList { items, .. } => items.clear(),
        Part::Gallery { items, .. } => items.clear(),
        Part::Compare { before, after, .. } => {
            blank_side(before);
            blank_side(after);
        }
        Part::Map { places, .. } => places.clear(),
        Part::ChangingText {
            before,
            words,
            after,
            ..
        } => {
            (*before, *after) = (None, None);
            words.clear();
        }
        Part::Listing { empty, .. } => *empty = None,
        Part::Piece {
            plugin,
            name,
            settings,
            ..
        } => settings.retain(|key, _| !is_content(plugin.as_str(), name.as_str(), key)),
        Part::Columns { .. }
        | Part::Spacer { .. }
        | Part::Menu { .. }
        | Part::Terms { .. }
        | Part::Trail { .. }
        | Part::Site { .. }
        | Part::Item { .. } => {}
    }
}

/// Why `sent` changes more than the content of `stored`, if it does. Both are taken as they
/// parse; whether `sent` is valid is [`crate::check()`]'s to say.
pub fn content_only(
    stored: &Composition,
    sent: &Composition,
    is_content: IsContent<'_>,
) -> Result<(), Vec<Text>> {
    let walked = sent.walk();
    let located = |index: usize, what: Message| -> Text {
        let kind = walked.get(index).map_or("", |(part, _)| part.kind());
        what.arg("index", index + 1).arg("kind", kind).into()
    };
    let mut problems = Vec::new();
    if stored.design != sent.design {
        let entries = |composition: &Composition, id: &str| match &composition.design {
            Some(Design::Own(own)) => own.part(id).cloned(),
            _ => None,
        };
        for (index, (part, _)) in walked.iter().enumerate() {
            if entries(stored, part.id()) != entries(sent, part.id()) {
                problems.push(located(index, msg!("composition-content-design-part")));
            }
        }
        if problems.is_empty() {
            problems.push(msg!("composition-content-design").into());
        }
    }
    let (mut before, mut after) = (Vec::new(), Vec::new());
    reduce(stored.parts.clone(), 1, is_content, &mut before);
    reduce(sent.parts.clone(), 1, is_content, &mut after);
    let place = |rest: &Rest| (rest.depth, rest.slots.clone(), rest.part.id().to_owned());
    let moved = before
        .iter()
        .zip(&after)
        .position(|(before, after)| {
            place(before) != place(after) || before.part.kind() != after.part.kind()
        })
        .or((before.len() != after.len()).then(|| before.len().min(after.len())));
    if let Some(index) = moved {
        problems.push(located(index, msg!("composition-content-structure")));
        return Err(problems);
    }
    for (index, (before, after)) in before.iter().zip(&after).enumerate() {
        if before != after {
            problems.push(located(index, msg!("composition-content-setting")));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}
