//! The plain form of every kind: what a designed composition is without its design, in the
//! twelve kinds of every field.
//!
//! It is what a page shows while the design is off, and what "Simplify" stores
//! ([`crate::convert::simplify`]), which says first what is lost: every change made here is
//! reported as a [`Loss`].

use std::collections::{HashMap, HashSet};

use corlith_core::{Identifier, Message, Text, msg};

use crate::check_kinds::moment;
use crate::kinds::KindOptions;
use crate::link::{LinkChoice, LinkTarget};
use crate::model::{
    Afterwards, ChartRow, Column, Compared, Mark, Part, Run, VideoSite, VideoSource,
};
use crate::settings::CompositionSettings;

/// The level of the headings that stand for titles of tabs, slides and sides.
const TITLE_LEVEL: u8 = 3;

/// One thing that is lost or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    /// The part, or the page as a whole.
    pub part: Option<String>,
    pub what: Text,
}

/// `parts` in their plain form, as deep as they are.
pub fn parts(parts: &[Part]) -> Vec<Part> {
    Plain::new(parts, None).parts(parts)
}

/// The same for the parts of a composition without a design, where the pieces of plugins stay:
/// what they show is put in beside them. (A designed one brings what its pieces show itself.)
pub(crate) fn ordinary(parts: &[Part]) -> Vec<Part> {
    let mut plain = Plain::new(parts, None);
    plain.pieces_stay = true;
    plain.parts(parts)
}

/// `parts` in a plain form that `settings` take, nested at most `depth` deep, and what is lost.
pub(crate) fn with_losses(
    parts: &[Part],
    settings: Option<&CompositionSettings>,
    depth: u8,
) -> (Vec<Part>, Vec<Loss>) {
    let mut plain = Plain::new(parts, settings);
    let out = plain.parts(parts);
    let out = plain.flatten(out, 1, depth);
    (out, plain.losses)
}

struct Plain<'a> {
    settings: Option<&'a CompositionSettings>,
    /// Every id in use.
    ids: HashSet<String>,
    /// Position (from 1) and kind of each part as it was.
    places: HashMap<String, (usize, &'static str)>,
    losses: Vec<Loss>,
    /// Whether pieces of plugins are kept as they are.
    pieces_stay: bool,
}

fn strong(text: &str) -> Run {
    Run {
        marks: vec![Mark::Strong],
        ..Run::plain(text)
    }
}

/// Thousandths as a decimal number.
fn decimal(value: i64) -> String {
    let rest = format!("{:03}", value.unsigned_abs() % 1000);
    let rest = rest.trim_end_matches('0');
    let sign = if value < 0 { "-" } else { "" };
    let whole = value.unsigned_abs() / 1000;
    if rest.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{rest}")
    }
}

fn paragraph(id: &str, text: Vec<Run>) -> Part {
    Part::Paragraph {
        id: id.to_owned(),
        text,
    }
}

fn heading(id: &str, level: u8, text: Vec<Run>) -> Part {
    Part::Heading {
        id: id.to_owned(),
        level,
        text,
        link: None,
    }
}

impl<'a> Plain<'a> {
    fn new(parts: &[Part], settings: Option<&'a CompositionSettings>) -> Self {
        fn visit(parts: &[Part], plain: &mut Plain<'_>) {
            for part in parts {
                let place = (plain.places.len() + 1, part.kind());
                plain.places.insert(part.id().to_owned(), place);
                plain.ids.insert(part.id().to_owned());
                plain
                    .ids
                    .extend(part.item_ids().into_iter().map(str::to_owned));
                for slot in part.slots() {
                    visit(slot, plain);
                }
            }
        }
        let mut plain = Self {
            settings,
            ids: HashSet::new(),
            places: HashMap::new(),
            losses: Vec::new(),
            pieces_stay: false,
        };
        visit(parts, &mut plain);
        plain
    }

    fn lose(&mut self, id: &str, what: Message) {
        let (index, kind) = self.places.get(id).copied().unwrap_or((0, ""));
        self.losses.push(Loss {
            part: Some(id.to_owned()),
            what: what.arg("index", index).arg("kind", kind).into(),
        });
    }

    /// A new id made from `id`, which is `[a-z0-9_-]` once checked.
    fn fresh(&mut self, id: &str) -> String {
        let base: String = id.chars().take(24).collect();
        let mut number = 2_usize;
        loop {
            let id = format!("{base}-{number}");
            if self.ids.insert(id.clone()) {
                return id;
            }
            number += 1;
        }
    }

    fn parts(&mut self, parts: &[Part]) -> Vec<Part> {
        parts.iter().flat_map(|part| self.part(part)).collect()
    }

    /// Runs with the marks and links every field may have, and in the colour of the text.
    fn runs(&mut self, id: &str, runs: &[Run]) -> Vec<Run> {
        let mut out = runs.to_vec();
        let (mut marks, mut links, mut colours) = (false, false, false);
        for run in &mut out {
            let before = run.marks.len();
            run.marks
                .retain(|mark| matches!(mark, Mark::Strong | Mark::Emphasis | Mark::Code));
            marks |= run.marks.len() != before;
            colours |= run.colour.take().is_some();
            if run
                .link
                .as_deref()
                .is_some_and(|link| link.starts_with('#') || link.starts_with("tel:"))
            {
                run.link = None;
                links = true;
            }
        }
        if marks {
            self.lose(id, msg!("composition-simplify-marks"));
        }
        if colours {
            self.lose(id, msg!("composition-simplify-colours"));
        }
        if links {
            self.lose(id, msg!("composition-simplify-text-links"));
        }
        out
    }

    fn may_embed(&self, entity_type: &Identifier) -> bool {
        match self.settings.map(|settings| settings.kind("embed")) {
            None => true,
            Some(Some(KindOptions::Embed(embed))) => embed.types.contains(entity_type),
            Some(_) => false,
        }
    }

    /// The link of a part that has no words to carry it, as a part of its own after it.
    fn link_part(&mut self, id: &str, link: &LinkChoice) -> Option<Part> {
        let part = match &link.target {
            LinkTarget::Path(text) | LinkTarget::Web(text) | LinkTarget::Email(text) => {
                let run = Run {
                    link: link.target.href(),
                    ..Run::plain(text)
                };
                Some(paragraph(&self.fresh(id), vec![run]))
            }
            LinkTarget::Phone(number) => Some(paragraph(&self.fresh(id), vec![Run::plain(number)])),
            LinkTarget::File(file) => Some(Part::File {
                id: self.fresh(id),
                file: *file,
                description: None,
            }),
            LinkTarget::Item(item) if self.may_embed(&item.entity_type) => Some(Part::Embed {
                id: self.fresh(id),
                entity_type: item.entity_type.clone(),
                item: item.id,
            }),
            LinkTarget::Item(_) | LinkTarget::Anchor(_) => None,
        };
        self.lose(
            id,
            if part.is_some() {
                msg!("composition-simplify-link-after")
            } else {
                msg!("composition-simplify-link-lost")
            },
        );
        part
    }

    /// `runs` carrying `link`, or the link as a part of its own.
    fn linked(
        &mut self,
        id: &str,
        mut runs: Vec<Run>,
        link: Option<&LinkChoice>,
    ) -> (Vec<Run>, Option<Part>) {
        let Some(link) = link else {
            return (runs, None);
        };
        let carried = matches!(
            link.target,
            LinkTarget::Path(_) | LinkTarget::Web(_) | LinkTarget::Email(_)
        );
        if !carried || runs.iter().all(|run| run.link.is_some()) {
            return (runs, self.link_part(id, link));
        }
        for run in runs.iter_mut().filter(|run| run.link.is_none()) {
            run.link = link.target.href();
        }
        self.lose(id, msg!("composition-simplify-link-words"));
        (runs, None)
    }

    /// Words with a link as a paragraph.
    fn words(&mut self, id: &str, text: &str, link: Option<&LinkChoice>) -> Vec<Part> {
        let (text, after) = self.linked(id, vec![Run::plain(text)], link);
        std::iter::once(paragraph(id, text)).chain(after).collect()
    }

    /// Titles as headings, each before the parts it was the title of.
    fn titled<'b>(
        &mut self,
        id: &str,
        level: u8,
        items: impl Iterator<Item = (&'b str, &'b str, &'b Vec<Part>)>,
    ) -> Vec<Part> {
        self.lose(id, msg!("composition-simplify-headings"));
        let mut out = Vec::new();
        for (item, title, parts) in items {
            out.push(heading(item, level, vec![Run::plain(title)]));
            out.extend(self.parts(parts));
        }
        out
    }

    fn picture(&mut self, id: &str, side: &Compared) -> Part {
        Part::Image {
            id: id.to_owned(),
            file: side.file,
            alt: side.alt.clone(),
            caption: vec![Run::plain(&side.label)],
            link: None,
            opens_large: None,
            small: None,
        }
    }

    fn part(&mut self, part: &Part) -> Vec<Part> {
        let id = part.id();
        match part {
            Part::Paragraph { text, .. } => vec![paragraph(id, self.runs(id, text))],
            Part::Heading {
                level, text, link, ..
            } => {
                let text = self.runs(id, text);
                let (text, after) = self.linked(id, text, link.as_ref());
                let first = if *level == 0 {
                    self.lose(id, msg!("composition-simplify-paragraph"));
                    paragraph(id, text)
                } else {
                    heading(id, *level, text)
                };
                std::iter::once(first).chain(after).collect()
            }
            Part::List {
                ordered,
                items,
                icon,
                ..
            } => {
                if icon.is_some() {
                    self.lose(id, msg!("composition-simplify-lost", at = "icon"));
                }
                vec![Part::List {
                    id: id.to_owned(),
                    ordered: *ordered,
                    items: items.iter().map(|item| self.runs(id, item)).collect(),
                    icon: None,
                }]
            }
            Part::Quote { text, citation, .. } => vec![Part::Quote {
                id: id.to_owned(),
                text: self.runs(id, text),
                citation: citation.clone(),
            }],
            Part::Image {
                file,
                alt,
                caption,
                link,
                opens_large,
                small,
                ..
            } => {
                if small.is_some() {
                    self.lose(id, msg!("composition-simplify-lost", at = "small"));
                }
                let image = Part::Image {
                    id: id.to_owned(),
                    file: *file,
                    alt: alt.clone(),
                    caption: self.runs(id, caption),
                    link: None,
                    opens_large: None,
                    small: None,
                };
                if opens_large.is_some() {
                    self.lose(id, msg!("composition-simplify-large"));
                }
                let after = link.as_ref().and_then(|link| self.link_part(id, link));
                std::iter::once(image).chain(after).collect()
            }
            Part::Table { header, rows, .. } => vec![Part::Table {
                id: id.to_owned(),
                header: *header,
                rows: rows
                    .iter()
                    .map(|row| row.iter().map(|cell| self.runs(id, cell)).collect())
                    .collect(),
            }],
            Part::Code {
                text,
                language,
                file_name,
                numbers,
                copies,
                ..
            } => {
                for (at, there) in [("numbers", numbers.is_some()), ("copies", copies.is_some())] {
                    if there {
                        self.lose(id, msg!("composition-simplify-lost", at = at));
                    }
                }
                let name = file_name.as_ref().filter(|name| !name.trim().is_empty());
                let name = name.map(|name| {
                    self.lose(id, msg!("composition-simplify-name-before"));
                    paragraph(&self.fresh(id), vec![Run::plain(name)])
                });
                let code = Part::Code {
                    id: id.to_owned(),
                    text: text.clone(),
                    language: language.clone(),
                    file_name: None,
                    numbers: None,
                    copies: None,
                };
                name.into_iter().chain(std::iter::once(code)).collect()
            }
            Part::File { .. } | Part::Embed { .. } => {
                vec![part.clone()]
            }
            Part::Separator { text, icon, .. } => {
                if icon.is_some() {
                    self.lose(id, msg!("composition-simplify-lost", at = "icon"));
                }
                let words = text.as_ref().filter(|text| !text.trim().is_empty());
                let words = words.map(|text| {
                    self.lose(id, msg!("composition-simplify-words-after"));
                    paragraph(&self.fresh(id), vec![Run::plain(text)])
                });
                let line = Part::Separator {
                    id: id.to_owned(),
                    text: None,
                    icon: None,
                };
                std::iter::once(line).chain(words).collect()
            }
            Part::Columns { columns, .. } => vec![Part::Columns {
                id: id.to_owned(),
                columns: columns
                    .iter()
                    .map(|column| Column {
                        parts: self.parts(&column.parts),
                    })
                    .collect(),
            }],
            Part::Group { label, parts, .. } => vec![Part::Group {
                id: id.to_owned(),
                label: label.clone(),
                parts: self.parts(parts),
            }],

            Part::Box { parts, link, .. } => {
                self.lose(id, msg!("composition-simplify-contents"));
                let mut out = self.parts(parts);
                out.extend(link.as_ref().and_then(|link| self.link_part(id, link)));
                out
            }
            Part::Piece { .. } if self.pieces_stay => vec![part.clone()],
            Part::Piece {
                parts: Some(parts), ..
            } => {
                self.lose(id, msg!("composition-simplify-contents"));
                self.parts(parts)
            }
            Part::Hint { text, parts, .. } => {
                self.lose(id, msg!("composition-simplify-contents"));
                let mut out = self.parts(parts);
                out.push(paragraph(id, vec![Run::plain(text)]));
                out
            }
            Part::SidePanel { label, parts, .. } => self.titled(
                id,
                TITLE_LEVEL,
                std::iter::once((id, label.as_str(), parts)),
            ),
            Part::Tabs { items, .. } | Part::Slides { items, .. } | Part::Flip { items, .. } => {
                let items = items
                    .iter()
                    .map(|item| (item.id.as_str(), item.title.as_str(), &item.parts));
                self.titled(id, TITLE_LEVEL, items)
            }
            Part::Accordion { items, level, .. } => {
                let items = items
                    .iter()
                    .map(|item| (item.id.as_str(), item.title.as_str(), &item.parts));
                self.titled(id, level.unwrap_or(TITLE_LEVEL), items)
            }

            Part::Button { text, link, .. } | Part::ShapeText { text, link, .. } => {
                self.lose(id, msg!("composition-simplify-paragraph"));
                self.words(id, text, link.as_ref())
            }
            Part::Icon { alt, link, .. } => match alt.as_ref().filter(|alt| !alt.trim().is_empty())
            {
                Some(alt) => {
                    self.lose(id, msg!("composition-simplify-paragraph"));
                    self.words(id, alt, link.as_ref())
                }
                None => {
                    self.lose(id, msg!("composition-simplify-removed"));
                    let after = link.as_ref().and_then(|link| self.link_part(id, link));
                    after.into_iter().collect()
                }
            },
            Part::Video { source, title, .. } => match source {
                VideoSource::Own { file } => {
                    self.lose(id, msg!("composition-simplify-file"));
                    vec![Part::File {
                        id: id.to_owned(),
                        file: *file,
                        description: Some(title.clone()),
                    }]
                }
                VideoSource::Outside { outside, code } => {
                    self.lose(id, msg!("composition-simplify-paragraph"));
                    let site = match outside {
                        VideoSite::Youtube => "https://www.youtube.com/watch?v=",
                        VideoSite::Vimeo => "https://vimeo.com/",
                        VideoSite::Dailymotion => "https://www.dailymotion.com/video/",
                    };
                    let run = Run {
                        link: Some(format!("{site}{code}")),
                        ..Run::plain(title)
                    };
                    vec![paragraph(id, vec![run])]
                }
            },
            Part::Audio { file, title, .. } => {
                self.lose(id, msg!("composition-simplify-file"));
                vec![Part::File {
                    id: id.to_owned(),
                    file: *file,
                    description: Some(title.clone()),
                }]
            }
            Part::Notice { title, text, .. } => {
                self.lose(id, msg!("composition-simplify-paragraph"));
                let text = paragraph(id, self.runs(id, text));
                let title = title.as_ref().filter(|title| !title.trim().is_empty());
                let title = title.map(|title| paragraph(&self.fresh(id), vec![strong(title)]));
                title.into_iter().chain([text]).collect()
            }
            Part::Counter {
                to,
                before,
                after,
                label,
                ..
            } => {
                self.lose(id, msg!("composition-simplify-paragraph"));
                let mut text = format!(
                    "{}{}{}",
                    before.as_deref().unwrap_or_default(),
                    decimal(*to),
                    after.as_deref().unwrap_or_default()
                );
                if let Some(label) = label {
                    text = format!("{text} {label}");
                }
                vec![paragraph(id, vec![Run::plain(text)])]
            }
            Part::Progress { value, label, .. } => {
                self.lose(id, msg!("composition-simplify-paragraph"));
                let text = format!("{label}: {}%", decimal(*value));
                vec![paragraph(id, vec![Run::plain(text)])]
            }
            Part::Rating {
                value, of, label, ..
            } => {
                self.lose(id, msg!("composition-simplify-paragraph"));
                let mark = format!("{} / {}", decimal(*value), decimal(*of));
                let text = match label.as_ref().filter(|label| !label.is_empty()) {
                    Some(label) => format!("{label}: {mark}"),
                    None => mark,
                };
                vec![paragraph(id, vec![Run::plain(text)])]
            }
            Part::Countdown { until, then, .. } => {
                self.lose(id, msg!("composition-simplify-date"));
                let date = moment(until).map_or_else(
                    || until.clone(),
                    |until| until.format("%Y-%m-%d %H:%M UTC").to_string(),
                );
                let mut out = vec![paragraph(id, vec![Run::plain(date)])];
                match then {
                    Afterwards::Hide(_) => {}
                    Afterwards::Text(_) => {
                        self.lose(id, msg!("composition-simplify-afterwards"));
                    }
                    Afterwards::Link(link) => out.extend(self.link_part(id, link)),
                }
                out
            }
            Part::Chart { title, rows, .. } => {
                self.lose(id, msg!("composition-simplify-table"));
                let row = |row: &ChartRow| {
                    vec![
                        vec![Run::plain(&row.label)],
                        vec![Run::plain(decimal(row.value))],
                    ]
                };
                vec![
                    paragraph(&self.fresh(id), vec![strong(title)]),
                    Part::Table {
                        id: id.to_owned(),
                        header: false,
                        rows: rows.iter().map(row).collect(),
                    },
                ]
            }
            Part::Gallery { items, .. } => {
                self.lose(id, msg!("composition-simplify-pictures"));
                items
                    .iter()
                    .map(|item| Part::Image {
                        id: item.id.clone(),
                        file: item.file,
                        alt: item.alt.clone(),
                        caption: self.runs(id, item.caption.as_deref().unwrap_or_default()),
                        link: None,
                        opens_large: None,
                        small: None,
                    })
                    .collect()
            }
            Part::Compare { before, after, .. } => {
                self.lose(id, msg!("composition-simplify-pictures"));
                let second = self.fresh(id);
                vec![self.picture(id, before), self.picture(&second, after)]
            }
            Part::IconList { items, .. } => {
                self.lose(id, msg!("composition-simplify-list"));
                vec![Part::List {
                    id: id.to_owned(),
                    ordered: false,
                    items: items.iter().map(|item| self.runs(id, &item.text)).collect(),
                    icon: None,
                }]
            }
            Part::Map { places, .. } => {
                self.lose(id, msg!("composition-simplify-list"));
                let items = places.iter().map(|place| {
                    let mut runs = vec![strong(&place.name)];
                    let text = place.text.as_ref().filter(|text| !text.is_empty());
                    runs.extend(text.map(|text| Run::plain(format!(" {text}"))));
                    runs
                });
                vec![Part::List {
                    id: id.to_owned(),
                    ordered: false,
                    items: items.collect(),
                    icon: None,
                }]
            }
            Part::ChangingText {
                before,
                words,
                after,
                level,
                ..
            } => {
                self.lose(id, msg!("composition-simplify-words"));
                let mut text: Vec<Run> = before.iter().map(Run::plain).collect();
                for (at, word) in words.iter().enumerate() {
                    let comma = if at == 0 { "" } else { ", " };
                    text.push(Run::plain(format!("{comma}{word}")));
                }
                text.extend(after.iter().map(Run::plain));
                vec![match level {
                    Some(level) => heading(id, *level, text),
                    None => paragraph(id, text),
                }]
            }
            Part::Spacer { .. }
            | Part::Listing { .. }
            | Part::Menu { .. }
            | Part::Terms { .. }
            | Part::Search { .. }
            | Part::Trail { .. }
            | Part::Site { .. }
            | Part::Item { .. }
            | Part::Piece { parts: None, .. } => {
                self.lose(id, msg!("composition-simplify-removed"));
                Vec::new()
            }
        }
    }

    /// `parts`, which are at `depth`, with the containers that would hold parts deeper than
    /// `deepest` replaced by what is in them.
    fn flatten(&mut self, parts: Vec<Part>, depth: u8, deepest: u8) -> Vec<Part> {
        let mut out = Vec::with_capacity(parts.len());
        for mut part in parts {
            if depth < deepest {
                for slot in part.slots_mut() {
                    *slot = self.flatten(std::mem::take(slot), depth + 1, deepest);
                }
                out.push(part);
                continue;
            }
            if part.children().is_empty() {
                out.push(part);
                continue;
            }
            let id = part.id().to_owned();
            self.lose(&id, msg!("composition-simplify-flat", max = deepest));
            if let Part::Group {
                label: Some(label), ..
            } = &part
                && !label.trim().is_empty()
            {
                out.push(paragraph(&id, vec![strong(label)]));
            }
            for slot in part.slots_mut() {
                out.extend(self.flatten(std::mem::take(slot), depth, deepest));
            }
        }
        out
    }
}
