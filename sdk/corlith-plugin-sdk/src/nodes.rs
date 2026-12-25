//! The larger nodes of a [`UiDocument`](super::UiDocument): slides, documents, sound, two
//! pictures compared, maps, a floating corner, schedules, tables to edit and pictures in other
//! layouts. All are data; the host draws them, and nothing in them is fetched by a visitor's
//! browser from another site.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{
    Checker, FormField, Input, NoticeLevel, Picture, Target, UiError, UiNode, Values,
    check_site_path, check_values, is_field_name, parse_date,
};
use crate::records::is_time;

/// Most slides, markers, chapters or pictures of one node.
pub const MAX_PARTS: usize = 200;
/// Most rows of a table to edit.
pub const MAX_GRID_ROWS: usize = 200;
/// Most places in the outline of one shape on a map.
pub const MAX_OUTLINE: usize = 500;

/// Deepest accepted nesting of answers in a [`Thread`].
pub const MAX_ANSWER_LEVELS: usize = 8;

/// What people wrote to each other: entries, each with its answers below it. A list, and lists
/// in it, for who hears the page. Answers are set in by two levels, on a narrow screen by one;
/// deeper ones stay there, so say in `detail` whom they answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Thread {
    /// What the list is, for who cannot see it.
    pub label: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Entry {
    pub name: String,
    /// Where the name leads: as a `link`'s `href`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<Moment>,
    /// One small mark beside the name, such as "Team" or "Waiting for approval".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// One line after the time, such as "Answer to Ann".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// A small round portrait, without a caption. Leave `alt` empty unless it says more than the
    /// name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
    /// What was written.
    pub children: Vec<UiNode>,
    /// Quiet buttons on one line: each a `button`, or a `form` whose fields are all hidden.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<UiNode>,
    /// What an action opened: stands under the actions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opened: Vec<UiNode>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Entry>,
    /// After the answers: what leads to those not shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Target>,
}

impl Entry {
    /// The nodes in this entry and in its answers.
    pub(super) fn nodes(&self) -> Vec<&[UiNode]> {
        let own: [&[UiNode]; 3] = [&self.children, &self.actions, &self.opened];
        own.into_iter()
            .chain(self.answers.iter().flat_map(Self::nodes))
            .collect()
    }

    /// Whether `test` holds for the nodes in this entry or in one of its answers.
    pub fn any(&self, test: &impl Fn(&[UiNode]) -> bool) -> bool {
        self.nodes().into_iter().any(test)
    }
}

/// A moment, written by the page in its language and the reader's time zone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moment {
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub at: String,
    #[serde(default)]
    pub show: MomentStyle,
    /// Where it leads: the entry's own address on this site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MomentStyle {
    #[default]
    DateTime,
    Date,
    /// "3 days ago"; without scripts the date and the time.
    Relative,
}

/// Slides to swipe through, with arrows on the picture, a dot for each and a button to pause.
/// Nothing moves by itself for whoever asked their device for less movement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Slides {
    /// What they are, for who cannot see them.
    pub label: String,
    pub slides: Vec<Slide>,
    /// Move on after 5 to 60 seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autoplay_seconds: Option<u8>,
    pub transition: Transition,
    /// A small picture of each slide to choose it by, instead of dots.
    pub thumbnails: bool,
    /// As wide as the window.
    pub full_width: bool,
    /// Slides beside one another on a wide window, 1 to 6: at most two on a tablet, one on a phone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub across: Option<u8>,
    /// Stays at the last slide; otherwise the first comes after it.
    #[serde(skip_serializing_if = "is_false")]
    pub stops: bool,
    /// On a phone the words stand below the picture, not on it.
    #[serde(skip_serializing_if = "is_false")]
    pub words_below: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls it with a reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Slide {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
    pub layers: Vec<Layer>,
    /// Where the whole slide leads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// How long this one stands, 2 to 60 seconds, where the slides move on by themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u8>,
}

/// Nodes at one place of a slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub place: Place,
    /// On a narrow screen; `place` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrow: Option<Place>,
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    TopLeft,
    Top,
    TopRight,
    Left,
    #[default]
    Centre,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    #[default]
    None,
    Fade,
    Slide,
}

/// A PDF of this site, in a viewer drawn by the site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pdf {
    pub title: String,
    pub src: String,
    /// Whether a button saves it.
    #[serde(default)]
    pub download: bool,
}

/// Sound of this site, with its speed, position and chapters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Audio {
    pub title: String,
    pub src: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artwork: Option<Picture>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
    /// What is said, for who cannot hear it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcript: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chapter {
    pub title: String,
    pub seconds: u32,
}

/// Two pictures of one thing, with a slider between them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compare {
    /// What the slider changes: "Before and after".
    pub label: String,
    pub before: Picture,
    pub after: Picture,
    /// How much of the first is shown at first, in per cent; half when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u8>,
    /// The line between them lies across and is moved up and down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub upright: bool,
}

/// Places on a map of the provider an administrator chose, whose tiles the site serves; always
/// with the places as a list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Map {
    pub title: String,
    pub markers: Vec<Marker>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub title: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// An area (`closed`) or a line, through `[latitude, longitude]` places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub title: String,
    pub outline: Vec<(f64, f64)>,
    #[serde(default)]
    pub closed: bool,
}

/// A few nodes that stay in a corner of the window, over none of the site's own controls. With a
/// `button` only that is in the corner, and the nodes are in the window it opens beside itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Floating {
    pub corner: Corner,
    #[serde(default)]
    pub children: Vec<UiNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<FloatingButton>,
    #[serde(default, skip_serializing_if = "Distance::is_usual")]
    pub distance: Distance,
    #[serde(default, skip_serializing_if = "Screens::is_all")]
    pub screens: Screens,
}

/// One filled button in a corner.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloatingButton {
    /// What it does, in words: shown beside the icon, or only read out when it is `round`.
    pub text: String,
    /// One of [`ICONS`](super::ICONS), such as `chat`, `phone` or `mail`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The icon alone, in a circle.
    #[serde(default, skip_serializing_if = "is_false")]
    pub round: bool,
    /// Where it leads; then it opens no window and there are no `children`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// How far from the edges of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Distance {
    Near,
    #[default]
    Usual,
    /// Above a bar at the edge of the window.
    Far,
}

impl Distance {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde calls it with a reference"
    )]
    const fn is_usual(&self) -> bool {
        matches!(self, Self::Usual)
    }
}

/// On which windows something is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screens {
    #[default]
    All,
    Phones,
    NotPhones,
}

impl Screens {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde calls it with a reference"
    )]
    const fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }
}

/// A calendar by day, week, month, as a list or in lanes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub view: ScheduleView,
    /// The first day shown, `YYYY-MM-DD`.
    pub from: String,
    /// Rooms or people, for the lanes of a timeline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<String>,
    pub entries: Vec<ScheduleEntry>,
    /// The route of the plugin that moves an entry, by `POST` with `id`, `starts`, `ends` and
    /// `lane`: by dragging, or with the keyboard. Without it nothing can be moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleView {
    Day,
    Week,
    Month,
    List,
    Timeline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleEntry {
    /// Unique in the node.
    pub id: String,
    pub title: String,
    pub starts: String,
    /// As `starts`: a time, or a date for a whole day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
    /// One of `lanes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<NoticeLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// A table whose cells are typed inputs, saved together. A cell is sent as `<row id>.<column>`;
/// [`read`](Self::read) checks what comes back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    /// The route of the plugin that saves it, by `POST`.
    pub action: String,
    pub submit_label: String,
    /// The columns, as fields of a form.
    pub columns: Vec<FormField>,
    pub rows: Vec<GridRow>,
    /// Shown one card per row on a narrow screen.
    #[serde(default)]
    pub cards: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridRow {
    /// A lowercase letter, then lowercase letters, digits or `_`.
    pub id: String,
    /// What the row is, for its header.
    pub label: String,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

/// Pictures in one of several layouts, a page at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pictures {
    pub layout: PictureLayout,
    pub pictures: Vec<Picture>,
    /// Whether the reader can open them large.
    #[serde(default)]
    pub viewer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_page: Option<u8>,
    /// Pictures beside one another on a wide window, 1 to 8, filling the row: at most three on a
    /// tablet and two on a phone. As many as fit when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<PictureShape>,
    #[serde(default, skip_serializing_if = "CaptionPlace::is_below")]
    pub caption_place: CaptionPlace,
    /// Where each picture leads, in their order: a link takes the place of the large view, and an
    /// empty one leaves it. Fewer than there are pictures are enough.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
}

/// The shape pictures are cut to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureShape {
    /// As they are.
    Own,
    Square,
    /// 4:3.
    Landscape,
    /// 3:2.
    Wide,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionPlace {
    #[default]
    Below,
    /// On the picture, at its lower edge.
    Over,
    /// Only in the large view.
    None,
}

impl CaptionPlace {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde calls it with a reference"
    )]
    const fn is_below(&self) -> bool {
        matches!(self, Self::Below)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureLayout {
    #[default]
    Grid,
    Justified,
    Masonry,
    Single,
}

/// Whether an input can stand in a cell.
fn fits_a_cell(input: &Input) -> bool {
    matches!(
        input,
        Input::Text { .. }
            | Input::Number { .. }
            | Input::Checkbox { .. }
            | Input::Select { .. }
            | Input::Email { .. }
            | Input::Url { .. }
            | Input::Date { .. }
            | Input::Time { .. }
            | Input::Datetime { .. }
            | Input::Colour { .. }
            | Input::Masked { .. }
    )
}

impl Grid {
    /// What a person saved, by row: only rows and columns of this grid, each cell a value its
    /// column takes. Build the grid again from the plugin's own records to check with; what a
    /// browser sends is never the grid that was shown.
    pub fn read(
        &self,
        values: &Values,
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>, Vec<UiError>> {
        let mut errors = Vec::new();
        let mut rows: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (key, value) in values {
            // The host's own fields have no dot.
            let Some((id, column)) = key.split_once('.') else {
                continue;
            };
            let known = self.rows.iter().any(|row| row.id == id)
                && self.columns.iter().any(|field| field.name == column);
            if !known {
                errors.push(UiError::new("rows", "a cell that is not in the table"));
                return Err(errors);
            }
            let row = rows.entry(id.to_owned()).or_default();
            if row.insert(column.to_owned(), value.clone()).is_some() {
                errors.push(UiError::new(key.clone(), "sent more than once"));
            }
        }
        for (id, row) in &rows {
            let cells: Vec<(String, String)> = row
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            check_values(&self.columns, &cells, &format!("{id}."), &mut errors);
        }
        if errors.is_empty() {
            Ok(rows)
        } else {
            Err(errors)
        }
    }
}

fn is_place(latitude: f64, longitude: f64) -> bool {
    (-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude)
}

impl Checker<'_> {
    fn parts(&mut self, path: &str, parts: usize, least: usize) {
        self.count(parts);
        if !(least..=MAX_PARTS).contains(&parts) {
            self.error(path, format!("{least} to {MAX_PARTS} entries"));
        }
    }

    fn own_file(&mut self, path: &str, src: &str) {
        if let Err(message) = check_site_path(src) {
            self.error(path, message);
        }
    }

    pub(super) fn thread(&mut self, path: &str, thread: &Thread, depth: usize) {
        self.text(&format!("{path}.label"), &thread.label);
        self.entries(&format!("{path}.entries"), &thread.entries, depth, 0);
    }

    fn entries(&mut self, path: &str, entries: &[Entry], depth: usize, level: usize) {
        if level > MAX_ANSWER_LEVELS && !entries.is_empty() {
            let message = format!("answers deeper than {MAX_ANSWER_LEVELS} levels");
            self.error(path, message);
            return;
        }
        self.parts(path, entries.len(), usize::from(level == 0));
        for (index, entry) in entries.iter().enumerate() {
            let at = format!("{path}[{index}]");
            self.text(&format!("{at}.name"), &entry.name);
            for (field, value) in [("mark", &entry.mark), ("detail", &entry.detail)] {
                let value = value.as_deref().unwrap_or_default();
                self.text(&format!("{at}.{field}"), value);
            }
            if let Some(href) = &entry.href {
                self.outside(&format!("{at}.href"), href);
            }
            if let Some(time) = &entry.time {
                if !is_time(&time.at) {
                    self.error(&format!("{at}.time.at"), "not a time");
                }
                if let Some(href) = &time.href {
                    self.target(&format!("{at}.time.href"), href);
                }
            }
            if let Some(picture) = &entry.picture {
                self.picture(&format!("{at}.picture"), picture);
                if picture.caption.is_some() {
                    self.error(&format!("{at}.picture"), "a portrait has no caption");
                }
            }
            self.nodes(&format!("{at}.children"), &entry.children, depth + 1);
            for (index, action) in entry.actions.iter().enumerate() {
                let quiet = match action {
                    UiNode::Button { .. } => true,
                    UiNode::Form(form) => {
                        let mut inputs = form.fields.iter().map(|field| &field.input);
                        form.steps.is_empty()
                            && form.totals.is_empty()
                            && inputs.all(|input| matches!(input, Input::Hidden { .. }))
                    }
                    _ => false,
                };
                if !quiet {
                    self.error(
                        &format!("{at}.actions[{index}]"),
                        "an action is a button, or a form whose fields are all hidden",
                    );
                }
            }
            self.nodes(&format!("{at}.actions"), &entry.actions, depth + 1);
            self.nodes(&format!("{at}.opened"), &entry.opened, depth + 1);
            self.entries(&format!("{at}.answers"), &entry.answers, depth, level + 1);
            if let Some(rest) = &entry.rest {
                self.text(&format!("{at}.rest.text"), &rest.text);
                self.target(&format!("{at}.rest.href"), &rest.href);
            }
        }
    }

    pub(super) fn slides(&mut self, path: &str, slides: &Slides, depth: usize) {
        self.text(&format!("{path}.label"), &slides.label);
        self.parts(&format!("{path}.slides"), slides.slides.len(), 1);
        if slides
            .autoplay_seconds
            .is_some_and(|seconds| !(5..=60).contains(&seconds))
        {
            self.error(&format!("{path}.autoplay_seconds"), "5 to 60 seconds");
        }
        if slides
            .across
            .is_some_and(|across| !(1..=6).contains(&across))
        {
            self.error(&format!("{path}.across"), "1 to 6 slides fit a window");
        }
        for (index, slide) in slides.slides.iter().enumerate() {
            let at = format!("{path}.slides[{index}]");
            if let Some(picture) = &slide.picture {
                self.picture(&format!("{at}.picture"), picture);
            }
            if let Some(href) = &slide.href {
                self.target(&format!("{at}.href"), href);
            }
            if slide
                .seconds
                .is_some_and(|seconds| !(2..=60).contains(&seconds))
            {
                self.error(&format!("{at}.seconds"), "2 to 60 seconds");
            }
            for (number, layer) in slide.layers.iter().enumerate() {
                self.count(1);
                self.nodes(
                    &format!("{at}.layers[{number}]"),
                    &layer.children,
                    depth + 1,
                );
            }
        }
    }

    pub(super) fn pdf(&mut self, path: &str, pdf: &Pdf) {
        self.text(&format!("{path}.title"), &pdf.title);
        self.own_file(&format!("{path}.src"), &pdf.src);
    }

    pub(super) fn audio(&mut self, path: &str, audio: &Audio) {
        self.text(&format!("{path}.title"), &audio.title);
        self.text(&format!("{path}.transcript"), &audio.transcript);
        self.own_file(&format!("{path}.src"), &audio.src);
        if let Some(artwork) = &audio.artwork {
            self.picture(&format!("{path}.artwork"), artwork);
        }
        self.parts(&format!("{path}.chapters"), audio.chapters.len(), 0);
        for chapter in &audio.chapters {
            self.text(&format!("{path}.chapters"), &chapter.title);
        }
        let ordered = audio
            .chapters
            .windows(2)
            .all(|two| two[0].seconds < two[1].seconds);
        if !ordered {
            self.error(
                &format!("{path}.chapters"),
                "chapters come one after the other",
            );
        }
    }

    pub(super) fn compare(&mut self, path: &str, compare: &Compare) {
        self.text(&format!("{path}.label"), &compare.label);
        self.picture(&format!("{path}.before"), &compare.before);
        self.picture(&format!("{path}.after"), &compare.after);
        if compare.start.is_some_and(|start| start > 100) {
            self.error(&format!("{path}.start"), "0 to 100 per cent");
        }
    }

    pub(super) fn map(&mut self, path: &str, map: &Map) {
        self.text(&format!("{path}.title"), &map.title);
        self.parts(&format!("{path}.markers"), map.markers.len(), 0);
        self.parts(&format!("{path}.shapes"), map.shapes.len(), 0);
        for (index, marker) in map.markers.iter().enumerate() {
            let at = format!("{path}.markers[{index}]");
            self.text(&format!("{at}.title"), &marker.title);
            self.text(&format!("{at}.text"), &marker.text);
            if !is_place(marker.latitude, marker.longitude) {
                self.error(&at, "not a place on earth");
            }
            if let Some(href) = &marker.href {
                self.target(&format!("{at}.href"), href);
            }
        }
        for (index, shape) in map.shapes.iter().enumerate() {
            let at = format!("{path}.shapes[{index}]");
            self.text(&format!("{at}.title"), &shape.title);
            self.count(shape.outline.len() / 10);
            let least = if shape.closed { 3 } else { 2 };
            if !(least..=MAX_OUTLINE).contains(&shape.outline.len())
                || !shape.outline.iter().all(|(lat, lon)| is_place(*lat, *lon))
            {
                self.error(&at, format!("{least} to {MAX_OUTLINE} places on earth"));
            }
        }
    }

    pub(super) fn floating(&mut self, path: &str, floating: &Floating, depth: usize) {
        let leads = floating
            .button
            .as_ref()
            .is_some_and(|button| button.href.is_some());
        if leads && !floating.children.is_empty() {
            self.error(path, "a button that leads somewhere opens no window");
        } else if !leads && !(1..=4).contains(&floating.children.len()) {
            self.error(path, "1 to 4 nodes fit a corner");
        }
        if let Some(button) = &floating.button {
            let at = format!("{path}.button");
            self.text(&format!("{at}.text"), &button.text);
            if button.text.trim().is_empty() {
                self.error(&format!("{at}.text"), "a button says what it does");
            }
            if let Some(href) = &button.href {
                self.target(&format!("{at}.href"), href);
            }
            match &button.icon {
                Some(name) if super::icon(name).is_none() => {
                    self.error(&format!("{at}.icon"), "not an icon of the site");
                }
                None if button.round => {
                    self.error(&format!("{at}.icon"), "a round button shows an icon");
                }
                _ => {}
            }
        }
        self.nodes(&format!("{path}.children"), &floating.children, depth + 1);
    }

    pub(super) fn schedule(&mut self, path: &str, schedule: &Schedule) {
        if parse_date(&schedule.from).is_none() {
            self.error(&format!("{path}.from"), "not a date");
        }
        if let Some(moves) = &schedule.moves {
            self.href(&format!("{path}.moves"), moves);
        }
        self.parts(&format!("{path}.lanes"), schedule.lanes.len(), 0);
        for lane in &schedule.lanes {
            self.text(&format!("{path}.lanes"), lane);
        }
        self.count(schedule.entries.len());
        let mut seen = BTreeSet::new();
        for (index, entry) in schedule.entries.iter().enumerate() {
            let at = format!("{path}.entries[{index}]");
            self.text(&format!("{at}.id"), &entry.id);
            self.text(&format!("{at}.title"), &entry.title);
            if entry.id.is_empty() || !seen.insert(entry.id.as_str()) {
                self.error(&format!("{at}.id"), "every entry has an id of its own");
            }
            self.range(&at, &entry.starts, entry.ends.as_deref());
            if entry
                .lane
                .as_ref()
                .is_some_and(|lane| !schedule.lanes.contains(lane))
            {
                self.error(&format!("{at}.lane"), "not one of the lanes");
            }
            if schedule.view == ScheduleView::Timeline && !is_time(&entry.starts) {
                self.error(&at, "a timeline has times, not days");
            }
            if let Some(href) = &entry.href {
                self.target(&format!("{at}.href"), href);
            }
        }
    }

    pub(super) fn grid(&mut self, path: &str, grid: &Grid) {
        self.href(&format!("{path}.action"), &grid.action);
        self.text(&format!("{path}.submit_label"), &grid.submit_label);
        let columns: BTreeSet<String> = self
            .fields(path, &grid.columns, true)
            .into_iter()
            .map(str::to_owned)
            .collect();
        if columns.is_empty() || !grid.columns.iter().all(|field| fits_a_cell(&field.input)) {
            self.error(
                &format!("{path}.columns"),
                "an input that does not fit a cell, or none",
            );
        }
        if grid.columns.iter().any(|field| field.readonly) {
            self.error(
                &format!("{path}.columns"),
                "a cell can always be changed: show the rest in the label of the row",
            );
        }
        if grid.rows.len() > MAX_GRID_ROWS {
            self.error(
                &format!("{path}.rows"),
                format!("at most {MAX_GRID_ROWS} rows"),
            );
        }
        let mut seen = BTreeSet::new();
        for (index, row) in grid.rows.iter().enumerate() {
            let at = format!("{path}.rows[{index}]");
            self.count(1 + row.values.len());
            self.text(&format!("{at}.label"), &row.label);
            if !is_field_name(&row.id) || !seen.insert(row.id.as_str()) {
                self.error(&format!("{at}.id"), "not a row id, or there twice");
            }
            for (name, value) in &row.values {
                self.text(&at, value);
                if !columns.contains(name) {
                    self.error(&at, "a value of no column");
                }
            }
        }
    }

    pub(super) fn pictures(&mut self, path: &str, pictures: &Pictures) {
        self.parts(&format!("{path}.pictures"), pictures.pictures.len(), 0);
        if pictures.per_page == Some(0) {
            self.error(&format!("{path}.per_page"), "at least one");
        }
        if pictures
            .columns
            .is_some_and(|columns| !(1..=8).contains(&columns))
        {
            self.error(&format!("{path}.columns"), "1 to 8 fit a row");
        }
        if pictures.links.len() > pictures.pictures.len() {
            self.error(&format!("{path}.links"), "more links than pictures");
        }
        for (index, link) in pictures.links.iter().enumerate() {
            if !link.is_empty() {
                self.target(&format!("{path}.links[{index}]"), link);
            }
        }
        for (index, picture) in pictures.pictures.iter().enumerate() {
            self.picture(&format!("{path}.pictures[{index}]"), picture);
        }
    }
}

/// Whether `mask` is one: `9` stands for a digit, `a` for a letter, `*` for either, and
/// `` -/.():+ `` or a space for itself.
pub(super) fn is_mask(mask: &str) -> bool {
    (1..=40).contains(&mask.len())
        && mask.chars().all(|c| "9a*-/.():+ ".contains(c))
        && mask.contains(['9', 'a', '*'])
}

/// Whether `value` has the form of `mask`.
pub(super) fn fits_mask(mask: &str, value: &str) -> bool {
    mask.chars().count() == value.chars().count()
        && mask
            .chars()
            .zip(value.chars())
            .all(|(wanted, given)| match wanted {
                '9' => given.is_ascii_digit(),
                'a' => given.is_alphabetic(),
                '*' => given.is_alphanumeric(),
                other => other == given,
            })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::{UiDocument, UiNode};
    use super::*;

    fn problems(node: Value) -> usize {
        let Ok(node) = serde_json::from_value::<UiNode>(node) else {
            return 1;
        };
        let mut document = UiDocument::new("x");
        document.body.push(node);
        document
            .validate("/plugins/shop/")
            .err()
            .map_or(0, |errors| errors.len())
    }

    #[test]
    fn a_thread_is_checked_in_every_part_and_at_every_level() {
        let hidden = json!({"type": "form", "action": "vote", "submit_label": "Helpful",
            "fields": [{"name": "id", "label": "id", "input": {"kind": "hidden", "value": "1"}}]});
        let good = json!({"name": "Ann", "href": "https://example.org",
            "time": {"at": "2027-01-02T03:04:05Z", "show": "relative", "href": "at/1"},
            "mark": "Team", "detail": "Answer to Ben", "picture": {"src": "/files/1", "alt": ""},
            "children": [{"type": "text", "text": "Fine."}],
            "actions": [{"type": "button", "text": "Answer", "href": "at/1", "style": "secondary"}, hidden],
            "opened": [{"type": "text", "text": "More"}],
            "rest": {"text": "2 more answers", "href": "at/1"}});
        let thread =
            |entry: Value| json!({"type": "thread", "label": "Comments", "entries": [entry]});
        let below = |mut entry: Value, levels: usize| {
            for _ in 0..levels {
                entry = json!({"name": "Ben", "answers": [entry]});
            }
            thread(entry)
        };
        assert_eq!(problems(thread(json!({"name": "Ann"}))), 0);
        assert_eq!(problems(below(good.clone(), MAX_ANSWER_LEVELS)), 0);
        assert_eq!(problems(below(good.clone(), MAX_ANSWER_LEVELS + 1)), 1);
        assert_eq!(problems(json!({"type": "thread", "entries": []})), 1);
        let long = "x".repeat(super::super::MAX_TEXT_LEN + 1);
        let open = json!({"type": "form", "action": "vote", "submit_label": "x",
            "fields": [{"name": "id", "label": "id", "input": {"kind": "text", "value": ""}}]});
        for (key, wrong) in [
            ("name", json!(long)),
            ("mark", json!(long)),
            ("detail", json!(long)),
            ("href", json!("javascript:alert(1)")),
            ("time", json!({"at": "yesterday"})),
            (
                "time",
                json!({"at": "2027-01-02T03:04:05Z", "href": "https://example.org"}),
            ),
            (
                "picture",
                json!({"src": "https://evil.example/a.png", "alt": ""}),
            ),
            (
                "picture",
                json!({"src": "/files/1", "alt": "", "caption": "me"}),
            ),
            (
                "children",
                json!([{"type": "heading", "level": 9, "text": "x"}]),
            ),
            ("actions", json!([{"type": "text", "text": "x"}])),
            ("actions", json!([open])),
            (
                "opened",
                json!([{"type": "link", "text": "x", "href": "http://example.org"}]),
            ),
            ("rest", json!({"text": "x", "href": "https://example.org"})),
            ("html", json!("<b>")),
        ] {
            let mut entry = good.clone();
            entry[key] = wrong.clone();
            assert_eq!(problems(below(entry, 2)), 1, "{key}: {wrong}");
        }
        let node: UiNode = serde_json::from_value(below(good, 2)).expect("a thread");
        let mut seen = 0;
        node.walk(&mut |_| seen += 1);
        assert_eq!(seen, 5, "the thread, and what is in the deepest answer");
    }

    #[test]
    fn captions_are_files_of_this_site_with_a_language_and_a_label() {
        let film = |captions: Value| json!({"type": "video", "title": "x", "src": "/files/film", "captions": captions});
        let good = json!({"language": "pt-BR", "label": "Português", "src": "/files/film-pt"});
        assert_eq!(problems(film(json!([good]))), 0);
        for (key, value) in [
            ("src", "https://evil.example/a.vtt"),
            ("src", "//evil.example/a.vtt"),
            ("language", "en\"><script>"),
            ("language", ""),
            ("label", " "),
            ("other", "x"),
        ] {
            let mut bad = good.clone();
            bad[key] = value.into();
            assert_eq!(problems(film(json!([bad]))), 1, "{key} {value}");
        }
        assert_eq!(problems(film(json!(vec![good; 51]))), 1);
    }

    #[test]
    fn nothing_comes_from_elsewhere_and_nothing_is_out_of_range() {
        let picture = json!({"src": "/files/a.png", "alt": ""});
        let far = json!({"src": "https://evil.example/a.png", "alt": ""});
        let column = json!({"name": "stock", "label": "Stock", "input": {"kind": "number"}});
        let file = json!({"name": "f", "label": "F", "input": {"kind": "file", "accept": ["pdf"], "max_bytes": 1}});
        let password = json!({"name": "p", "label": "P", "input": {"kind": "password"}});
        let row = json!({"id": "r1", "label": "One", "values": {"stock": "3"}});
        let grid = |action: &str, column: &Value, rows: Value| json!({"type": "grid", "action": action, "submit_label": "Save", "columns": [column], "rows": rows});
        assert_eq!(problems(grid("save", &column, json!([row]))), 0);
        let entry = json!({"id": "1", "title": "x", "starts": "2027-01-01T10:00:00Z"});
        let schedule = |change: Value| {
            let mut node = json!({"type": "schedule", "view": "week", "from": "2027-01-01", "entries": [entry]});
            for (key, value) in change.as_object().expect("fields") {
                node[key] = value.clone();
            }
            node
        };
        assert_eq!(problems(schedule(json!({"moves": "move"}))), 0);
        for bad in [
            json!({"type": "slides", "label": "x", "slides": []}),
            json!({"type": "slides", "label": "x", "slides": [{"picture": far}]}),
            json!({"type": "slides", "label": "x", "slides": [{"href": "https://evil.example/"}]}),
            json!({"type": "slides", "label": "x", "slides": [{}], "autoplay_seconds": 1}),
            json!({"type": "slides", "label": "x", "slides": [{"layers": [{"place": "top", "children":
                [{"type": "form", "action": "/admin", "fields": [], "submit_label": "x"}]}]}]}),
            json!({"type": "pdf", "title": "x", "src": "https://evil.example/a.pdf"}),
            json!({"type": "audio", "title": "x", "src": "//evil.example/a.mp3"}),
            json!({"type": "audio", "title": "x", "src": "/a.mp3",
                   "chapters": [{"title": "b", "seconds": 9}, {"title": "a", "seconds": 9}]}),
            json!({"type": "compare", "label": "x", "before": picture, "after": far}),
            json!({"type": "map", "title": "x", "markers": [{"title": "x", "latitude": 91, "longitude": 0}]}),
            json!({"type": "map", "title": "x", "markers": [], "tiles": "https://evil.example/{z}"}),
            json!({"type": "map", "title": "x", "markers": [],
                   "shapes": [{"title": "x", "outline": [[0, 0], [1, 1]], "closed": true}]}),
            json!({"type": "floating", "corner": "top_left", "children": []}),
            json!({"type": "floating", "corner": "everywhere", "children": [{"type": "text", "text": "x"}]}),
            schedule(json!({"moves": "https://evil.example/"})),
            schedule(json!({"moves": "/admin"})),
            schedule(json!({"entries": [entry, entry]})),
            schedule(json!({"entries": [{"id": "1", "title": "x", "starts": "soon"}]})),
            schedule(
                json!({"entries": [{"id": "1", "title": "x", "starts": "2027-01-01", "lane": "a"}]}),
            ),
            schedule(
                json!({"view": "timeline", "entries": [{"id": "1", "title": "x", "starts": "2027-01-01"}]}),
            ),
            grid("/admin", &column, json!([])),
            grid("save", &file, json!([])),
            grid("save", &password, json!([])),
            grid("save", &column, json!([row, row])),
            grid(
                "save",
                &column,
                json!([{"id": "r1", "label": "x", "values": {"price": "1"}}]),
            ),
            json!({"type": "pictures", "layout": "grid", "pictures": [far]}),
            json!({"type": "pictures", "layout": "grid", "pictures": [], "per_page": 0}),
        ] {
            assert!(problems(bad.clone()) > 0, "{bad}");
        }
    }

    #[test]
    fn a_grid_takes_back_only_its_own_cells() {
        let grid: Grid = serde_json::from_value(json!({
            "action": "save", "submit_label": "Save",
            "columns": [{"name": "stock", "label": "Stock", "required": true,
                         "input": {"kind": "number", "min": 0.0}}],
            "rows": [{"id": "r1", "label": "One"}, {"id": "r2", "label": "Two"}],
        }))
        .expect("a grid");
        let read = |cells: &[(&str, &str)]| {
            let cells: Vec<(String, String)> = cells
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            grid.read(&cells)
        };
        let saved = read(&[("_token", "x"), ("r1.stock", "3")]).expect("saved");
        assert_eq!(saved["r1"]["stock"], "3");
        assert_eq!(saved.len(), 1, "a row that was not sent is not changed");
        for bad in [
            &[("r3.stock", "3")][..],
            &[("r1.price", "3")],
            &[("r1.stock", "-1")],
            &[("r1.stock", "many")],
            &[("r1.stock", "")],
            &[("r1.stock", "1"), ("r1.stock", "2")],
            &[("r1.stock.x", "1")],
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn masks_are_simple() {
        assert!(is_mask("99/99/9999") && is_mask("aa 9999 *"));
        for bad in ["", "---", "[0-9]+", "<b>"] {
            assert!(!is_mask(bad), "{bad}");
        }
        assert!(fits_mask("99-aa", "12-xy"));
        for bad in ["1-xy", "12-x1", "12xy", "12-xyz", ""] {
            assert!(!fits_mask("99-aa", bad), "{bad}");
        }
    }
}
