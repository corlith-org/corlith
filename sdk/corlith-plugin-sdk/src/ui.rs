//! Declarative UI documents.
//!
//! Plugins never ship JavaScript. A plugin route that wants to show something in the admin
//! returns a [`UiDocument`] with content type [`UI_CONTENT_TYPE`]; one generic frontend page
//! renders it. All text is plain text (the renderer escapes it), except [`UiNode::RichText`],
//! which the host passes through the site's own text format.
//!
//! **Where links go.** Whatever changes something (form, row and bulk actions) stays inside
//! the plugin's own mount (`/plugins/<id>/`: [`check_href`]). Links and pictures may also be
//! paths elsewhere on the same site ([`check_target`]). Only nodes whose description says so (as
//! `link`, `links`, `map_link` and `video`) may name another site, over `https` ([`check_link`]).
//! `link`, `links` and `button` may also open a mail or a call ([`check_contact`]).
//!
//! This file is the single definition of the format. It is compiled into both the guest SDK
//! (`corlith-plugin-sdk`) and the host (`corlith-plugin`, via `#[path]`), so it may only
//! depend on `serde`, `serde_json` and `std`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::records::{is_clock, is_time, parse_date};

#[path = "icons.rs"]
mod icons;
#[path = "look.rs"]
mod look;
#[path = "nodes.rs"]
mod nodes;
pub use icons::{ICONS, icon};
pub use look::*;
pub use nodes::*;

/// Content type of a response body holding a [`UiDocument`].
pub const UI_CONTENT_TYPE: &str = "application/vnd.corlith.ui+json";
/// The document format version this code understands.
pub const UI_VERSION: u32 = 1;
/// Largest accepted serialized document.
pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// Deepest accepted nesting of containers (sections, columns, tabs, popups…).
pub const MAX_DEPTH: usize = 8;
/// Budget for nodes plus table cells, key/value items, form fields and select options.
pub const MAX_ELEMENTS: usize = 5_000;
/// Longest accepted single text value.
pub const MAX_TEXT_LEN: usize = 10_000;
/// Longest accepted link or form action.
pub const MAX_HREF_LEN: usize = 2_048;
/// Longest link to another site or elsewhere on this one.
pub const MAX_LINK_LEN: usize = 500;
/// Largest file a `file` input may ask for.
pub const MAX_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;
/// Most links in the help or the label of one field.
pub const MAX_FIELD_LINKS: usize = 10;
/// Most groups a `repeat` input may hold.
pub const MAX_REPEAT: u32 = 50;

fn yes() -> bool {
    true
}

/// A complete page of declarative UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDocument {
    /// Always [`UI_VERSION`].
    pub version: u32,
    pub title: String,
    #[serde(default)]
    pub body: Vec<UiNode>,
}

/// One block of a [`UiDocument`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiNode {
    /// `level` 1–6.
    Heading {
        level: u8,
        text: String,
    },
    Text {
        text: String,
    },
    KeyValue {
        items: Vec<KeyValue>,
    },
    /// Every row has exactly one cell per column.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        /// The reader can sort and filter the rows shown.
        #[serde(default, skip_serializing_if = "is_false")]
        sortable: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        filterable: bool,
        /// What can be done with each row: empty, or one list per row.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        actions: Vec<Vec<Action>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bulk: Option<Bulk>,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    /// `href` is relative to the plugin mount, a path on this site or an `https://` address
    /// (shown as leading away, opened without a referrer), or a `mailto:` or `tel:` address
    /// ([`check_contact`]).
    Link {
        text: String,
        href: String,
    },
    Form(Form),
    /// Groups children.
    Section {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        children: Vec<UiNode>,
    },
    /// A picture of the media library.
    Image(Picture),
    /// What a person said, as a quotation with its source.
    Quote(Quote),
    /// Who somebody is: not what they said, which is a [`UiNode::Quote`].
    Person(Person),
    /// What people wrote to each other, answers below what they answer.
    Thread(Thread),
    /// Pictures side by side; `viewer` lets the reader open them large.
    Gallery {
        images: Vec<Picture>,
        #[serde(default)]
        viewer: bool,
    },
    /// Text in the site's own text format, which the host sanitises. Never trusted markup.
    RichText {
        text: String,
    },
    /// An icon of the site, by itself or before a few words.
    Icon(Icon),
    /// Links and buttons side by side, which wrap.
    Links(Links),
    /// A link drawn as a button, to a place on this site, a `mailto:` or a `tel:` address. What
    /// changes something is a form.
    Button {
        text: String,
        href: String,
        #[serde(default)]
        style: ButtonStyle,
    },
    Badge {
        text: String,
        level: NoticeLevel,
    },
    /// `value` of `max` stars, from `count` ratings.
    Rating {
        value: f64,
        max: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u64>,
    },
    Progress {
        label: String,
        value: f64,
        max: f64,
    },
    /// Always drawn with its data as a table. One value per label in every series.
    Chart {
        kind: ChartKind,
        title: String,
        labels: Vec<String>,
        series: Vec<Series>,
    },
    List {
        #[serde(default)]
        ordered: bool,
        items: Vec<ListItem>,
        #[serde(default, skip_serializing_if = "ListStyle::is_stacked")]
        style: ListStyle,
        /// What the links of a [`ListStyle::Row`] lead through; read out, not shown.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
    },
    /// 2 to 4 columns, one below the other on a narrow screen.
    Columns {
        columns: Vec<Vec<UiNode>>,
    },
    Tabs {
        tabs: Vec<Panel>,
    },
    Accordion {
        items: Vec<Panel>,
    },
    /// A month of entries.
    Calendar {
        /// The first day shown, `YYYY-MM-DD`.
        from: String,
        entries: Vec<CalendarEntry>,
    },
    /// A place, as text, with a link to a map elsewhere. No map is embedded.
    MapLink {
        text: String,
        address: String,
        href: String,
    },
    /// Shown instead of an empty list.
    Empty {
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<Target>,
    },
    Pagination {
        page: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pages: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// Nothing is fetched from `src` before the reader presses play.
    Video {
        title: String,
        src: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        poster: Option<String>,
        /// What is said and heard, as WebVTT files of this site; the first is shown at once.
        /// A video with speech needs them (WCAG 1.2.2).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        captions: Vec<Captions>,
    },
    /// Time left until `until` (`YYYY-MM-DDTHH:MM:SSZ`), then `after`.
    Countdown {
        until: String,
        after: String,
    },
    /// Text with a button that copies it.
    Copy {
        label: String,
        text: String,
    },
    /// Shown over the page when `trigger` happens, at most as often as `frequency` says.
    Popup {
        /// Unique in the document: what the browser remembers it by.
        id: String,
        title: String,
        trigger: Trigger,
        #[serde(default)]
        frequency: Frequency,
        children: Vec<UiNode>,
    },
    /// A strip across the page.
    Bar {
        id: String,
        #[serde(default)]
        tone: BarTone,
        #[serde(default)]
        dismissible: bool,
        #[serde(default)]
        frequency: Frequency,
        children: Vec<UiNode>,
    },
    /// Panels shown one after the other.
    Steps {
        steps: Vec<Panel>,
    },
    /// A piece of another package, which the manifest names in `[[slots]]`. The host draws it,
    /// or nothing where that package does not run; pieces inside it are left out.
    Piece {
        package: String,
        piece: String,
        /// The settings an editor would fill in, checked against the piece's own.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        settings: BTreeMap<String, serde_json::Value>,
    },
    /// A part of the page that can be replaced without leaving it: by what an [`Updates`]
    /// node answers, or by itself. A change is announced to screen readers.
    ///
    /// [`Updates`]: UiNode::Updates
    Region {
        /// Unique in the document.
        id: String,
        children: Vec<UiNode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh: Option<Refresh>,
    },
    /// The forms and buttons in here put the document they answer with in place of the region
    /// `region`. Without scripts they work as they do anywhere else.
    Updates {
        region: String,
        children: Vec<UiNode>,
    },
    /// What a form is answered with: the confirmation. With `focus` the keyboard and what reads the
    /// page out go to it, unless the visitor is typing; without it is only announced.
    Answer {
        #[serde(default = "yes")]
        focus: bool,
        children: Vec<UiNode>,
    },
    Slides(Slides),
    Pdf(Pdf),
    Audio(Audio),
    Compare(Compare),
    Map(Map),
    Floating(Floating),
    Schedule(Schedule),
    Grid(Grid),
    Pictures(Pictures),
}

/// The captions of a video in one language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Captions {
    /// As `en` or `pt-BR`.
    pub language: String,
    /// What the reader chooses them by: "English".
    pub label: String,
    /// A path on this site.
    pub src: String,
}

/// Most languages of one video's captions.
pub const MAX_CAPTIONS: usize = 50;

/// A region that asks for itself again while the page is in view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refresh {
    /// A `GET` route of the plugin that answers the region's new content.
    pub href: String,
    /// [`MIN_REFRESH_SECONDS`] to an hour.
    pub seconds: u32,
}

/// Shortest time between two refreshes of a region.
pub const MIN_REFRESH_SECONDS: u32 = 10;

fn is_false(value: &bool) -> bool {
    !*value
}

/// A picture: `src` is a path on this site (the `url` of a media item).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub src: String,
    /// What it shows, for who cannot see it (empty: decoration).
    pub alt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

/// One of [`ICONS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Icon {
    pub icon: String,
    /// Words beside it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// What it says to those who cannot see it, where no `text` does. Empty: decoration.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default)]
    pub size: IconSize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconSize {
    /// As high as the words.
    #[default]
    Small,
    Medium,
    Large,
}

/// Links and buttons side by side, each large enough to tap. On a narrow screen they wrap.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Links {
    /// What the links are, read out before them: "Share this page".
    pub label: String,
    pub links: Vec<RowLink>,
    /// One below the other, as in a column of a menu.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stacked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowLink {
    /// What it is called, also where only its icon is shown.
    pub text: String,
    /// As a [`UiNode::Link`]'s.
    pub href: String,
    /// One of [`ICONS`]. Never read out.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Show the icon alone; `text` is read out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub icon_only: bool,
    /// Drawn as a button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<ButtonStyle>,
    /// The page one is on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub current: bool,
}

impl RowLink {
    pub fn new(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            href: href.into(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = name.into();
        self
    }
}

/// Most links of one row.
pub const MAX_ROW_LINKS: usize = 50;

/// What a person said: the words in a `blockquote`, who they are in its caption. Every field is
/// text, never markup. Search engines do not accept a site's own testimonials as review stars, so
/// the host writes no structured data for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quote {
    /// The words, without quotation marks: the page draws those in the reader's language.
    pub text: String,
    /// A headline over the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// What else is known of them, such as a company; one line each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Where the first line of `detail` leads, or the name without one: as a `link`'s `href`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// A word on the words themselves, such as "Shortened" or "Translated".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A small round portrait beside the name, without a caption. Leave `alt` empty unless it
    /// says more than the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
    /// 1 to 5 stars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
}

/// The card of a person. Every field is text, never markup; what is left out leaves no room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub name: String,
    /// Where the name leads: as a `link`'s `href`, no mail and no call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// What they do, such as "Editor".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// A few words about them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// A round portrait, without a caption. Leave `alt` empty unless it says more than the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
    /// Ways to reach them, as in a [`UiNode::Links`]; read out as links of this person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<RowLink>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    #[default]
    Primary,
    Secondary,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
    /// Parts of a whole: one series, nothing negative.
    Share,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListStyle {
    #[default]
    Stacked,
    /// Links side by side, as for the sections of a package. Every item is a link, and the list
    /// has a `label`.
    Row,
}

impl ListStyle {
    #[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
    fn is_stacked(&self) -> bool {
        *self == Self::Stacked
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// The link leads to the page it is on. At most one in a list.
    #[serde(default, skip_serializing_if = "is_false")]
    pub current: bool,
}

/// A titled part of tabs, an accordion or steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub title: String,
    pub children: Vec<UiNode>,
}

/// `starts` and `ends` are both moments (`YYYY-MM-DDTHH:MM:SSZ`) or both dates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarEntry {
    pub title: String,
    pub starts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub text: String,
    pub href: String,
}

/// A button that posts to one of the plugin's own routes (with the site's CSRF token).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub label: String,
    /// Relative to the plugin mount.
    pub action: String,
    /// Asked before it is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Cannot simply be taken back: it looks like the others, is always asked about, and its
    /// button is red where it is asked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub danger: bool,
    /// Behind the row's button "More". For the actions of a row only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub more: bool,
}

/// Actions on every selected row: posts `field=<id>` for each.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bulk {
    pub field: String,
    /// One id per row.
    pub ids: Vec<String>,
    pub actions: Vec<Action>,
    /// Those of `ids` that are ticked when the page is drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chosen: Vec<String>,
}

/// When a popup opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case", deny_unknown_fields)]
pub enum Trigger {
    Delay {
        seconds: u32,
    },
    /// Once this part of the page was scrolled past.
    Scroll {
        percent: u8,
    },
    /// When the pointer leaves the page.
    Exit {},
    /// By a button with this text.
    Click {
        text: String,
    },
}

/// The colours of a [`UiNode::Bar`]: pairs of the site's theme that are checked for contrast.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarTone {
    #[default]
    Accent,
    Surface,
    Plain,
}

/// How often one browser sees a popup or a dismissed bar again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case", deny_unknown_fields)]
pub enum Frequency {
    Page {},
    #[default]
    Session,
    Days {
        days: u32,
    },
    Once {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// A form that submits to one of the plugin's own routes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    /// Relative to the plugin mount, like [`UiNode::Link::href`].
    pub action: String,
    #[serde(default)]
    pub method: FormMethod,
    pub fields: Vec<FormField>,
    pub submit_label: String,
    /// Shown a few fields at a time; every field is in exactly one step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<FormStep>,
    /// Shown as the visitor fills the form in; compute them again when it arrives
    /// ([`Form::total`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<Total>,
    /// The fields side by side with a small button at the end, for the filters of a list. For a
    /// `GET` form without steps and totals.
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact: bool,
    /// Of a compact form: after this many fields the rest are behind "More filters", which is
    /// open while one of them is in use. Those behind it cannot be required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_after: Option<u32>,
    /// How it is drawn, where it is not a compact form. Left out: as the theme has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<FormLook>,
    /// The button is drawn plain, not filled: for what takes something back or is not the
    /// page's main action. Of no use on a compact form, whose button is plain already.
    #[serde(default, skip_serializing_if = "is_false")]
    pub quiet: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormStep {
    pub title: String,
    pub fields: Vec<String>,
}

/// `base` plus what each term adds, in minor units (cents).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Total {
    pub label: String,
    /// Three capital letters.
    pub currency: String,
    #[serde(default)]
    pub base: i64,
    pub terms: Vec<Term>,
}

/// What one field adds to a [`Total`]: its whole number times `each`, or the price of each
/// option chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Term {
    pub field: String,
    #[serde(default)]
    pub each: i64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prices: BTreeMap<String, i64>,
}

/// A condition on an earlier field of the same form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShowIf {
    pub field: String,
    pub is: Is,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// The value, or one of the values, is `value`.
    Equal,
    NotEqual,
    /// Numbers.
    AtLeast,
    AtMost,
    /// Something, or nothing, was filled in (`value` is left out).
    Filled,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FormMethod {
    Get,
    #[default]
    Post,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormField {
    /// Lowercase letter first, then lowercase letters, digits or `_`; unique in the form.
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    pub input: Input,
    /// An example inside the empty input. Never the only place that says what goes in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    /// Shown only while all of these hold; a hidden field's value is ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub show_if: Vec<ShowIf>,
    /// How much room it takes and what is seen of it.
    #[serde(default, skip_serializing_if = "Layout::is_plain")]
    pub layout: Layout,
    /// Of a `number`: it goes up and down by this, counted from `min` (or from 0). Left out: any
    /// number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// Shown and sent, not to be changed: the host passes on the value the form was drawn with,
    /// whatever the browser says. For inputs that are typed in.
    #[serde(default, skip_serializing_if = "is_false")]
    pub readonly: bool,
    /// Of a `select`: with scripts the options are found by typing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub searchable: bool,
    /// Beside the options of `radio` and `checkboxes`, by their values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks: BTreeMap<String, Mark>,
    /// Words of the description, or of the label of a `checkbox`, that lead somewhere: each `text`
    /// is a link where it first stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Target>,
    /// Of `text` and `textarea`: says how many characters there are, of how many a `text` takes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub count: bool,
    /// Of `email`: when the address looks mistyped, offers the likely one. Nothing is changed
    /// unless the visitor takes it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub suggest: bool,
}

/// What stands beside an option. Its label says what it is, so this is not read out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// A picture of the media library: a path of this site.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub picture: String,
    /// One of [`ICONS`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

/// The typed input of a [`FormField`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Text {
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<u32>,
    },
    Textarea {
        #[serde(default)]
        value: String,
    },
    Number {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
    },
    Checkbox {
        #[serde(default)]
        checked: bool,
    },
    Select {
        options: Vec<SelectOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    Email {
        #[serde(default)]
        value: String,
    },
    Url {
        #[serde(default)]
        value: String,
    },
    Hidden {
        value: String,
    },
    /// `YYYY-MM-DD`, between `min` and `max`.
    Date {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// `HH:MM`.
    Time {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
    /// `YYYY-MM-DDTHH:MM`, in the site's time zone.
    Datetime {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
    File {
        /// Extensions, such as `pdf`.
        accept: Vec<String>,
        max_bytes: u64,
        #[serde(default = "one")]
        max_files: u32,
    },
    Radio {
        options: Vec<SelectOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    Checkboxes {
        options: Vec<SelectOption>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        values: Vec<String>,
    },
    /// 1 to `max` stars.
    Rating {
        max: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<u8>,
    },
    Tel {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
    /// Never comes with a value.
    Password {},
    /// Drawn or typed.
    Signature {},
    /// A content item, picked by title; the value is its id.
    Item {
        entity_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// An account, picked by a person who may list accounts; the value is its id. Only in
    /// documents of the administration.
    Account {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// A slider from `min` to `max`; the value is a number.
    Range {
        min: f64,
        max: f64,
        step: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
    },
    /// `#rrggbb`.
    Colour {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
    /// Text of a fixed form: in `mask`, `9` is a digit, `a` a letter, `*` either, and
    /// anything else itself (`99/99/9999`).
    Masked {
        mask: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
    /// Where an administrator signs in at the service of a `[[connections]]` entry, and out
    /// again. The host draws it and handles both; the form sends nothing for it. Only in
    /// documents of the administration.
    Connection {
        connection: String,
    },
    /// Text between the fields, which is the description; a label is its title. The form sends
    /// nothing for it.
    Note {},
    /// The same fields several times, sent as `<name>.<number>.<field>`.
    Repeat {
        fields: Vec<FormField>,
        #[serde(default)]
        min: u32,
        max: u32,
    },
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// One problem found by [`UiDocument::validate`]; `path` locates it (`body[2].rows[0]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl UiDocument {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            version: UI_VERSION,
            title: title.into(),
            body: Vec::new(),
        }
    }

    /// Append a node (builder style).
    pub fn push(mut self, node: UiNode) -> Self {
        self.body.push(node);
        self
    }

    /// Parse and validate a serialized document for a plugin mounted at `mount`
    /// (e.g. `/plugins/hello/`).
    pub fn parse(bytes: &[u8], mount: &str) -> Result<Self, Vec<UiError>> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(vec![UiError::new(
                "",
                format!("document exceeds {MAX_DOCUMENT_BYTES} bytes"),
            )]);
        }
        let document: Self = serde_json::from_slice(bytes)
            .map_err(|error| vec![UiError::new("", format!("malformed document: {error}"))])?;
        document.validate(mount)?;
        Ok(document)
    }

    /// The pieces of other packages it shows: package and piece.
    pub fn slots(&self) -> Vec<(&str, &str)> {
        let mut found = Vec::new();
        for node in &self.body {
            node.walk(&mut |node| {
                if let UiNode::Piece { package, piece, .. } = node {
                    found.push((package.as_str(), piece.as_str()));
                }
            });
        }
        found
    }

    /// Check version, nesting depth, size budgets, form field names and that every link
    /// and form action stays inside `mount`.
    pub fn validate(&self, mount: &str) -> Result<(), Vec<UiError>> {
        let mut checker = Checker {
            mount,
            errors: Vec::new(),
            elements: 0,
            ids: BTreeSet::new(),
        };
        if self.version != UI_VERSION {
            checker.error(
                "version",
                format!(
                    "unsupported version {} (expected {UI_VERSION})",
                    self.version
                ),
            );
        }
        checker.text("title", &self.title);
        checker.nodes("body", &self.body, 1);
        if checker.elements > MAX_ELEMENTS {
            checker.error(
                "",
                format!("document has more than {MAX_ELEMENTS} elements"),
            );
        }
        if checker.errors.is_empty() {
            Ok(())
        } else {
            Err(checker.errors)
        }
    }
}

impl UiNode {
    pub fn heading(level: u8, text: impl Into<String>) -> Self {
        Self::Heading {
            level,
            text: text.into(),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn notice(level: NoticeLevel, text: impl Into<String>) -> Self {
        Self::Notice {
            level,
            text: text.into(),
        }
    }

    /// The icon `name` of the site before `text`, which may be empty.
    pub fn icon(name: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Icon(Icon {
            icon: name.into(),
            text: text.into(),
            ..Icon::default()
        })
    }

    pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Link {
            text: text.into(),
            href: href.into(),
        }
    }

    pub fn key_value<K: Into<String>, V: Into<String>>(
        items: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self::KeyValue {
            items: items
                .into_iter()
                .map(|(key, value)| KeyValue {
                    key: key.into(),
                    value: value.into(),
                })
                .collect(),
        }
    }

    pub fn table(columns: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self::Table {
            columns,
            rows,
            sortable: false,
            filterable: false,
            actions: Vec::new(),
            bulk: None,
        }
    }

    pub fn image(src: impl Into<String>, alt: impl Into<String>) -> Self {
        Self::Image(Picture {
            src: src.into(),
            alt: alt.into(),
            caption: None,
        })
    }

    pub fn rich_text(text: impl Into<String>) -> Self {
        Self::RichText { text: text.into() }
    }

    pub fn button(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Button {
            text: text.into(),
            href: href.into(),
            style: ButtonStyle::Primary,
        }
    }

    pub fn badge(level: NoticeLevel, text: impl Into<String>) -> Self {
        Self::Badge {
            text: text.into(),
            level,
        }
    }

    pub fn list<T: Into<String>>(items: impl IntoIterator<Item = T>) -> Self {
        Self::List {
            ordered: false,
            items: items
                .into_iter()
                .map(|text| ListItem {
                    text: text.into(),
                    ..ListItem::default()
                })
                .collect(),
            style: ListStyle::Stacked,
            label: String::new(),
        }
    }

    /// Links side by side (text and address), as for the sections of a package; the one to
    /// `here` is marked as the page one is on.
    pub fn sections<T: Into<String>, H: Into<String>>(
        label: impl Into<String>,
        here: &str,
        links: impl IntoIterator<Item = (T, H)>,
    ) -> Self {
        let item = |(text, href): (T, H)| {
            let href = href.into();
            ListItem {
                text: text.into(),
                current: href == here,
                href: Some(href),
            }
        };
        Self::List {
            ordered: false,
            items: links.into_iter().map(item).collect(),
            style: ListStyle::Row,
            label: label.into(),
        }
    }

    pub fn chart(
        kind: ChartKind,
        title: impl Into<String>,
        labels: Vec<String>,
        series: Vec<Series>,
    ) -> Self {
        Self::Chart {
            kind,
            title: title.into(),
            labels,
            series,
        }
    }

    pub fn columns(columns: Vec<Vec<UiNode>>) -> Self {
        Self::Columns { columns }
    }

    pub fn tabs(tabs: Vec<Panel>) -> Self {
        Self::Tabs { tabs }
    }

    pub fn accordion(items: Vec<Panel>) -> Self {
        Self::Accordion { items }
    }

    pub fn empty(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Empty {
            title: title.into(),
            text: text.into(),
            link: None,
        }
    }

    pub fn popup(
        id: impl Into<String>,
        title: impl Into<String>,
        trigger: Trigger,
        children: Vec<UiNode>,
    ) -> Self {
        Self::Popup {
            id: id.into(),
            title: title.into(),
            trigger,
            frequency: Frequency::default(),
            children,
        }
    }

    pub fn bar(id: impl Into<String>, children: Vec<UiNode>) -> Self {
        Self::Bar {
            id: id.into(),
            tone: BarTone::default(),
            dismissible: true,
            frequency: Frequency::default(),
            children,
        }
    }

    pub fn piece(package: impl Into<String>, piece: impl Into<String>) -> Self {
        Self::Piece {
            package: package.into(),
            piece: piece.into(),
            settings: BTreeMap::new(),
        }
    }

    /// The nodes directly inside this one.
    fn children(&self) -> Vec<&[UiNode]> {
        match self {
            Self::Section { children, .. }
            | Self::Popup { children, .. }
            | Self::Bar { children, .. }
            | Self::Region { children, .. }
            | Self::Updates { children, .. }
            | Self::Answer { children, .. } => vec![children],
            Self::Floating(floating) => vec![&floating.children],
            Self::Thread(thread) => thread.entries.iter().flat_map(Entry::nodes).collect(),
            Self::Slides(slides) => slides
                .slides
                .iter()
                .flat_map(|slide| &slide.layers)
                .map(|layer| layer.children.as_slice())
                .collect(),
            Self::Columns { columns } => columns.iter().map(Vec::as_slice).collect(),
            Self::Tabs { tabs: panels }
            | Self::Accordion { items: panels }
            | Self::Steps { steps: panels } => panels
                .iter()
                .map(|panel| panel.children.as_slice())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Call `visit` for this node and every node inside it.
    pub fn walk<'a>(&'a self, visit: &mut impl FnMut(&'a UiNode)) {
        visit(self);
        for nodes in self.children() {
            nodes.iter().for_each(|node| node.walk(visit));
        }
    }

    pub fn section(title: Option<String>, children: Vec<UiNode>) -> Self {
        Self::Section { title, children }
    }
}

impl Panel {
    pub fn new(title: impl Into<String>, children: Vec<UiNode>) -> Self {
        Self {
            title: title.into(),
            children,
        }
    }
}

impl Action {
    pub fn new(label: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
            ..Self::default()
        }
    }
}

impl FormField {
    pub fn new(name: impl Into<String>, label: impl Into<String>, input: Input) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            description: String::new(),
            required: false,
            input,
            placeholder: String::new(),
            show_if: Vec::new(),
            layout: Layout::default(),
            step: None,
            readonly: false,
            searchable: false,
            marks: BTreeMap::new(),
            links: Vec::new(),
            count: false,
            suggest: false,
        }
    }

    /// Text between the fields. It is shown while its conditions hold, and sends nothing.
    pub fn note(name: impl Into<String>, text: impl Into<String>) -> Self {
        let mut note = Self::new(name, "", Input::Note {});
        note.description = text.into();
        note
    }

    /// Show the value and do not let it be changed.
    pub fn readonly(mut self) -> Self {
        self.readonly = true;
        self
    }

    /// Make `text`, which stands in the description (or the label of a checkbox), a link.
    pub fn link(mut self, text: impl Into<String>, href: impl Into<String>) -> Self {
        self.links.push(Target {
            text: text.into(),
            href: href.into(),
        });
        self
    }

    /// What a form sends for a field with the value it was drawn with; for inputs that can be
    /// [`FormField::readonly`].
    pub fn drawn_value(&self) -> Option<String> {
        Some(match &self.input {
            Input::Text { value, .. }
            | Input::Textarea { value }
            | Input::Email { value }
            | Input::Url { value }
            | Input::Tel { value }
            | Input::Date { value, .. }
            | Input::Time { value }
            | Input::Datetime { value }
            | Input::Masked { value, .. } => value.clone(),
            Input::Number { value, .. } => value.map(|value| value.to_string()).unwrap_or_default(),
            _ => return None,
        })
    }

    /// Take only a part of the row.
    pub fn width(mut self, width: Width) -> Self {
        self.layout.width = width;
        self
    }

    /// Read the label out and do not show it ([`Layout::label_hidden`]).
    pub fn hide_label(mut self) -> Self {
        self.layout.label_hidden = true;
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Show the field only while `field` holds `value`.
    pub fn show_if(mut self, field: impl Into<String>, value: impl Into<String>) -> Self {
        self.show_if.push(ShowIf {
            field: field.into(),
            is: Is::Equal,
            value: value.into(),
        });
        self
    }
}

/// Submitted `(name, value)` pairs, as a form sends them.
pub type Values = [(String, String)];

fn values_of<'a>(values: &'a Values, name: &'a str) -> impl Iterator<Item = &'a str> {
    values
        .iter()
        .filter(move |(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

impl ShowIf {
    fn holds(&self, values: &Values) -> bool {
        let mut given = values_of(values, &self.field).filter(|value| !value.is_empty());
        let compare = |given: Option<&str>, wanted: std::cmp::Ordering| match (
            given.and_then(|v| v.parse::<f64>().ok()),
            self.value.parse::<f64>(),
        ) {
            (Some(given), Ok(limit)) => given == limit || given.partial_cmp(&limit) == Some(wanted),
            _ => false,
        };
        match self.is {
            Is::Equal => given.any(|value| value == self.value),
            Is::NotEqual => !given.any(|value| value == self.value),
            Is::AtLeast => compare(given.next(), std::cmp::Ordering::Greater),
            Is::AtMost => compare(given.next(), std::cmp::Ordering::Less),
            Is::Filled => given.next().is_some(),
            Is::Empty => given.next().is_none(),
        }
    }
}

fn shown_values(fields: &[FormField], values: &Values) -> Vec<(String, String)> {
    let mut shown: Vec<(String, String)> = Vec::new();
    for field in fields {
        // Conditions look only at fields before this one that are shown themselves.
        if !field
            .show_if
            .iter()
            .all(|condition| condition.holds(&shown))
        {
            continue;
        }
        if let Input::Repeat { fields, .. } = &field.input {
            shown.extend(shown_entries(&field.name, fields, values));
        } else {
            let own = values.iter().filter(|(key, _)| *key == field.name);
            shown.extend(own.cloned());
        }
    }
    shown
}

/// The same for the entries of the repeated field `name`: each is a small form of `fields`. What
/// its entries are numbered with is not looked at here.
fn shown_entries(name: &str, fields: &[FormField], values: &Values) -> Vec<(String, String)> {
    let mut entries: Vec<(&str, Vec<(String, String)>)> = Vec::new();
    let mut places: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, value) in values {
        let Some((number, inner)) = key
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.split_once('.'))
        else {
            continue;
        };
        let at = *places.entry(number).or_insert_with(|| {
            entries.push((number, Vec::new()));
            entries.len() - 1
        });
        if let Some((_, entry)) = entries.get_mut(at) {
            entry.push((inner.to_owned(), value.clone()));
        }
    }
    entries
        .iter()
        .flat_map(|(number, entry)| {
            shown_values(fields, entry)
                .into_iter()
                .map(move |(inner, value)| (format!("{name}.{number}.{inner}"), value))
        })
        .collect()
}

impl Form {
    /// The submitted values of the fields that are shown, given what was filled in: what
    /// was sent for a hidden field, or for none of the form's, is left out.
    pub fn shown(&self, values: &Values) -> Vec<(String, String)> {
        shown_values(&self.fields, values)
    }

    /// Check submitted values against the form, as the browser did: one problem per field
    /// (`path` is its name). Returns the values that count ([`Form::shown`]). Uploaded
    /// files are not among the values: the host checks them.
    pub fn accept(&self, values: &Values) -> Result<Vec<(String, String)>, Vec<UiError>> {
        let shown = self.shown(values);
        let mut errors = Vec::new();
        check_values(&self.fields, &shown, "", &mut errors);
        if errors.is_empty() {
            Ok(shown)
        } else {
            Err(errors)
        }
    }

    /// What `total` comes to for submitted `values`, in minor units; `None` when it does not
    /// fit or a value is not one the form offers.
    pub fn total(&self, total: &Total, values: &Values) -> Option<i64> {
        let shown = self.shown(values);
        let mut sum = total.base;
        for term in &total.terms {
            for value in values_of(&shown, &term.field).filter(|value| !value.is_empty()) {
                let adds = if term.prices.is_empty() {
                    let amount: i64 = value.parse().ok().filter(|amount| *amount >= 0)?;
                    term.each.checked_mul(amount)?
                } else {
                    *term.prices.get(value)?
                };
                sum = sum.checked_add(adds)?;
            }
        }
        Some(sum)
    }

    pub fn new(action: impl Into<String>, submit_label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            method: FormMethod::Post,
            fields: Vec::new(),
            submit_label: submit_label.into(),
            steps: Vec::new(),
            totals: Vec::new(),
            compact: false,
            more_after: None,
            look: None,
            quiet: false,
        }
    }

    /// Draw it in this look.
    pub fn look(mut self, look: FormLook) -> Self {
        self.look = Some(look);
        self
    }

    /// Append a field made with [`FormField::new`].
    pub fn with(mut self, field: FormField) -> Self {
        self.fields.push(field);
        self
    }

    /// Append a field (builder style).
    pub fn field(self, name: impl Into<String>, label: impl Into<String>, input: Input) -> Self {
        self.with(FormField::new(name, label, input))
    }
}

fn is_option(options: &[SelectOption], value: &str) -> bool {
    options.iter().any(|option| option.value == value)
}

/// `YYYY-MM-DDTHH:MM`.
fn is_local_time(value: &str) -> bool {
    value
        .split_once('T')
        .is_some_and(|(date, time)| parse_date(date).is_some() && is_clock(time))
}

/// Whether `number` is `min` (or 0) and some whole steps, within what adding them up in binary loses.
fn is_on_step(number: f64, min: Option<f64>, step: f64) -> bool {
    let steps = (number - min.unwrap_or(0.0)) / step;
    (steps - steps.round()).abs() < 1e-6
}

/// Why `value` cannot be the value of `field`.
fn field_problem(field: &FormField, value: &str) -> Option<&'static str> {
    value_problem(&field.input, value).or_else(|| {
        let (step, Input::Number { min, .. }) = (field.step?, &field.input) else {
            return None;
        };
        let number = value.parse().ok()?;
        (!is_on_step(number, *min, step)).then_some("not a value this field takes")
    })
}

/// Why `value` cannot be the value of `input`.
fn value_problem(input: &Input, value: &str) -> Option<&'static str> {
    let ok = match input {
        Input::Text { max_length, .. } => {
            max_length.is_none_or(|max| value.chars().count() <= max as usize)
        }
        Input::Number { min, max, .. } => value.parse::<f64>().is_ok_and(|number| {
            number.is_finite()
                && min.is_none_or(|min| number >= min)
                && max.is_none_or(|max| number <= max)
        }),
        Input::Range { min, max, step, .. } => value.parse::<f64>().is_ok_and(|number| {
            (*min..=*max).contains(&number) && is_on_step(number, Some(*min), *step)
        }),
        Input::Colour { .. } => crate::admin::is_colour(value),
        Input::Masked { mask, .. } => nodes::fits_mask(mask, value),
        Input::Select { options, .. }
        | Input::Radio { options, .. }
        | Input::Checkboxes { options, .. } => is_option(options, value),
        Input::Email { .. } => crate::services::check_address(value).is_ok(),
        Input::Url { .. } => {
            (value.starts_with("https://") || value.starts_with("http://"))
                && !value.chars().any(|c| c.is_whitespace() || c.is_control())
        }
        Input::Date { min, max, .. } => {
            parse_date(value).is_some()
                && min.as_deref().is_none_or(|min| value >= min)
                && max.as_deref().is_none_or(|max| value <= max)
        }
        Input::Time { .. } => is_clock(value),
        Input::Datetime { .. } => is_local_time(value),
        Input::Rating { max, .. } => value
            .parse::<u8>()
            .is_ok_and(|stars| (1..=*max).contains(&stars)),
        Input::Tel { .. } => {
            value.len() <= 40
                && value.chars().any(|c| c.is_ascii_digit())
                && value
                    .chars()
                    .all(|c| c.is_ascii_digit() || " +-().#*/x".contains(c))
        }
        // What a hidden field held is the browser's word: never trust it.
        Input::Textarea { .. }
        | Input::Checkbox { .. }
        | Input::Hidden { .. }
        | Input::Password {}
        | Input::Signature {}
        | Input::Item { .. }
        | Input::Account { .. }
        | Input::File { .. }
        | Input::Repeat { .. } => true,
        // Nothing is ever sent for it.
        Input::Connection { .. } | Input::Note {} => false,
    };
    if value.len() > MAX_TEXT_LEN && !matches!(input, Input::Signature {}) {
        Some("too long")
    } else if ok {
        None
    } else {
        Some("not a value this field takes")
    }
}

fn check_values(fields: &[FormField], values: &Values, prefix: &str, errors: &mut Vec<UiError>) {
    let shown = shown_values(fields, values);
    for field in fields {
        if !field
            .show_if
            .iter()
            .all(|condition| condition.holds(&shown))
        {
            continue;
        }
        let path = format!("{prefix}{}", field.name);
        if let Input::Repeat { fields, min, max } = &field.input {
            // Numbers beyond the most that may be sent are not looked at one by one.
            let mut groups: BTreeMap<u32, Vec<(String, String)>> = BTreeMap::new();
            let mut malformed = false;
            for (key, value) in &shown {
                let Some(rest) = key
                    .strip_prefix(field.name.as_str())
                    .and_then(|rest| rest.strip_prefix('.'))
                else {
                    continue;
                };
                match rest
                    .split_once('.')
                    .and_then(|(n, name)| Some((n.parse::<u32>().ok()?, n, name)))
                    // As the form numbers them: `+1` and `01` are not another way to write 1.
                    .filter(|(number, written, _)| number.to_string() == *written)
                {
                    Some((number, _, name)) if number < *max => groups
                        .entry(number)
                        .or_default()
                        .push((name.to_owned(), value.clone())),
                    _ => malformed = true,
                }
            }
            if malformed || (groups.len() as u64) < u64::from(*min) {
                errors.push(UiError::new(path.clone(), "too many or too few entries"));
            }
            for (number, group) in &groups {
                check_values(fields, group, &format!("{path}.{number}."), errors);
            }
            continue;
        }
        let given: Vec<&str> = values_of(&shown, &field.name)
            .filter(|value| !value.is_empty())
            .collect();
        if given.is_empty() && field.required && !matches!(field.input, Input::File { .. }) {
            errors.push(UiError::new(path, "required"));
        } else if given.len() > 1 && !matches!(field.input, Input::Checkboxes { .. }) {
            errors.push(UiError::new(path, "sent more than once"));
        } else if let Some(problem) = given.iter().find_map(|value| field_problem(field, value)) {
            errors.push(UiError::new(path, problem));
        }
    }
}

impl UiError {
    fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

struct Checker<'a> {
    mount: &'a str,
    errors: Vec<UiError>,
    elements: usize,
    /// Ids of popups and bars.
    ids: BTreeSet<String>,
}

impl Checker<'_> {
    fn error(&mut self, path: &str, message: impl Into<String>) {
        self.errors.push(UiError::new(path, message));
    }

    fn count(&mut self, n: usize) {
        self.elements = self.elements.saturating_add(n);
    }

    fn text(&mut self, path: &str, text: &str) {
        if text.len() > MAX_TEXT_LEN {
            self.error(path, format!("text exceeds {MAX_TEXT_LEN} bytes"));
        }
    }

    fn href(&mut self, path: &str, href: &str) {
        if let Err(message) = check_href(href, self.mount) {
            self.error(path, message);
        }
    }

    /// An own route: what changes something.
    fn action(&mut self, path: &str, action: &Action) {
        self.count(1);
        self.text(&format!("{path}.label"), &action.label);
        self.text(
            &format!("{path}.confirm"),
            action.confirm.as_deref().unwrap_or_default(),
        );
        self.href(&format!("{path}.action"), &action.action);
    }

    /// Anywhere on this site.
    fn target(&mut self, path: &str, href: &str) {
        if let Err(message) = check_target(href, self.mount) {
            self.error(path, message);
        }
    }

    /// Anywhere on this site, or `https`.
    fn outside(&mut self, path: &str, href: &str) {
        if !href.starts_with("https://") {
            self.target(path, href);
        } else if let Err(message) = check_link(href) {
            self.error(path, message);
        }
    }

    /// [`Self::outside`], or a mail or a call.
    fn reaches(&mut self, path: &str, href: &str) {
        if !is_contact(href) {
            self.outside(path, href);
        } else if let Err(message) = check_contact(href) {
            self.error(path, message);
        }
    }

    fn row(&mut self, path: &str, links: &[RowLink]) {
        self.count(links.len());
        if !(1..=MAX_ROW_LINKS).contains(&links.len()) {
            self.error(path, format!("1 to {MAX_ROW_LINKS} links"));
        }
        for (index, link) in links.iter().enumerate() {
            let at = format!("{path}[{index}]");
            self.text(&format!("{at}.text"), &link.text);
            if link.text.trim().is_empty() {
                self.error(&format!("{at}.text"), "a link needs words");
            }
            self.reaches(&format!("{at}.href"), &link.href);
            if !link.icon.is_empty() {
                self.icon(&format!("{at}.icon"), &link.icon);
            } else if link.icon_only {
                self.error(&format!("{at}.icon"), "there is no icon to show alone");
            }
        }
    }

    fn icon(&mut self, path: &str, name: &str) {
        if icon(name).is_none() {
            self.error(path, "not an icon of the site");
        }
    }

    fn picture(&mut self, path: &str, picture: &Picture) {
        self.count(1);
        self.text(&format!("{path}.alt"), &picture.alt);
        self.text(
            &format!("{path}.caption"),
            picture.caption.as_deref().unwrap_or_default(),
        );
        if let Err(message) = check_site_path(&picture.src) {
            self.error(&format!("{path}.src"), message);
        }
    }

    fn quote(&mut self, path: &str, quote: &Quote) {
        if quote.text.is_empty() {
            self.error(&format!("{path}.text"), "a quote needs words");
        }
        self.text(&format!("{path}.text"), &quote.text);
        self.text(&format!("{path}.name"), &quote.name);
        for (field, value) in [
            ("title", &quote.title),
            ("detail", &quote.detail),
            ("source", &quote.source),
        ] {
            self.text(
                &format!("{path}.{field}"),
                value.as_deref().unwrap_or_default(),
            );
        }
        if let Some(href) = &quote.href {
            self.outside(&format!("{path}.href"), href);
        }
        self.portrait(path, quote.picture.as_ref());
        if quote.rating.is_some_and(|stars| !(1..=5).contains(&stars)) {
            self.error(&format!("{path}.rating"), "a quote has 1 to 5 stars");
        }
    }

    fn portrait(&mut self, path: &str, picture: Option<&Picture>) {
        let Some(picture) = picture else { return };
        self.picture(&format!("{path}.picture"), picture);
        if picture.caption.is_some() {
            self.error(&format!("{path}.picture"), "a portrait has no caption");
        }
    }

    fn person(&mut self, path: &str, person: &Person) {
        if person.name.trim().is_empty() {
            self.error(&format!("{path}.name"), "a person has a name");
        }
        self.text(&format!("{path}.name"), &person.name);
        self.text(&format!("{path}.role"), &person.role);
        self.text(&format!("{path}.text"), &person.text);
        if let Some(href) = &person.href {
            self.outside(&format!("{path}.href"), href);
        }
        self.portrait(path, person.picture.as_ref());
        if !person.links.is_empty() {
            self.row(&format!("{path}.links"), &person.links);
        }
    }

    fn panels(&mut self, path: &str, panels: &[Panel], depth: usize) {
        self.count(panels.len());
        if panels.is_empty() {
            self.error(path, "needs at least one entry");
        }
        for (index, panel) in panels.iter().enumerate() {
            self.text(&format!("{path}[{index}].title"), &panel.title);
            self.nodes(
                &format!("{path}[{index}].children"),
                &panel.children,
                depth + 1,
            );
        }
    }

    fn id(&mut self, path: &str, id: &str) {
        if !is_field_name(id) {
            self.error(
                path,
                "ids are a lowercase letter, then lowercase letters, digits or _",
            );
        } else if !self.ids.insert(id.to_owned()) {
            self.error(path, "duplicate id");
        }
    }

    fn frequency(&mut self, path: &str, frequency: &Frequency) {
        if let Frequency::Days { days } = frequency
            && !(1..=365).contains(days)
        {
            self.error(path, "days are 1 to 365");
        }
    }

    fn range(&mut self, path: &str, starts: &str, ends: Option<&str>) {
        let ends = ends.unwrap_or(starts);
        let same_kind = (is_time(starts) && is_time(ends))
            || (parse_date(starts).is_some() && parse_date(ends).is_some());
        if !same_kind || ends < starts {
            self.error(path, "starts and ends are two times or two dates, in order");
        }
    }

    fn nodes(&mut self, path: &str, nodes: &[UiNode], depth: usize) {
        if depth > MAX_DEPTH {
            self.error(path, format!("nesting deeper than {MAX_DEPTH} levels"));
            return;
        }
        for (index, node) in nodes.iter().enumerate() {
            // Stop walking once the budget is blown; the error is reported once at the end.
            if self.elements > MAX_ELEMENTS {
                return;
            }
            self.node(&format!("{path}[{index}]"), node, depth);
        }
    }

    fn node(&mut self, path: &str, node: &UiNode, depth: usize) {
        self.count(1);
        match node {
            UiNode::Heading { level, text } => {
                if !(1..=6).contains(level) {
                    self.error(&format!("{path}.level"), "heading level must be 1-6");
                }
                self.text(&format!("{path}.text"), text);
            }
            UiNode::Text { text } | UiNode::Notice { text, .. } => {
                self.text(&format!("{path}.text"), text);
            }
            UiNode::KeyValue { items } => {
                self.count(items.len());
                for (index, item) in items.iter().enumerate() {
                    self.text(&format!("{path}.items[{index}].key"), &item.key);
                    self.text(&format!("{path}.items[{index}].value"), &item.value);
                }
            }
            UiNode::Table {
                columns,
                rows,
                actions,
                bulk,
                ..
            } => {
                self.count(columns.len());
                if !actions.is_empty() && actions.len() != rows.len() {
                    self.error(&format!("{path}.actions"), "one list of actions per row");
                }
                for (index, actions) in actions.iter().enumerate() {
                    for (at, action) in actions.iter().enumerate() {
                        self.action(&format!("{path}.actions[{index}][{at}]"), action);
                    }
                }
                if let Some(bulk) = bulk {
                    self.count(bulk.ids.len());
                    if !is_field_name(&bulk.field) {
                        self.error(&format!("{path}.bulk.field"), "not a field name");
                    }
                    if bulk.ids.len() != rows.len() {
                        self.error(&format!("{path}.bulk.ids"), "one id per row");
                    }
                    for id in &bulk.ids {
                        self.text(&format!("{path}.bulk.ids"), id);
                    }
                    self.count(bulk.chosen.len());
                    let mut chosen = BTreeSet::new();
                    let ids: BTreeSet<&String> = bulk.ids.iter().collect();
                    if !bulk
                        .chosen
                        .iter()
                        .all(|id| ids.contains(id) && chosen.insert(id))
                    {
                        self.error(
                            &format!("{path}.bulk.chosen"),
                            "chosen rows are among the ids, each once",
                        );
                    }
                    for (at, action) in bulk.actions.iter().enumerate() {
                        let at = format!("{path}.bulk.actions[{at}]");
                        self.action(&at, action);
                        if action.more {
                            self.error(&at, "only the actions of a row can be behind \"More\"");
                        }
                    }
                }
                for (index, column) in columns.iter().enumerate() {
                    self.text(&format!("{path}.columns[{index}]"), column);
                }
                for (index, row) in rows.iter().enumerate() {
                    self.count(row.len());
                    if row.len() != columns.len() {
                        self.error(
                            &format!("{path}.rows[{index}]"),
                            format!("row has {} cells, expected {}", row.len(), columns.len()),
                        );
                    }
                    for (cell_index, cell) in row.iter().enumerate() {
                        self.text(&format!("{path}.rows[{index}][{cell_index}]"), cell);
                    }
                }
            }
            UiNode::Link { text, href } => {
                self.text(&format!("{path}.text"), text);
                self.reaches(&format!("{path}.href"), href);
            }
            UiNode::Form(form) => self.form(path, form),
            UiNode::Section { title, children } => {
                if let Some(title) = title {
                    self.text(&format!("{path}.title"), title);
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Image(picture) => self.picture(path, picture),
            UiNode::Quote(quote) => self.quote(path, quote),
            UiNode::Person(person) => self.person(path, person),
            UiNode::Gallery { images, .. } => {
                for (index, picture) in images.iter().enumerate() {
                    self.picture(&format!("{path}.images[{index}]"), picture);
                }
            }
            UiNode::RichText { text } | UiNode::Badge { text, .. } => {
                self.text(&format!("{path}.text"), text);
            }
            UiNode::Icon(shown) => {
                self.icon(&format!("{path}.icon"), &shown.icon);
                self.text(&format!("{path}.text"), &shown.text);
                self.text(&format!("{path}.label"), &shown.label);
                if !shown.text.is_empty() && !shown.label.is_empty() {
                    self.error(path, "an icon beside words needs no label");
                }
            }
            UiNode::Links(row) => {
                self.text(&format!("{path}.label"), &row.label);
                if row.label.trim().is_empty() {
                    self.error(&format!("{path}.label"), "say what the links are");
                }
                self.row(&format!("{path}.links"), &row.links);
            }
            UiNode::Button { text, href, .. } => {
                self.text(&format!("{path}.text"), text);
                let at = format!("{path}.href");
                if is_contact(href) {
                    self.reaches(&at, href);
                } else {
                    self.target(&at, href);
                }
            }
            UiNode::Rating { value, max, .. } => {
                if !(1..=10).contains(max) || !(0.0..=f64::from(*max)).contains(value) {
                    self.error(path, "a rating is 0 to its maximum, which is at most 10");
                }
            }
            UiNode::Progress { label, value, max } => {
                self.text(&format!("{path}.label"), label);
                if !max.is_finite() || *max <= 0.0 || !(0.0..=*max).contains(value) {
                    self.error(path, "progress is 0 to its maximum");
                }
            }
            UiNode::Chart {
                kind,
                title,
                labels,
                series,
            } => {
                self.text(&format!("{path}.title"), title);
                self.count(labels.len());
                for label in labels {
                    self.text(&format!("{path}.labels"), label);
                }
                if labels.is_empty()
                    || series.is_empty()
                    || (*kind == ChartKind::Share && series.len() != 1)
                {
                    self.error(
                        path,
                        "a chart needs labels and a series (a share, just one)",
                    );
                }
                for (index, series) in series.iter().enumerate() {
                    let at = format!("{path}.series[{index}]");
                    self.count(series.values.len());
                    self.text(&format!("{at}.name"), &series.name);
                    if series.values.len() != labels.len() {
                        self.error(&at, "one value per label");
                    }
                    if series.values.iter().any(|value| {
                        !value.is_finite() || (*kind == ChartKind::Share && *value < 0.0)
                    }) {
                        self.error(&at, "a value cannot be drawn");
                    }
                }
            }
            UiNode::List {
                items,
                ordered,
                style,
                label,
            } => {
                self.count(items.len());
                self.text(&format!("{path}.label"), label);
                let row = *style == ListStyle::Row;
                if row && (*ordered || items.iter().any(|item| item.href.is_none())) {
                    self.error(path, "a row is a list of links without an order");
                }
                if row == label.trim().is_empty() {
                    self.error(&format!("{path}.label"), "a row has a label, no other list");
                }
                let current: Vec<_> = items.iter().filter(|item| item.current).collect();
                if current.len() > 1 || current.iter().any(|item| item.href.is_none()) {
                    self.error(path, "at most one item is current, and it is a link");
                }
                for (index, item) in items.iter().enumerate() {
                    self.text(&format!("{path}.items[{index}].text"), &item.text);
                    if let Some(href) = &item.href {
                        self.target(&format!("{path}.items[{index}].href"), href);
                    }
                }
            }
            UiNode::Columns { columns } => {
                if !(2..=4).contains(&columns.len()) {
                    self.error(path, "2 to 4 columns");
                }
                for (index, children) in columns.iter().enumerate() {
                    self.nodes(&format!("{path}.columns[{index}]"), children, depth + 1);
                }
            }
            UiNode::Tabs { tabs } => self.panels(&format!("{path}.tabs"), tabs, depth),
            UiNode::Accordion { items } => self.panels(&format!("{path}.items"), items, depth),
            UiNode::Steps { steps } => self.panels(&format!("{path}.steps"), steps, depth),
            UiNode::Calendar { from, entries } => {
                self.count(entries.len());
                if parse_date(from).is_none() {
                    self.error(&format!("{path}.from"), "not a date");
                }
                for (index, entry) in entries.iter().enumerate() {
                    let at = format!("{path}.entries[{index}]");
                    self.text(&format!("{at}.title"), &entry.title);
                    self.range(&at, &entry.starts, entry.ends.as_deref());
                    if let Some(href) = &entry.href {
                        self.target(&format!("{at}.href"), href);
                    }
                }
            }
            UiNode::MapLink {
                text,
                address,
                href,
            } => {
                self.text(&format!("{path}.text"), text);
                self.text(&format!("{path}.address"), address);
                self.outside(&format!("{path}.href"), href);
            }
            UiNode::Empty { title, text, link } => {
                self.text(&format!("{path}.title"), title);
                self.text(&format!("{path}.text"), text);
                if let Some(link) = link {
                    self.text(&format!("{path}.link.text"), &link.text);
                    self.target(&format!("{path}.link.href"), &link.href);
                }
            }
            UiNode::Pagination {
                page,
                pages,
                previous,
                next,
            } => {
                if *page == 0 || pages.is_some_and(|pages| pages < *page) {
                    self.error(path, "pages count from 1 to the last");
                }
                for (name, href) in [("previous", previous), ("next", next)] {
                    if let Some(href) = href {
                        self.target(&format!("{path}.{name}"), href);
                    }
                }
            }
            UiNode::Video {
                title,
                src,
                poster,
                captions,
            } => {
                self.count(captions.len());
                if captions.len() > MAX_CAPTIONS {
                    self.error(
                        &format!("{path}.captions"),
                        format!("at most {MAX_CAPTIONS}"),
                    );
                }
                for (index, each) in captions.iter().enumerate() {
                    let at = format!("{path}.captions[{index}]");
                    self.text(&format!("{at}.label"), &each.label);
                    let language = (2..=35).contains(&each.language.len())
                        && each
                            .language
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
                    if !language || each.label.trim().is_empty() {
                        self.error(&at, "captions have a language and a label");
                    }
                    if let Err(message) = check_site_path(&each.src) {
                        self.error(&format!("{at}.src"), message);
                    }
                }
                self.text(&format!("{path}.title"), title);
                self.outside(&format!("{path}.src"), src);
                if let Some(poster) = poster
                    && let Err(message) = check_site_path(poster)
                {
                    self.error(&format!("{path}.poster"), message);
                }
            }
            UiNode::Countdown { until, after } => {
                self.text(&format!("{path}.after"), after);
                if !is_time(until) {
                    self.error(&format!("{path}.until"), "not a time");
                }
            }
            UiNode::Copy { label, text } => {
                self.text(&format!("{path}.label"), label);
                self.text(&format!("{path}.text"), text);
            }
            UiNode::Popup {
                id,
                title,
                trigger,
                frequency,
                children,
            } => {
                self.id(&format!("{path}.id"), id);
                self.text(&format!("{path}.title"), title);
                self.frequency(&format!("{path}.frequency"), frequency);
                let usable = match trigger {
                    Trigger::Delay { seconds } => *seconds <= 3_600,
                    Trigger::Scroll { percent } => *percent <= 100,
                    Trigger::Exit {} => true,
                    Trigger::Click { text } => {
                        self.text(&format!("{path}.trigger.text"), text);
                        !text.trim().is_empty()
                    }
                };
                if !usable {
                    self.error(&format!("{path}.trigger"), "out of range");
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Bar {
                id,
                frequency,
                children,
                ..
            } => {
                self.id(&format!("{path}.id"), id);
                self.frequency(&format!("{path}.frequency"), frequency);
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Region {
                id,
                children,
                refresh,
            } => {
                self.id(&format!("{path}.id"), id);
                if let Some(refresh) = refresh {
                    self.href(&format!("{path}.refresh.href"), &refresh.href);
                    if !(MIN_REFRESH_SECONDS..=3_600).contains(&refresh.seconds) {
                        self.error(
                            &format!("{path}.refresh.seconds"),
                            format!("{MIN_REFRESH_SECONDS} to 3600 seconds"),
                        );
                    }
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Thread(thread) => self.thread(path, thread, depth),
            UiNode::Slides(slides) => self.slides(path, slides, depth),
            UiNode::Pdf(pdf) => self.pdf(path, pdf),
            UiNode::Audio(audio) => self.audio(path, audio),
            UiNode::Compare(compare) => self.compare(path, compare),
            UiNode::Map(map) => self.map(path, map),
            UiNode::Floating(floating) => self.floating(path, floating, depth),
            UiNode::Schedule(schedule) => self.schedule(path, schedule),
            UiNode::Grid(grid) => self.grid(path, grid),
            UiNode::Pictures(pictures) => self.pictures(path, pictures),
            UiNode::Answer { children, .. } => {
                if children.is_empty() {
                    self.error(&format!("{path}.children"), "an answer says something");
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Updates { region, children } => {
                // The region may be on the page around this document.
                if !is_field_name(region) {
                    self.error(&format!("{path}.region"), "not the id of a region");
                }
                self.nodes(&format!("{path}.children"), children, depth + 1);
            }
            UiNode::Piece {
                package,
                piece,
                settings,
            } => {
                self.count(settings.len());
                if !is_field_name(package) || !is_field_name(piece) {
                    self.error(path, "a slot names a package and one of its pieces");
                }
                for (key, value) in settings {
                    self.text(&format!("{path}.settings.{key}"), &value.to_string());
                }
            }
        }
    }

    fn form(&mut self, path: &str, form: &Form) {
        self.href(&format!("{path}.action"), &form.action);
        self.text(&format!("{path}.submit_label"), &form.submit_label);
        let names = self.fields(path, &form.fields, false);
        self.compact(path, form);
        if !form.steps.is_empty() {
            let mut placed = BTreeSet::new();
            for (index, step) in form.steps.iter().enumerate() {
                self.count(1 + step.fields.len());
                self.text(&format!("{path}.steps[{index}].title"), &step.title);
                for field in &step.fields {
                    if !names.contains(field.as_str()) || !placed.insert(field.as_str()) {
                        self.error(
                            &format!("{path}.steps[{index}]"),
                            "a step names fields of the form, each once",
                        );
                    }
                }
            }
            if placed.len() != names.len() {
                self.error(&format!("{path}.steps"), "every field is in a step");
            }
        }
        for (index, total) in form.totals.iter().enumerate() {
            let at = format!("{path}.totals[{index}]");
            self.count(1 + total.terms.len());
            self.text(&format!("{at}.label"), &total.label);
            if total.currency.len() != 3 || !total.currency.bytes().all(|b| b.is_ascii_uppercase())
            {
                self.error(&format!("{at}.currency"), "not a currency code");
            }
            for term in &total.terms {
                self.count(term.prices.len());
                let priced = form.fields.iter().any(|field| {
                    field.name == term.field
                        && match &field.input {
                            Input::Number { .. } | Input::Rating { .. } => term.prices.is_empty(),
                            Input::Select { options, .. }
                            | Input::Radio { options, .. }
                            | Input::Checkboxes { options, .. } => {
                                !term.prices.is_empty()
                                    && options
                                        .iter()
                                        .all(|option| term.prices.contains_key(&option.value))
                            }
                            _ => false,
                        }
                });
                if !priced {
                    self.error(
                        &format!("{at}.terms"),
                        "a term is a number of the form, or a choice with a price for each option",
                    );
                }
            }
        }
    }

    /// What is drawn is always asked for in sight, and in one way.
    fn layout(&mut self, path: &str, field: &FormField) {
        let choice = matches!(
            field.input,
            Input::Radio { .. } | Input::Checkboxes { .. } | Input::Rating { .. }
        );
        let options = choice || matches!(field.input, Input::Select { .. });
        if field.layout.arrange != Arrange::default()
            && (!choice || matches!(field.input, Input::Rating { .. }))
        {
            self.error(
                &format!("{path}.layout.arrange"),
                "only the options of radio and checkboxes are laid out",
            );
        }
        let said = !field.placeholder.trim().is_empty() || !field.description.trim().is_empty();
        if field.layout.label_hidden
            && (field.label.trim().is_empty()
                || matches!(field.input, Input::Checkbox { .. })
                || (!options && !said))
        {
            self.error(
                &format!("{path}.layout.label_hidden"),
                "a hidden label is still read out, and a placeholder or a description says in sight what goes in",
            );
        }
    }

    /// What only some inputs take.
    fn extras(&mut self, path: &str, field: &FormField) {
        let usable = |step: f64| {
            let Input::Number { value, min, max } = &field.input else {
                return false;
            };
            let on_step = |value: &f64| is_on_step(*value, *min, step);
            step.is_finite()
                && step > 0.0
                && value.iter().all(on_step)
                && min.zip(*max).is_none_or(|(min, max)| step <= max - min)
        };
        if field.step.is_some_and(|step| !usable(step)) {
            self.error(
                &format!("{path}.step"),
                "a number has steps above 0 between its limits, and its value stands on one",
            );
        }
        if field.readonly {
            match field.drawn_value() {
                None => self.error(
                    &format!("{path}.readonly"),
                    "only an input that is typed in can be shown without being changed",
                ),
                Some(value) if value.is_empty() && field.required => self.error(
                    &format!("{path}.readonly"),
                    "nobody can fill in a required field that cannot be changed",
                ),
                Some(value) if !value.is_empty() && field_problem(field, &value).is_some() => {
                    self.error(
                        &format!("{path}.readonly"),
                        "its value is not one the field takes, and nobody can change it",
                    );
                }
                Some(_) => {}
            }
        }
        if field.searchable && !matches!(field.input, Input::Select { .. }) {
            self.error(
                &format!("{path}.searchable"),
                "only the options of a select are searched",
            );
        }
        if field.count && !matches!(field.input, Input::Text { .. } | Input::Textarea { .. }) {
            self.error(&format!("{path}.count"), "only what is written is counted");
        }
        if field.suggest && (field.readonly || !matches!(field.input, Input::Email { .. })) {
            self.error(
                &format!("{path}.suggest"),
                "only an address that is typed in is looked at",
            );
        }
        self.marks(path, field);
        self.links(path, field);
        if matches!(field.input, Input::Note {})
            && (field.required || field.description.trim().is_empty())
        {
            self.error(path, "a note has a text and asks for nothing");
        }
    }

    fn marks(&mut self, path: &str, field: &FormField) {
        self.count(field.marks.len());
        let options = match &field.input {
            Input::Radio { options, .. } | Input::Checkboxes { options, .. } => options.as_slice(),
            _ => &[],
        };
        for (value, mark) in &field.marks {
            let at = format!("{path}.marks");
            if !is_option(options, value) {
                self.error(&at, "beside an option of radio or checkboxes");
            }
            if mark.picture.is_empty() == mark.icon.is_empty() {
                self.error(&at, "a picture or an icon");
            }
            if !mark.picture.is_empty()
                && let Err(message) = check_site_path(&mark.picture)
            {
                self.error(&at, message);
            }
            if !mark.icon.is_empty() {
                self.icon(&at, &mark.icon);
            }
        }
    }

    fn links(&mut self, path: &str, field: &FormField) {
        self.count(field.links.len());
        if field.links.len() > MAX_FIELD_LINKS {
            self.error(
                &format!("{path}.links"),
                format!("at most {MAX_FIELD_LINKS}"),
            );
        }
        for (index, link) in field.links.iter().enumerate() {
            let at = format!("{path}.links[{index}]");
            let stands = |words: &str| !link.text.trim().is_empty() && words.contains(&link.text);
            let in_label = matches!(field.input, Input::Checkbox { .. }) && stands(&field.label);
            if !in_label && !stands(&field.description) {
                self.error(
                    &format!("{at}.text"),
                    "words of the description, or of the label of a checkbox",
                );
            }
            self.outside(&format!("{at}.href"), &link.href);
        }
    }

    fn compact(&mut self, path: &str, form: &Form) {
        let plain = |field: &FormField| field.layout.width == Width::default();
        if form.compact && (form.look.is_some() || !form.fields.iter().all(plain)) {
            self.error(
                &format!("{path}.compact"),
                "a compact form is one row, without widths and a look",
            );
        }
        if form.compact
            && (form.method != FormMethod::Get || !form.steps.is_empty() || !form.totals.is_empty())
        {
            self.error(
                &format!("{path}.compact"),
                "a compact form is a GET form without steps and totals",
            );
        }
        if form.method == FormMethod::Get {
            for (index, field) in form.fields.iter().enumerate() {
                let within = match &field.input {
                    Input::Repeat { fields, .. } => fields.as_slice(),
                    _ => &[],
                };
                if field.readonly || within.iter().any(|field| field.readonly) {
                    self.error(
                        &format!("{path}.fields[{index}].readonly"),
                        "what a GET form sends is in the address, where anybody changes it: show the value as text",
                    );
                }
            }
        }
        let Some(after) = form.more_after else {
            return;
        };
        let behind = form
            .fields
            .iter()
            .filter(|field| !matches!(field.input, Input::Hidden { .. }))
            .skip(after as usize);
        if !form.compact || after == 0 || behind.into_iter().any(|field| field.required) {
            self.error(
                &format!("{path}.more_after"),
                "only a compact form has fields behind \"More filters\", after the first, and none of them required",
            );
        }
    }

    /// Check the fields of a form, or of a repeated group in one; returns their names.
    fn fields<'f>(
        &mut self,
        path: &str,
        fields: &'f [FormField],
        nested: bool,
    ) -> BTreeSet<&'f str> {
        self.count(fields.len());
        let mut names = BTreeSet::new();
        for (index, field) in fields.iter().enumerate() {
            let field_path = format!("{path}.fields[{index}]");
            for condition in &field.show_if {
                self.count(1);
                self.text(&format!("{field_path}.show_if"), &condition.value);
                let bare = matches!(condition.is, Is::Filled | Is::Empty);
                if !names.contains(condition.field.as_str())
                    || (bare && !condition.value.is_empty())
                {
                    self.error(
                        &format!("{field_path}.show_if"),
                        "a condition is about a field before this one",
                    );
                }
            }
            if !is_field_name(&field.name) {
                self.error(
                    &format!("{field_path}.name"),
                    "field names are a lowercase letter, then lowercase letters, digits or _",
                );
            } else if !names.insert(field.name.as_str()) {
                self.error(&format!("{field_path}.name"), "duplicate field name");
            }
            self.text(&format!("{field_path}.label"), &field.label);
            self.text(&format!("{field_path}.description"), &field.description);
            self.text(&format!("{field_path}.placeholder"), &field.placeholder);
            self.layout(&field_path, field);
            self.extras(&field_path, field);
            self.input(&field_path, &field.input, nested);
        }
        names
    }

    fn options(&mut self, path: &str, options: &[SelectOption], chosen: &[&String]) {
        self.count(options.len());
        if options.is_empty() {
            self.error(&format!("{path}.options"), "select needs options");
        }
        for option in options {
            self.text(&format!("{path}.options"), &option.value);
            self.text(&format!("{path}.options"), &option.label);
        }
        if chosen.iter().any(|value| !is_option(options, value)) {
            self.error(&format!("{path}.value"), "value is not an option");
        }
    }

    fn input(&mut self, path: &str, input: &Input, nested: bool) {
        let value_path = format!("{path}.value");
        match input {
            Input::Text { value, .. }
            | Input::Textarea { value }
            | Input::Email { value }
            | Input::Url { value }
            | Input::Tel { value }
            | Input::Hidden { value } => self.text(&value_path, value),
            Input::Number { .. }
            | Input::Checkbox { .. }
            | Input::Password {}
            | Input::Note {}
            | Input::Signature {} => {}
            Input::Select { options, value } | Input::Radio { options, value } => {
                self.options(path, options, &value.iter().collect::<Vec<_>>());
            }
            Input::Checkboxes { options, values } => {
                self.options(path, options, &values.iter().collect::<Vec<_>>());
            }
            Input::Date { value, min, max } => {
                let dates = [
                    value.as_str(),
                    min.as_deref().unwrap_or_default(),
                    max.as_deref().unwrap_or_default(),
                ];
                if dates
                    .iter()
                    .any(|date| !date.is_empty() && parse_date(date).is_none())
                {
                    self.error(&value_path, "not a date");
                }
            }
            Input::Time { value } => {
                if !value.is_empty() && !is_clock(value) {
                    self.error(&value_path, "not a time of day");
                }
            }
            Input::Datetime { value } => {
                if !value.is_empty() && !is_local_time(value) {
                    self.error(&value_path, "not a date and time");
                }
            }
            Input::File {
                accept,
                max_bytes,
                max_files,
            } => {
                self.count(accept.len());
                let extension = |text: &String| {
                    (1..=10).contains(&text.len())
                        && text
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                };
                if accept.is_empty() || !accept.iter().all(extension) {
                    self.error(&format!("{path}.accept"), "list the extensions accepted");
                }
                if !(1..=MAX_UPLOAD_BYTES).contains(max_bytes) || !(1..=20).contains(max_files) {
                    self.error(path, "a file input takes 1 to 20 files of a bounded size");
                }
            }
            Input::Rating { max, value } => {
                if !(1..=10).contains(max)
                    || value.is_some_and(|value| !(1..=*max).contains(&value))
                {
                    self.error(path, "a rating is 1 to its maximum, which is at most 10");
                }
            }
            Input::Item { entity_type, value } => {
                if !is_field_name(entity_type) {
                    self.error(&format!("{path}.entity_type"), "not an entity type");
                }
                self.text(&value_path, value.as_deref().unwrap_or_default());
            }
            Input::Range {
                min,
                max,
                step,
                value,
            } => {
                let usable = min.is_finite()
                    && max.is_finite()
                    && min < max
                    && *step > 0.0
                    && *step <= max - min
                    && value.is_none_or(|value| (*min..=*max).contains(&value));
                if !usable {
                    self.error(path, "a range has a minimum, a maximum above it and a step");
                }
            }
            Input::Colour { value } => {
                if !value.is_empty() && !crate::admin::is_colour(value) {
                    self.error(&value_path, "not a colour");
                }
            }
            Input::Masked { mask, value } => {
                if !nodes::is_mask(mask) {
                    self.error(&format!("{path}.mask"), "not a mask");
                } else if !value.is_empty() && !nodes::fits_mask(mask, value) {
                    self.error(&value_path, "does not fit the mask");
                }
            }
            Input::Connection { connection } => {
                if !is_field_name(connection) {
                    self.error(&format!("{path}.connection"), "not a connection");
                }
            }
            Input::Account { value } => {
                self.text(&value_path, value.as_deref().unwrap_or_default());
            }
            Input::Repeat { fields, min, max } => {
                if nested {
                    self.error(path, "a repeated group cannot hold another");
                    return;
                }
                if fields.is_empty() || !(1..=MAX_REPEAT).contains(max) || min > max {
                    self.error(
                        path,
                        "a repeated group has fields and a bounded number of entries",
                    );
                }
                self.fields(path, fields, true);
            }
        }
    }
}

fn is_field_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether `href` is a path on this site: `/`, then letters, digits and `/._~-%?=&`, with no
/// `.` or `..` segment (written plainly or percent-encoded), no `//` and no fragment.
pub fn check_site_path(href: &str) -> Result<(), String> {
    if href.len() > MAX_LINK_LEN {
        return Err(format!("link exceeds {MAX_LINK_LEN} bytes"));
    }
    if !href.starts_with('/') || href.starts_with("//") {
        return Err("not a path on this site".into());
    }
    if !href.chars().all(is_link_char) {
        return Err("link contains a character it may not".into());
    }
    let path = href.split('?').next().unwrap_or_default().to_lowercase();
    let dots = |segment: &str| {
        let plain = segment.replace("%2e", ".");
        plain == "." || plain == ".."
    };
    if path.split('/').any(dots) || path.contains("%2f") || path.contains("%5c") {
        return Err("link path leaves its place".into());
    }
    Ok(())
}

fn is_link_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "/._~-%?=&".contains(c)
}

/// Whether `host` is a DNS name with a dot in it, and no way to write an address.
fn is_public_name(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && host.len() <= 253
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|label| label.bytes().any(|b| b.is_ascii_alphabetic()))
        && !labels.last().is_some_and(|label| label.starts_with("0x"))
}

/// Whether `href` opens a mail or a call: to be checked with [`check_contact`].
pub fn is_contact(href: &str) -> bool {
    href.starts_with("mailto:") || href.starts_with("tel:")
}

/// Whether `href` is one of:
///
/// * `tel:`, an optional `+`, then 2 to 15 digits, which single `-` may part;
/// * `mailto:` and one address (letters, digits and `._+-` before the `@`, a DNS name after it),
///   then at most a `subject` and a `body`, percent-encoded. The address may be missing where
///   there is one of these: the reader chooses whom to write to. Nothing else can be set: no
///   further recipients, no copies, no attachment.
pub fn check_contact(href: &str) -> Result<(), String> {
    if href.len() > MAX_HREF_LEN {
        return Err(format!("link exceeds {MAX_HREF_LEN} bytes"));
    }
    if let Some(number) = href.strip_prefix("tel:") {
        let number = number.strip_prefix('+').unwrap_or(number);
        let parts = || number.split('-');
        let digits: usize = parts().map(str::len).sum();
        let whole =
            parts().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
        return if whole && (2..=15).contains(&digits) {
            Ok(())
        } else {
            Err("not a telephone number: digits, with a + before and - between".into())
        };
    }
    let Some(rest) = href.strip_prefix("mailto:") else {
        return Err("not a mailto: or tel: address".into());
    };
    let (address, query) = match rest.split_once('?') {
        Some((address, query)) => (address, Some(query)),
        None => (rest, None),
    };
    if !(address.is_empty() && query.is_some()) && !is_mail_address(address) {
        return Err("not one mail address".into());
    }
    let mut seen = BTreeSet::new();
    for pair in query.into_iter().flat_map(|query| query.split('&')) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if !matches!(name, "subject" | "body") || !seen.insert(name) {
            return Err("a mail link sets a subject and a body, each once".into());
        }
        let Some(text) = decoded(value) else {
            return Err(format!("the {name} is not percent-encoded text"));
        };
        // Lines in the body only: one in a header would begin another header.
        let breaks = |c: char| name == "body" && matches!(c, '\r' | '\n');
        if text.is_empty() || text.chars().any(|c| c.is_control() && !breaks(c)) {
            return Err(format!("the {name} is empty or holds what it may not"));
        }
    }
    Ok(())
}

fn is_mail_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    let word = |b: u8| b.is_ascii_alphanumeric() || b"_+-".contains(&b);
    (1..=64).contains(&local.len())
        && local
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(word))
        && is_public_name(domain)
}

/// What the percent-encoded `value` says, if it is written in unreserved characters and `%XX`.
fn decoded(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        match byte {
            b'%' => {
                let digit = |b: u8| char::from(b).to_digit(16);
                let (high, low) = (digit(bytes.next()?)?, digit(bytes.next()?)?);
                out.push(u8::try_from(high * 16 + low).ok()?);
            }
            b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => out.push(b),
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

/// `value` percent-encoded, as [`check_contact`] and links that share a page want it.
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `href` is a path on this site ([`check_site_path`]) or an `https://` address: a
/// DNS name (no address literal, user or port), then the same characters and `:`.
pub fn check_link(href: &str) -> Result<(), String> {
    let Some(rest) = href.strip_prefix("https://") else {
        return check_site_path(href);
    };
    if href.len() > MAX_LINK_LEN {
        return Err(format!("link exceeds {MAX_LINK_LEN} bytes"));
    }
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let named = is_public_name(&rest[..end]);
    if !named {
        return Err("link does not name a public host".into());
    }
    if !rest[end..].chars().all(|c| is_link_char(c) || c == ':') {
        return Err("link contains a character it may not".into());
    }
    Ok(())
}

/// Whether `href` stays on this site: inside the mount ([`check_href`]) or at a path
/// elsewhere ([`check_site_path`]).
pub fn check_target(href: &str, mount: &str) -> Result<(), String> {
    if href.starts_with('/') && !href.starts_with(mount) {
        check_site_path(href)
    } else {
        check_href(href, mount)
    }
}

/// Whether `href` stays inside the plugin mounted at `mount` (which ends with `/`).
///
/// Accepted: a relative reference such as `items/42?page=2` or `?page=2`, or an absolute
/// path starting with `mount`. Rejected: schemes (`javascript:`), protocol-relative `//`,
/// absolute paths elsewhere, `.`/`..` segments, percent-encoding in the path, backslashes,
/// whitespace and control characters.
pub fn check_href(href: &str, mount: &str) -> Result<(), String> {
    if href.len() > MAX_HREF_LEN {
        return Err(format!("link exceeds {MAX_HREF_LEN} bytes"));
    }
    if href
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("link contains whitespace, control characters or backslashes".into());
    }
    let path_end = href.find(['?', '#']).unwrap_or(href.len());
    let path = &href[..path_end];
    let relative = match path.strip_prefix(mount) {
        Some(rest) => rest,
        None if path.starts_with('/') => {
            return Err(format!("link must stay inside the plugin mount `{mount}`"));
        }
        None => path,
    };
    if relative.is_empty() {
        return Ok(());
    }
    let trimmed = relative.strip_suffix('/').unwrap_or(relative);
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err("link path has an empty, `.` or `..` segment".into());
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        {
            return Err("link path may only contain letters, digits, `-`, `_`, `.` and `~`".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNT: &str = "/plugins/hello/";

    fn sample() -> UiDocument {
        UiDocument::new("Hello")
            .push(UiNode::heading(1, "Greetings"))
            .push(UiNode::text("plain <b>text</b>"))
            .push(UiNode::key_value([("visits", "3")]))
            .push(UiNode::table(
                vec!["a".into(), "b".into()],
                vec![vec!["1".into(), "2".into()]],
            ))
            .push(UiNode::notice(NoticeLevel::Info, "fyi"))
            .push(UiNode::link("More", "items/42?page=2"))
            .push(UiNode::Form(
                Form::new("greet", "Save")
                    .field(
                        "name",
                        "Name",
                        Input::Text {
                            value: String::new(),
                            max_length: Some(40),
                        },
                    )
                    .field(
                        "color",
                        "Color",
                        Input::Select {
                            options: vec![SelectOption {
                                value: "red".into(),
                                label: "Red".into(),
                            }],
                            value: Some("red".into()),
                        },
                    ),
            ))
            .push(UiNode::section(
                Some("More".into()),
                vec![UiNode::text("x")],
            ))
    }

    #[test]
    fn a_bar_takes_one_of_three_tones_and_no_other() {
        use serde_json::json;
        let bar = |tone: &str| {
            serde_json::from_value::<UiNode>(
                json!({"type": "bar", "id": "b", "tone": tone, "children": []}),
            )
        };
        for (word, tone) in [
            ("accent", BarTone::Accent),
            ("surface", BarTone::Surface),
            ("plain", BarTone::Plain),
        ] {
            assert!(matches!(bar(word), Ok(UiNode::Bar { tone: read, .. }) if read == tone));
        }
        let unsaid =
            serde_json::from_value::<UiNode>(json!({"type": "bar", "id": "b", "children": []}));
        assert!(matches!(
            unsaid,
            Ok(UiNode::Bar {
                tone: BarTone::Accent,
                ..
            })
        ));
        for word in ["red", "#ff0000", "Accent", ""] {
            assert!(bar(word).is_err(), "{word}");
        }
    }

    #[test]
    fn valid_document_round_trips() {
        let document = sample();
        document.validate(MOUNT).expect("valid");
        let bytes = serde_json::to_vec(&document).expect("serializes");
        assert_eq!(UiDocument::parse(&bytes, MOUNT).expect("parses"), document);
    }

    #[test]
    fn accepts_links_inside_the_mount() {
        for href in [
            "",
            "?page=2",
            "#top",
            "items",
            "items/42/",
            "a.b/c~d_e-f",
            "/plugins/hello/",
            "/plugins/hello/items/1?x=%2F",
        ] {
            assert!(
                check_href(href, MOUNT).is_ok(),
                "{href:?} should be accepted"
            );
        }
    }

    #[test]
    fn rejects_links_escaping_the_mount() {
        let long = "a".repeat(MAX_HREF_LEN + 1);
        for href in [
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "https://evil.example/",
            "//evil.example/x",
            "/admin/people",
            "/plugins/other/",
            "/plugins/hello",
            "../other",
            "items/../../admin",
            "./items",
            "items//x",
            "%2e%2e/admin",
            "items\\..\\admin",
            "items x",
            "items\n",
            "data:text/html,x",
            &long,
        ] {
            assert!(
                check_href(href, MOUNT).is_err(),
                "{href:?} should be rejected"
            );
        }
    }

    #[test]
    fn reports_structural_problems() {
        let mut document = sample();
        document.version = 2;
        document.body.push(UiNode::heading(7, "x"));
        document.body.push(UiNode::table(
            vec!["a".into()],
            vec![vec!["1".into(), "2".into()]],
        ));
        document.body.push(UiNode::Form(
            Form::new("/admin", "Go")
                .field("Bad Name", "x", Input::Checkbox { checked: false })
                .field("ok", "x", Input::Checkbox { checked: false })
                .field("ok", "x", Input::Checkbox { checked: false })
                .field(
                    "sel",
                    "x",
                    Input::Select {
                        options: Vec::new(),
                        value: Some("nope".into()),
                    },
                ),
        ));
        document
            .body
            .push(UiNode::text("x".repeat(MAX_TEXT_LEN + 1)));
        let errors = document.validate(MOUNT).expect_err("invalid");
        let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
        for expected in [
            "version",
            "body[8].level",
            "body[9].rows[0]",
            "body[10].action",
            "body[10].fields[0].name",
            "body[10].fields[2].name",
            "body[10].fields[3].options",
            "body[10].fields[3].value",
            "body[11].text",
        ] {
            assert!(paths.contains(&expected), "missing {expected} in {paths:?}");
        }
    }

    #[test]
    fn enforces_depth_and_element_budget() {
        let mut node = UiNode::text("leaf");
        for _ in 0..MAX_DEPTH {
            node = UiNode::section(None, vec![node]);
        }
        let deep = UiDocument::new("deep").push(node);
        assert!(deep.validate(MOUNT).is_err());

        let mut shallow = UiNode::text("leaf");
        for _ in 0..MAX_DEPTH - 1 {
            shallow = UiNode::section(None, vec![shallow]);
        }
        UiDocument::new("ok")
            .push(shallow)
            .validate(MOUNT)
            .expect("depth at the limit is fine");

        let wide = UiDocument {
            body: vec![UiNode::text("x"); MAX_ELEMENTS + 1],
            ..UiDocument::new("wide")
        };
        assert!(wide.validate(MOUNT).is_err());
    }

    #[test]
    fn parse_rejects_oversize_unknown_fields_and_malformed_json() {
        let big = vec![b' '; MAX_DOCUMENT_BYTES + 1];
        assert!(UiDocument::parse(&big, MOUNT).is_err());
        assert!(UiDocument::parse(b"{", MOUNT).is_err());
        let unknown = br#"{"version":1,"title":"x","body":[],"script":"alert(1)"}"#;
        assert!(UiDocument::parse(unknown, MOUNT).is_err());
        let unknown_node =
            br#"{"version":1,"title":"x","body":[{"type":"html","html":"<script>"}]}"#;
        assert!(UiDocument::parse(unknown_node, MOUNT).is_err());
        let extra_field =
            br#"{"version":1,"title":"x","body":[{"type":"text","text":"a","html":"b"}]}"#;
        assert!(UiDocument::parse(extra_field, MOUNT).is_err());
    }

    /// What is checked of a node written as JSON, as a package in any language sends it.
    fn errors_in(node: serde_json::Value) -> Vec<String> {
        errors_of(serde_json::from_value(node).expect("a node"))
    }

    #[test]
    fn slides_pictures_and_what_floats_have_closed_choices() {
        use serde_json::json;
        let picture = json!({ "src": "/a", "alt": "A" });
        let slides = |more: serde_json::Value| {
            let mut node =
                json!({ "type": "slides", "label": "Views", "slides": [{ "picture": picture }] });
            node.as_object_mut()
                .expect("an object")
                .extend(more.as_object().expect("an object").clone());
            node
        };
        let pictures = |more: serde_json::Value| {
            let mut node = json!({ "type": "pictures", "layout": "grid", "pictures": [picture] });
            node.as_object_mut()
                .expect("an object")
                .extend(more.as_object().expect("an object").clone());
            node
        };
        let words = json!([{ "type": "text", "text": "Until six." }]);
        for good in [
            slides(json!({ "across": 6, "stops": true, "words_below": true })),
            slides(json!({ "slides": [{ "picture": picture, "seconds": 2 }] })),
            pictures(
                json!({ "columns": 8, "shape": "own", "caption_place": "over", "links": ["/about"] }),
            ),
            json!({ "type": "compare", "label": "Change", "before": picture, "after": picture, "start": 100, "upright": true }),
            json!({ "type": "floating", "corner": "top_left", "children": words }),
            json!({ "type": "floating", "corner": "top_left", "children": words, "distance": "far", "screens": "phones", "button": { "text": "Ask us", "icon": "chat", "round": true } }),
            json!({ "type": "floating", "corner": "top_left", "button": { "text": "Ask us", "href": "/ask" } }),
        ] {
            assert_eq!(errors_in(good.clone()), Vec::<String>::new(), "{good}");
        }
        for (bad, at) in [
            (slides(json!({ "across": 7 })), "across"),
            (
                slides(json!({ "slides": [{ "picture": picture, "seconds": 1 }] })),
                "seconds",
            ),
            (pictures(json!({ "columns": 0 })), "columns"),
            (pictures(json!({ "links": ["/a", "/b"] })), "links"),
            (pictures(json!({ "links": ["javascript:x"] })), "links[0]"),
            (
                json!({ "type": "compare", "label": "Change", "before": picture, "after": picture, "start": 101 }),
                "start",
            ),
            (
                json!({ "type": "floating", "corner": "top_left" }),
                "1 to 4",
            ),
            (
                json!({ "type": "floating", "corner": "top_left", "children": words, "button": { "text": "Ask", "href": "/ask" } }),
                "opens no window",
            ),
            (
                json!({ "type": "floating", "corner": "top_left", "children": words, "button": { "text": " " } }),
                "button.text",
            ),
            (
                json!({ "type": "floating", "corner": "top_left", "children": words, "button": { "text": "Ask", "round": true } }),
                "button.icon",
            ),
            (
                json!({ "type": "floating", "corner": "top_left", "children": words, "button": { "text": "Ask", "icon": "<svg>" } }),
                "button.icon",
            ),
            (
                json!({ "type": "floating", "corner": "top_left", "button": { "text": "Ask", "href": "javascript:x" } }),
                "button.href",
            ),
        ] {
            let errors = errors_in(bad.clone());
            assert!(
                errors.iter().any(|error| error.contains(at)),
                "{bad}: {errors:?}"
            );
        }
        // What an older host does not know is not sent unless it was chosen.
        assert_eq!(
            serde_json::to_value(UiNode::Floating(Floating {
                children: vec![UiNode::text("Hi")],
                ..Floating::default()
            }))
            .expect("json"),
            json!({ "type": "floating", "corner": "bottom_right", "children": [{ "type": "text", "text": "Hi" }] })
        );
    }

    fn errors_of(node: UiNode) -> Vec<String> {
        match UiDocument::new("x").push(node).validate(MOUNT) {
            Ok(()) => Vec::new(),
            Err(errors) => errors.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn regions_refresh_from_their_own_plugin_and_not_too_often() {
        use serde_json::json;
        let problems = |refresh: serde_json::Value| {
            let node = json!({"type": "region", "id": "list", "children": [], "refresh": refresh});
            errors_of(serde_json::from_value(node).expect("shape"))
        };
        assert!(problems(json!({"href": "rows", "seconds": 10})).is_empty());
        for bad in [
            json!({"href": "rows", "seconds": 9}),
            json!({"href": "rows", "seconds": 3601}),
            json!({"href": "https://evil.example/", "seconds": 60}),
            json!({"href": "/admin", "seconds": 60}),
            json!({"href": "../other/rows", "seconds": 60}),
        ] {
            assert!(!problems(bad.clone()).is_empty(), "{bad}");
        }
        let elsewhere = json!({"type": "updates", "region": "#main > a", "children": []});
        assert!(!errors_of(serde_json::from_value(elsewhere).expect("shape")).is_empty());
    }

    #[test]
    fn sections_actions_and_filters_have_their_rules() {
        use serde_json::json;
        let list = |more: serde_json::Value| {
            let mut node = json!({"type": "list", "items": [{"text": "a", "href": "a"}]});
            for (key, value) in more.as_object().expect("an object") {
                node[key] = value.clone();
            }
            node
        };
        let table = |action: serde_json::Value, chosen: serde_json::Value| {
            json!({"type": "table", "columns": ["a"], "rows": [["1"], ["2"]],
                "bulk": {"field": "ids", "ids": ["1", "2"], "actions": [action], "chosen": chosen}})
        };
        let form = |more: serde_json::Value| {
            let mut node = json!({"type": "form", "method": "GET", "action": "a", "submit_label": "b",
                "compact": true, "fields": [
                    {"name": "h", "label": "", "input": {"kind": "hidden", "value": "1"}},
                    {"name": "a", "label": "A", "input": {"kind": "text"}},
                    {"name": "b", "label": "B", "required": true, "input": {"kind": "text"}}]});
            for (key, value) in more.as_object().expect("an object") {
                node[key] = value.clone();
            }
            node
        };
        let plain = json!({"label": "Up", "action": "up"});
        let long = "x".repeat(MAX_TEXT_LEN + 1);
        let problems =
            |node: serde_json::Value| errors_of(serde_json::from_value(node).expect("shape"));
        for good in [
            list(json!({"style": "row", "label": "Shop"})),
            table(plain.clone(), json!(["2", "1"])),
            form(json!({})),
            // A hidden field is none that is counted.
            form(json!({"more_after": 2})),
        ] {
            assert_eq!(problems(good.clone()), Vec::<String>::new(), "{good}");
        }
        for bad in [
            list(json!({"style": "row"})),
            list(json!({"label": "Shop"})),
            list(json!({"style": "row", "label": long})),
            list(json!({"style": "row", "label": "Shop", "ordered": true})),
            list(json!({"style": "row", "label": "Shop", "items": [{"text": "a"}]})),
            list(json!({"items": [{"text": "a", "current": true}]})),
            list(
                json!({"items": [{"text": "a", "href": "a", "current": true},
                {"text": "b", "href": "b", "current": true}]}),
            ),
            table(plain.clone(), json!(["3"])),
            table(plain.clone(), json!(["1", "1"])),
            table(
                json!({"label": "Up", "action": "up", "more": true}),
                json!([]),
            ),
            form(json!({"method": "POST"})),
            form(json!({"steps": [{"title": "s", "fields": ["h", "a", "b"]}]})),
            form(json!({"more_after": 0})),
            form(json!({"more_after": 1})),
            form(json!({"compact": false, "more_after": 2})),
        ] {
            assert!(!problems(bad.clone()).is_empty(), "{bad}");
        }
        let many: Vec<String> = (0..MAX_ELEMENTS / 2).map(|n| n.to_string()).collect();
        let rows: Vec<_> = many.iter().map(|_| json!([])).collect();
        let too_many = json!({"type": "table", "columns": [], "rows": rows,
            "bulk": {"field": "ids", "ids": many, "chosen": many, "actions": []}});
        assert!(!problems(too_many).is_empty(), "ticks count too");
    }

    #[test]
    fn sections_mark_the_page_one_is_on() {
        let node = UiNode::sections("Shop", "orders", [("Orders", "orders"), ("Stock", "stock")]);
        assert_eq!(errors_of(node.clone()), Vec::<String>::new());
        let UiNode::List { items, .. } = node else {
            panic!("a list");
        };
        let current: Vec<bool> = items.iter().map(|item| item.current).collect();
        assert_eq!(current, [true, false]);
    }

    /// Every node and input, each valid.
    fn every_node() -> Vec<serde_json::Value> {
        use serde_json::json;
        let text = json!([{"type": "text", "text": "x"}]);
        let panels = json!([{"title": "One", "children": text}]);
        vec![
            json!({"type": "image", "src": "/files/a.png", "alt": "A"}),
            json!({"type": "slides", "label": "News", "transition": "fade", "slides": [{"picture": {"src": "/files/a.png", "alt": "A"}, "href": "/news", "layers": [{"place": "bottom", "narrow": "top", "children": text}]}]}),
            json!({"type": "pdf", "title": "Menu", "src": "/files/menu.pdf", "download": true}),
            json!({"type": "audio", "title": "Talk", "src": "/files/a.mp3", "chapters": [{"title": "One", "seconds": 0}, {"title": "Two", "seconds": 60}]}),
            json!({"type": "compare", "label": "Before and after", "before": {"src": "/files/a.png", "alt": "A"}, "after": {"src": "/files/b.png", "alt": "B"}}),
            json!({"type": "map", "title": "Shops", "markers": [{"title": "One", "latitude": 52.1, "longitude": 4.3, "href": "/shops/1"}], "shapes": [{"title": "Area", "outline": [[1.0, 1.0], [2.0, 2.0], [1.0, 2.0]], "closed": true}]}),
            json!({"type": "floating", "corner": "bottom_right", "children": text}),
            json!({"type": "schedule", "view": "timeline", "from": "2027-01-01", "lanes": ["Room"], "moves": "move", "entries": [{"id": "1", "title": "x", "starts": "2027-01-01T10:00:00Z", "ends": "2027-01-01T11:00:00Z", "lane": "Room", "level": "info"}]}),
            json!({"type": "grid", "action": "stock", "submit_label": "Save", "columns": [{"name": "stock", "label": "Stock", "input": {"kind": "number"}}], "rows": [{"id": "r1", "label": "One", "values": {"stock": "3"}}], "cards": true}),
            json!({"type": "pictures", "layout": "masonry", "pictures": [{"src": "/files/a.png", "alt": "A"}], "per_page": 12}),
            json!({"type": "region", "id": "basket", "children": text, "refresh": {"href": "basket", "seconds": 30}}),
            json!({"type": "updates", "region": "basket", "children": text}),
            json!({"type": "gallery", "images": [{"src": "/files/a.png", "alt": "", "caption": "c"}], "viewer": true}),
            json!({"type": "rich_text", "text": "**x**"}),
            json!({"type": "button", "text": "Go", "href": "/shop?page=2", "style": "secondary"}),
            json!({"type": "icon", "icon": "star", "label": "Favourite", "size": "large"}),
            json!({"type": "icon", "icon": "truck", "text": "Free delivery"}),
            json!({"type": "links", "label": "Share", "stacked": true, "links": [
                {"text": "Elsewhere", "href": "https://example.com/share?u=x", "icon": "share", "icon_only": true},
                {"text": "By mail", "href": "mailto:?subject=A%20page&body=Look%0D%0Ahere", "icon": "mail"},
                {"text": "Call", "href": "tel:+31-20-1234567", "button": "secondary"},
                {"text": "Here", "href": "/a", "current": true}]}),
            json!({"type": "person", "name": "Ann"}),
            json!({"type": "person", "name": "Ann", "href": "/people/ann", "role": "Editor", "text": "Writes.", "picture": {"src": "/files/a.png", "alt": ""},
                "links": [{"text": "Mail", "href": "mailto:ann@example.com", "icon": "mail"}]}),
            json!({"type": "link", "text": "Write", "href": "mailto:a.b+c@example.com"}),
            json!({"type": "button", "text": "Call", "href": "tel:112"}),
            json!({"type": "badge", "text": "New", "level": "info"}),
            json!({"type": "rating", "value": 4.5, "max": 5, "count": 12}),
            json!({"type": "progress", "label": "Raised", "value": 3.0, "max": 10.0}),
            json!({"type": "chart", "kind": "line", "title": "Visits", "labels": ["a", "b"], "series": [{"name": "s", "values": [1.0, -2.0]}]}),
            json!({"type": "chart", "kind": "share", "title": "Parts", "labels": ["a"], "series": [{"name": "s", "values": [1.0]}]}),
            json!({"type": "list", "ordered": true, "items": [{"text": "a", "href": "/a"}, {"text": "b"}]}),
            json!({"type": "list", "style": "row", "label": "Shop", "items": [{"text": "a", "href": "a", "current": true}, {"text": "b", "href": "b"}]}),
            json!({"type": "form", "method": "GET", "action": "list", "submit_label": "Show", "compact": true, "more_after": 1, "fields": [
                {"name": "q", "label": "Text", "required": true, "input": {"kind": "text"}}, {"name": "day", "label": "Day", "input": {"kind": "date"}}]}),
            json!({"type": "columns", "columns": [text, text]}),
            json!({"type": "tabs", "tabs": panels}),
            json!({"type": "accordion", "items": panels}),
            json!({"type": "steps", "steps": panels}),
            json!({"type": "calendar", "from": "2026-05-01", "entries": [
                {"title": "e", "starts": "2026-05-01T10:00:00Z", "ends": "2026-05-01T11:00:00Z", "href": "events/1"},
                {"title": "f", "starts": "2026-05-02"}]}),
            json!({"type": "map_link", "text": "Map", "address": "1 Road", "href": "https://maps.example.com/?q=1"}),
            json!({"type": "empty", "title": "None", "text": "yet", "link": {"text": "Add", "href": "new"}}),
            json!({"type": "pagination", "page": 2, "pages": 3, "previous": "?page=1", "next": "?page=3"}),
            json!({"type": "video", "title": "Tour", "src": "https://video.example.com/v/1", "poster": "/files/p.png"}),
            json!({"type": "countdown", "until": "2027-01-01T00:00:00Z", "after": "Over"}),
            json!({"type": "copy", "label": "Code", "text": "SAVE10"}),
            json!({"type": "popup", "id": "hello", "title": "Hi", "trigger": {"on": "scroll", "percent": 50}, "frequency": {"every": "days", "days": 7}, "children": text}),
            json!({"type": "bar", "id": "notice", "dismissible": true, "children": text}),
            json!({"type": "table", "columns": ["a"], "rows": [["1"]], "sortable": true, "filterable": true,
                "actions": [[{"label": "Delete", "action": "items/1/delete", "confirm": "Sure?", "danger": true, "more": true}]],
                "bulk": {"field": "ids", "ids": ["1"], "chosen": ["1"], "actions": [{"label": "Delete", "action": "delete"}]}}),
            json!({"type": "form", "action": "send", "submit_label": "Send", "fields": every_input()}),
        ]
    }

    fn every_input() -> Vec<serde_json::Value> {
        use serde_json::json;
        let options = json!([{"value": "a", "label": "A"}, {"value": "b", "label": "B"}]);
        [
            json!({"kind": "date", "value": "2026-01-01", "min": "2026-01-01"}),
            json!({"kind": "time", "value": "09:30"}),
            json!({"kind": "datetime", "value": "2026-01-01T09:30"}),
            json!({"kind": "file", "accept": ["pdf"], "max_bytes": 1000}),
            json!({"kind": "account", "value": "7"}),
            json!({"kind": "range", "min": 0.0, "max": 10.0, "step": 0.5, "value": 5.0}),
            json!({"kind": "colour", "value": "#00ff7a"}),
            json!({"kind": "masked", "mask": "99/99", "value": "12/31"}),
            json!({"kind": "connection", "connection": "sheets"}),
            json!({"kind": "radio", "options": options, "value": "a"}),
            json!({"kind": "checkboxes", "options": options, "values": ["a", "b"]}),
            json!({"kind": "rating", "max": 5}),
            json!({"kind": "tel"}),
            json!({"kind": "password"}),
            json!({"kind": "signature"}),
            json!({"kind": "item", "entity_type": "content"}),
            json!({"kind": "repeat", "min": 1, "max": 3, "fields": [
                {"name": "guest", "label": "Guest", "input": {"kind": "text"}}]}),
        ]
        .into_iter()
        .enumerate()
        .map(|(n, input)| json!({"name": format!("f{n}"), "label": "x", "input": input}))
        .collect()
    }

    #[test]
    fn every_node_is_accepted_and_round_trips() {
        for node in every_node() {
            let parsed: UiNode = serde_json::from_value(node.clone()).expect("shape");
            assert_eq!(errors_of(parsed.clone()), Vec::<String>::new(), "{node}");
            let again = serde_json::to_value(&parsed).expect("serializes");
            assert_eq!(
                serde_json::from_value::<UiNode>(again).expect("shape"),
                parsed
            );
            // Nothing a node does not know is let through.
            let mut extra = node;
            extra["onclick"] = "alert(1)".into();
            assert!(
                serde_json::from_value::<UiNode>(extra.clone()).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn unusable_nodes_are_refused() {
        use serde_json::json;
        let text = json!([{"type": "text", "text": "x"}]);
        let action = |href: &str| json!([[{"label": "x", "action": href}]]);
        let popup = |trigger: serde_json::Value| json!({"type": "popup", "id": "p", "title": "x", "trigger": trigger, "children": text});
        for (node, path) in [
            (
                json!({"type": "image", "src": "https://evil.example/a.png", "alt": ""}),
                "body[0].src",
            ),
            (
                json!({"type": "image", "src": "a.png", "alt": ""}),
                "body[0].src",
            ),
            (
                json!({"type": "gallery", "images": [{"src": "//evil.example/a", "alt": ""}]}),
                "body[0].images[0].src",
            ),
            (json!({"type": "icon", "icon": "<svg>"}), "body[0].icon"),
            (
                json!({"type": "links", "label": "x", "links": []}),
                "body[0].links",
            ),
            (
                json!({"type": "links", "label": " ", "links": [{"text": "x", "href": "/"}]}),
                "body[0].label",
            ),
            (
                json!({"type": "links", "label": "x", "links": [{"text": "", "href": "/", "icon": "star"}]}),
                "body[0].links[0].text",
            ),
            (
                json!({"type": "links", "label": "x", "links": [{"text": "x", "href": "/", "icon_only": true}]}),
                "body[0].links[0].icon",
            ),
            (
                json!({"type": "links", "label": "x", "links": [{"text": "x", "href": "javascript:alert(1)"}]}),
                "body[0].links[0].href",
            ),
            (
                json!({"type": "link", "text": "x", "href": "mailto:a@example.com?bcc=b@example.com"}),
                "body[0].href",
            ),
            (json!({"type": "person", "name": " "}), "body[0].name"),
            (
                json!({"type": "person", "name": "x", "href": "tel:112"}),
                "body[0].href",
            ),
            (
                json!({"type": "person", "name": "x", "picture": {"src": "/a.png", "alt": "", "caption": "x"}}),
                "body[0].picture",
            ),
            (
                json!({"type": "person", "name": "x", "links": [{"text": "x", "href": "sms:1"}]}),
                "body[0].links[0].href",
            ),
            (
                json!({"type": "map_link", "text": "x", "address": "x", "href": "tel:112"}),
                "body[0].href",
            ),
            (
                json!({"type": "icon", "icon": "star", "text": "a", "label": "b"}),
                "body[0]",
            ),
            (
                json!({"type": "button", "text": "x", "href": "https://evil.example/"}),
                "body[0].href",
            ),
            (
                json!({"type": "button", "text": "x", "href": "javascript:alert(1)"}),
                "body[0].href",
            ),
            (
                json!({"type": "link", "text": "x", "href": "http://example.com/"}),
                "body[0].href",
            ),
            (
                json!({"type": "link", "text": "x", "href": "https://user@example.com/"}),
                "body[0].href",
            ),
            (
                json!({"type": "list", "items": [{"text": "x", "href": "https://evil.example/"}]}),
                "body[0].items[0].href",
            ),
            (json!({"type": "rating", "value": 6.0, "max": 5}), "body[0]"),
            (
                json!({"type": "rating", "value": 1.0, "max": 200}),
                "body[0]",
            ),
            (
                json!({"type": "progress", "label": "x", "value": 2.0, "max": 1.0}),
                "body[0]",
            ),
            (
                json!({"type": "progress", "label": "x", "value": 0.0, "max": 0.0}),
                "body[0]",
            ),
            (
                json!({"type": "chart", "kind": "bar", "title": "x", "labels": [], "series": []}),
                "body[0]",
            ),
            (
                json!({"type": "chart", "kind": "bar", "title": "x", "labels": ["a"], "series": [{"name": "s", "values": []}]}),
                "body[0].series[0]",
            ),
            (
                json!({"type": "chart", "kind": "share", "title": "x", "labels": ["a"], "series": [{"name": "s", "values": [-1.0]}]}),
                "body[0].series[0]",
            ),
            (json!({"type": "columns", "columns": [text]}), "body[0]"),
            (json!({"type": "tabs", "tabs": []}), "body[0].tabs"),
            (
                json!({"type": "calendar", "from": "May", "entries": []}),
                "body[0].from",
            ),
            (
                json!({"type": "calendar", "from": "2026-05-01", "entries": [{"title": "x", "starts": "2026-05-02", "ends": "2026-05-01"}]}),
                "body[0].entries[0]",
            ),
            (
                json!({"type": "map_link", "text": "x", "address": "x", "href": "geo:1,2"}),
                "body[0].href",
            ),
            (
                json!({"type": "empty", "title": "x", "link": {"text": "x", "href": "https://evil.example"}}),
                "body[0].link.href",
            ),
            (json!({"type": "pagination", "page": 0}), "body[0]"),
            (
                json!({"type": "pagination", "page": 4, "pages": 3}),
                "body[0]",
            ),
            (
                json!({"type": "pagination", "page": 1, "next": "//evil.example"}),
                "body[0].next",
            ),
            (
                json!({"type": "video", "title": "x", "src": "data:text/html,x"}),
                "body[0].src",
            ),
            (
                json!({"type": "video", "title": "x", "src": "/v.mp4", "poster": "https://evil.example/p"}),
                "body[0].poster",
            ),
            (
                json!({"type": "countdown", "until": "soon", "after": ""}),
                "body[0].until",
            ),
            (
                popup(json!({"on": "scroll", "percent": 101})),
                "body[0].trigger",
            ),
            (
                popup(json!({"on": "delay", "seconds": 9999})),
                "body[0].trigger",
            ),
            (
                popup(json!({"on": "click", "text": " "})),
                "body[0].trigger",
            ),
            (
                json!({"type": "bar", "id": "Bad Id", "children": []}),
                "body[0].id",
            ),
            (
                json!({"type": "bar", "id": "b", "frequency": {"every": "days", "days": 0}, "children": []}),
                "body[0].frequency",
            ),
            // What changes something never leaves the plugin.
            (
                json!({"type": "table", "columns": ["a"], "rows": [["1"]], "actions": action("/admin/people/1/delete")}),
                "body[0].actions[0][0].action",
            ),
            (
                json!({"type": "table", "columns": ["a"], "rows": [["1"]], "actions": action("https://evil.example/")}),
                "body[0].actions[0][0].action",
            ),
            (
                json!({"type": "table", "columns": ["a"], "rows": [["1"], ["2"]], "actions": action("x")}),
                "body[0].actions",
            ),
            (
                json!({"type": "table", "columns": ["a"], "rows": [["1"]], "bulk": {"field": "ids", "ids": [], "actions": []}}),
                "body[0].bulk.ids",
            ),
            (
                json!({"type": "table", "columns": ["a"], "rows": [["1"]], "bulk": {"field": "ids", "ids": ["1"], "actions": [{"label": "x", "action": "/plugins/other/x"}]}}),
                "body[0].bulk.actions[0].action",
            ),
        ] {
            let parsed: UiNode = serde_json::from_value(node.clone()).expect("shape");
            let errors = errors_of(parsed);
            assert!(
                errors
                    .iter()
                    .any(|error| error.starts_with(&format!("{path}: "))),
                "{node}: {errors:?}"
            );
        }
        let twice = UiDocument::new("x")
            .push(UiNode::bar("b", Vec::new()))
            .push(UiNode::bar("b", Vec::new()));
        assert!(twice.validate(MOUNT).is_err());
    }

    #[test]
    fn every_container_counts_towards_depth_and_budget() {
        let nest: [fn(UiNode) -> UiNode; 7] = [
            |node| UiNode::columns(vec![vec![node], Vec::new()]),
            |node| UiNode::tabs(vec![Panel::new("x", vec![node])]),
            |node| UiNode::accordion(vec![Panel::new("x", vec![node])]),
            |node| UiNode::Steps {
                steps: vec![Panel::new("x", vec![node])],
            },
            |node| UiNode::popup("p", "x", Trigger::Exit {}, vec![node]),
            |node| UiNode::bar("b", vec![node]),
            |node| UiNode::section(None, vec![node]),
        ];
        for wrap in nest {
            let mut node = UiNode::text("leaf");
            for _ in 0..MAX_DEPTH {
                node = wrap(node);
            }
            assert!(
                errors_of(node)
                    .iter()
                    .any(|error| error.contains("nesting"))
            );
        }
        for wide in [
            UiNode::list(vec!["x"; MAX_ELEMENTS + 1]),
            UiNode::chart(
                ChartKind::Bar,
                "x",
                vec!["x".into(); MAX_ELEMENTS / 2 + 1],
                vec![Series {
                    name: "s".into(),
                    values: vec![1.0; MAX_ELEMENTS / 2 + 1],
                }],
            ),
            UiNode::Gallery {
                images: vec![
                    Picture {
                        src: "/a".into(),
                        alt: String::new(),
                        caption: None
                    };
                    MAX_ELEMENTS + 1
                ],
                viewer: false,
            },
        ] {
            assert!(
                errors_of(wide)
                    .iter()
                    .any(|error| error.contains("elements"))
            );
        }
    }

    #[test]
    fn a_mail_or_a_call_says_nothing_but_whom_and_what() {
        for good in [
            "tel:112",
            "tel:+31201234567",
            "tel:020-123-45-67",
            "mailto:team@example.com",
            "mailto:a.b+c_d-e@mail.example.com?subject=Hello%20there",
            "mailto:?subject=x&body=One%0D%0Atwo%20%C3%A9",
        ] {
            assert_eq!(check_contact(good), Ok(()), "{good}");
        }
        for bad in [
            "tel:",
            "tel:1",
            "tel:+",
            "tel:++31",
            "tel:1--2",
            "tel:-12",
            "tel:12-",
            "tel:1234567890123456",
            "tel:12;ext=3",
            "tel:*21*123#",
            "tel:12 34",
            "TEL:112",
            "mailto:",
            "mailto:?",
            "mailto:team",
            "mailto:a@b",
            "mailto:a@127.0.0.1",
            "mailto:.a@example.com",
            "mailto:a..b@example.com",
            "mailto:a@example.com,b@example.com",
            "mailto:a%40example.com",
            "mailto:a@example.com%0D%0ABcc:b@example.com",
            "mailto:a@example.com?cc=b@example.com",
            "mailto:a@example.com?Subject=x",
            "mailto:a@example.com?subject=x&subject=y",
            "mailto:a@example.com?subject=x%0D%0ABcc:%20b",
            "mailto:a@example.com?subject=x%0ABcc%3A%20b",
            "mailto:a@example.com?subject=a b",
            "mailto:a@example.com?subject=%",
            "mailto:a@example.com?subject=%FF",
            "mailto:a@example.com?subject=",
            "mailto:a@example.com?body=x%00",
            "mailto:a@example.com?body=<b>",
            "mailto:a@example.com#x",
            "sms:112",
            "javascript:alert(1)",
        ] {
            assert!(check_contact(bad).is_err(), "{bad:?}");
        }
        let said = "Más & más?\nx";
        assert_eq!(decoded(&percent_encode(said)).as_deref(), Some(said));
        // Elsewhere they stay refused.
        assert!(check_link("tel:112").is_err() && check_target("tel:112", MOUNT).is_err());
        assert!(check_href("mailto:a@example.com", MOUNT).is_err());
    }

    #[test]
    fn links_to_other_places_are_held_to_a_strict_form() {
        for good in [
            "/",
            "/a/b-c_d.e~f?x=1&y=%20",
            "https://example.com",
            "https://Example.com/a:b?c=d",
        ] {
            assert!(check_link(good).is_ok(), "{good}");
        }
        let long = format!("/{}", "a".repeat(MAX_LINK_LEN));
        for bad in [
            "",
            "a",
            "//evil.example",
            "/a/../b",
            "/a/..",
            "/%2e%2E/admin",
            "/a%2fb",
            "/a%5cb",
            "/./a",
            "/a b",
            "/a\"b",
            "/a#b",
            "/a\\b",
            "http://example.com",
            "https://",
            "https:///x",
            "https://user@example.com/",
            "https://example.com:8443/",
            "https://127.0.0.1/",
            "https://2130706433/",
            "https://0x7f.0x1/",
            "https://[::1]/",
            "https://localhost/",
            "https://example.com/<b>",
            "https://-a.example/",
            "HTTPS://example.com",
            &long,
        ] {
            assert!(check_link(bad).is_err(), "{bad:?}");
        }
        assert!(check_target("/admin/content", MOUNT).is_ok());
        assert!(check_target("items/1", MOUNT).is_ok());
        assert!(check_target("https://example.com/", MOUNT).is_err());
        assert!(check_target("/plugins/hello/../other/", MOUNT).is_err());
    }

    #[test]
    fn how_a_field_is_drawn_never_hides_what_it_asks() {
        let words = || Input::Text {
            value: String::new(),
            max_length: None,
        };
        let problems = |form: Form| match UiDocument::new("x")
            .push(UiNode::Form(form))
            .validate(MOUNT)
        {
            Ok(()) => String::new(),
            Err(errors) => errors.iter().map(|e| format!("{e}\n")).collect(),
        };
        let one = |field: FormField| Form::new("go", "Go").with(field);
        let hidden = || FormField::new("town", "Town", words()).hide_label();
        assert!(problems(one(hidden())).contains("fields[0].layout.label_hidden"));
        let mut said = hidden().width(Width::Half);
        said.placeholder = "Town".into();
        assert_eq!(problems(one(said.clone()).look(FormLook::modern())), "");
        said.label = " ".into();
        assert!(problems(one(said)).contains("label_hidden"));
        let agree = FormField::new("yes", "I agree", Input::Checkbox { checked: false });
        assert!(problems(one(agree.clone().hide_label())).contains("label_hidden"));

        let options = vec![SelectOption {
            value: "a".into(),
            label: "A".into(),
        }];
        let choice = Input::Radio {
            options,
            value: None,
        };
        let mut radio = FormField::new("which", "Which", choice).hide_label();
        radio.layout.arrange = Arrange::Two;
        assert_eq!(problems(one(radio)), "");
        let mut agree = agree;
        agree.layout.arrange = Arrange::Inline;
        assert!(problems(one(agree)).contains("layout.arrange"));

        let mut filters = one(FormField::new("q", "Words", words()).width(Width::Third));
        filters.method = FormMethod::Get;
        filters.compact = true;
        assert!(problems(filters.clone()).contains("compact"));
        filters.fields[0].layout = Layout::default();
        assert_eq!(problems(filters.clone()), "");
        assert!(problems(filters.look(FormLook::default())).contains("compact"));
        // A layout is names too, and a plain one is not written.
        let plain = serde_json::to_value(FormField::new("a", "A", words())).expect("json");
        assert!(plain.get("layout").is_none());
        for bad in [r#"{"width":"50%"}"#, r#"{"class":"x"}"#] {
            assert!(serde_json::from_str::<Layout>(bad).is_err(), "{bad}");
        }
    }

    /// What is wrong with a form of `field`, as lines.
    fn field_problems(field: FormField) -> String {
        let form = Form::new("go", "Go").with(field);
        match UiDocument::new("x")
            .push(UiNode::Form(form))
            .validate(MOUNT)
        {
            Ok(()) => String::new(),
            Err(errors) => errors.iter().map(|e| format!("{e}\n")).collect(),
        }
    }

    #[test]
    fn numbers_go_up_in_steps_that_are_checked_again() {
        let number = |value: Option<f64>, min: Option<f64>, step: f64| {
            let input = Input::Number {
                value,
                min,
                max: Some(10.0),
            };
            let mut field = FormField::new("n", "N", input);
            field.step = Some(step);
            field
        };
        assert_eq!(field_problems(number(Some(2.5), Some(1.0), 0.5)), "");
        for bad in [
            number(None, None, 0.0),
            number(None, None, -1.0),
            number(None, None, f64::NAN),
            number(None, Some(1.0), 20.0),
            number(Some(2.2), Some(1.0), 0.5),
        ] {
            assert!(field_problems(bad).contains("step"));
        }
        let mut words = FormField::new(
            "w",
            "W",
            Input::Textarea {
                value: String::new(),
            },
        );
        words.step = Some(1.0);
        assert!(field_problems(words).contains("step"));

        let form = Form::new("go", "Go").with(number(None, Some(1.0), 0.1));
        let sent = |value: &str| form.accept(&[("n".to_owned(), value.to_owned())]).is_ok();
        assert!(sent("1.3") && sent("10") && sent(""));
        assert!(!sent("1.35") && !sent("0.9") && !sent("NaN") && !sent("1e999"));
    }

    #[test]
    fn what_cannot_be_changed_has_a_value_to_show() {
        let words = |value: &str| {
            let input = Input::Email {
                value: value.into(),
            };
            FormField::new("e", "E", input).readonly()
        };
        assert_eq!(field_problems(words("ada@example.org")), "");
        assert_eq!(field_problems(words("")), "");
        assert!(field_problems(words("").required()).contains("readonly"));
        assert!(field_problems(words("not one")).contains("readonly"));
        let tick = FormField::new("t", "T", Input::Checkbox { checked: true }).readonly();
        assert!(field_problems(tick).contains("readonly"));
        let mut tick = FormField::new("t", "T", Input::Checkbox { checked: true });
        tick.searchable = true;
        assert!(field_problems(tick).contains("searchable"));
    }

    /// Security: an entry takes what the form draws in it, as the form itself does.
    #[test]
    fn entries_pass_on_only_what_is_drawn_and_shown_in_them() {
        let text = || Input::Text {
            value: String::new(),
            max_length: None,
        };
        let guests = Input::Repeat {
            fields: vec![
                FormField::new("name", "Name", text()),
                FormField::new("meal", "Meal", text()).show_if("name", "Ada"),
            ],
            min: 0,
            max: 3,
        };
        let form = Form::new("order", "Send").field("guests", "Guests", guests);
        let accept = |sent: &[(&str, &str)]| {
            let sent: Vec<(String, String)> = sent
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            form.accept(&sent).map(|values| {
                let values = values.iter().map(|(name, value)| format!("{name}={value}"));
                values.collect::<Vec<_>>().join("&")
            })
        };
        assert_eq!(
            accept(&[
                ("guests.0.name", "Ada"),
                ("guests.0.meal", "soup"),
                ("guests.0.admin", "1"),
                ("guests.0.name.x", "1"),
                ("guests.2.name", "Bo"),
                ("guests.2.meal", "not asked"),
            ]),
            Ok("guests.0.name=Ada&guests.0.meal=soup&guests.2.name=Bo".into())
        );
        for number in ["3", "-1", "+1", "01", "x", "", " 1", "4294967297"] {
            let name = format!("guests.{number}.name");
            assert!(accept(&[(&name, "Eve")]).is_err(), "{number:?}");
        }
    }

    #[test]
    fn what_helps_while_typing_is_for_what_is_typed() {
        let email = || Input::Email {
            value: "a@example.org".into(),
        };
        let mut fits = FormField::new("e", "E", email());
        fits.suggest = true;
        assert_eq!(field_problems(fits.clone()), "");
        assert!(field_problems(fits.readonly()).contains("suggest"));
        let mut wrong = FormField::new("e", "E", email());
        wrong.count = true;
        assert!(field_problems(wrong).contains("count"));
        let empty = UiDocument::new("A").push(UiNode::Answer {
            focus: true,
            children: vec![],
        });
        assert!(empty.validate("fairs").is_err());
        let said: UiNode = serde_json::from_value(serde_json::json!({
            "type": "answer", "children": [{ "type": "text", "text": "Thank you" }]
        }))
        .expect("an answer");
        assert!(matches!(said, UiNode::Answer { focus: true, .. }));
    }

    #[test]
    fn notes_marks_and_links_are_of_this_site_or_said_to_leave_it() {
        let note = |text: &str| FormField::note("n", text);
        assert_eq!(
            field_problems(note("Ring twice.").link("twice", "/help")),
            ""
        );
        assert!(field_problems(note(" ")).contains("a note has a text"));
        assert!(field_problems(note("x").required()).contains("a note has a text"));
        let form = Form::new("go", "Go").with(note("Ring."));
        assert!(form.accept(&[("n".to_owned(), "x".to_owned())]).is_err());

        let agree = |href: &str| {
            let tick = Input::Checkbox { checked: false };
            FormField::new("a", "I agree to the terms", tick).link("the terms", href)
        };
        for good in ["/terms", "terms", "https://example.org/terms"] {
            assert_eq!(field_problems(agree(good)), "", "{good}");
        }
        for bad in [
            "javascript:alert(1)",
            "http://example.org/",
            "//example.org",
            "https://127.0.0.1/",
            "/a b",
            "/../x",
        ] {
            assert!(
                field_problems(agree(bad)).contains("links[0].href"),
                "{bad}"
            );
        }
        // Only words that are there; the label of anything else is no place for a link.
        let line = Input::Textarea {
            value: String::new(),
        };
        let label = FormField::new("a", "See the terms", line).link("the terms", "/terms");
        assert!(field_problems(label).contains("links[0].text"));
        assert!(field_problems(note("x").link(" ", "/x")).contains("links[0].text"));
        let mut many = note("x");
        for _ in 0..=MAX_FIELD_LINKS {
            many = many.link("x", "/x");
        }
        assert!(field_problems(many).contains("at most 10"));

        let marked = |value: &str, picture: &str, icon: &str| {
            let input = Input::Radio {
                options: vec![SelectOption {
                    value: "a".into(),
                    label: "A".into(),
                }],
                value: None,
            };
            let mut field = FormField::new("r", "R", input);
            let mark = Mark {
                picture: picture.into(),
                icon: icon.into(),
            };
            field.marks.insert(value.into(), mark);
            field
        };
        assert_eq!(field_problems(marked("a", "/files/1", "")), "");
        assert_eq!(field_problems(marked("a", "", "star")), "");
        for bad in [
            marked("b", "/files/1", ""),
            marked("a", "", ""),
            marked("a", "/files/1", "star"),
            marked("a", "https://example.org/x.png", ""),
            marked("a", "data:image/svg+xml,x", ""),
            marked("a", "", "<svg>"),
        ] {
            assert!(field_problems(bad).contains("marks"));
        }
    }

    fn order_form() -> Form {
        let choice = |value: &str| SelectOption {
            value: value.into(),
            label: value.into(),
        };
        let sizes = || vec![choice("small"), choice("large")];
        let mut form = Form::new("order", "Order")
            .with(
                FormField::new(
                    "size",
                    "Size",
                    Input::Radio {
                        options: sizes(),
                        value: None,
                    },
                )
                .required(),
            )
            .with(
                FormField::new(
                    "count",
                    "How many",
                    Input::Number {
                        value: None,
                        min: Some(1.0),
                        max: Some(9.0),
                    },
                )
                .required(),
            )
            .with(FormField::new(
                "gift",
                "A gift",
                Input::Checkbox { checked: false },
            ))
            .with(
                FormField::new(
                    "note",
                    "Note",
                    Input::Text {
                        value: String::new(),
                        max_length: Some(5),
                    },
                )
                .required()
                .show_if("gift", "on"),
            )
            .with(FormField::new(
                "guests",
                "Guests",
                Input::Repeat {
                    fields: vec![
                        FormField::new(
                            "email",
                            "E-mail",
                            Input::Email {
                                value: String::new(),
                            },
                        )
                        .required(),
                    ],
                    min: 0,
                    max: 2,
                },
            ));
        form.totals.push(Total {
            label: "Total".into(),
            currency: "EUR".into(),
            base: 250,
            terms: vec![
                Term {
                    field: "count".into(),
                    each: 1_000,
                    ..Term::default()
                },
                Term {
                    field: "size".into(),
                    each: 0,
                    prices: [("small".to_owned(), 0), ("large".to_owned(), 300)].into(),
                },
            ],
        });
        form
    }

    fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn submitted_values_are_checked_again() {
        let form = order_form();
        assert_eq!(errors_of(UiNode::Form(form.clone())), Vec::<String>::new());
        let good = pairs(&[
            ("size", "large"),
            ("count", "2"),
            ("note", "ignored: not a gift"),
            ("evil", "1"),
            ("guests.0.evil", "1"),
        ]);
        let accepted = form.accept(&good).expect("valid");
        assert_eq!(
            accepted,
            pairs(&[("size", "large"), ("count", "2")]),
            "hidden and unknown values are dropped"
        );
        assert_eq!(form.total(&form.totals[0], &good), Some(2_550));
        let base = [("size", "small"), ("count", "1")];
        for (extra, field) in [
            (vec![("gift", "on")], "note"),
            (vec![("gift", "on"), ("note", "too long")], "note"),
            (vec![("count", "2")], "count"),
            (vec![("guests.0.email", "nobody")], "guests.0.email"),
            (
                vec![("guests.0.email", ""), ("guests.0.other", "x")],
                "guests.0.email",
            ),
            (vec![("guests.2.email", "a@example.com")], "guests"),
            (vec![("guests.x.email", "a@example.com")], "guests"),
        ] {
            let values = [base.to_vec(), extra].concat();
            let errors = form.accept(&pairs(&values)).expect_err("refused");
            assert!(
                errors.iter().any(|error| error.path == field),
                "{values:?}: {errors:?}"
            );
        }
        for (name, value) in [
            ("size", "huge"),
            ("count", "10"),
            ("count", "NaN"),
            ("count", ""),
            ("size", ""),
        ] {
            let values: Vec<_> = base
                .iter()
                .map(|(known, old)| (*known, if *known == name { value } else { *old }))
                .collect();
            let errors = form.accept(&pairs(&values)).expect_err("refused");
            assert_eq!(errors[0].path, name, "{value:?}");
        }
        // A total never follows a price the form does not name, nor wraps around.
        assert_eq!(
            form.total(&form.totals[0], &pairs(&[("size", "free")])),
            None
        );
        assert_eq!(
            form.total(&form.totals[0], &pairs(&[("count", "-5")])),
            None
        );
        assert_eq!(
            form.total(&form.totals[0], &pairs(&[("count", "9223372036854775807")])),
            None
        );
    }

    #[test]
    fn typed_values() {
        let input = |json: serde_json::Value| serde_json::from_value::<Input>(json).expect("input");
        use serde_json::json;
        for (kind, good, bad) in [
            (
                json!({"kind": "date", "min": "2026-01-01", "max": "2026-12-31"}),
                "2026-05-01",
                "2027-01-01",
            ),
            (json!({"kind": "time"}), "23:59", "24:00"),
            (
                json!({"kind": "datetime"}),
                "2026-05-01T10:00",
                "2026-05-01 10:00",
            ),
            (json!({"kind": "rating", "max": 5}), "5", "6"),
            (json!({"kind": "tel"}), "+44 20 7946 0000", "call me"),
            (
                json!({"kind": "email"}),
                "a@example.com",
                "a@example.com\nBcc: b@example.com",
            ),
            (
                json!({"kind": "url"}),
                "https://example.com/",
                "javascript:alert(1)",
            ),
        ] {
            assert_eq!(value_problem(&input(kind.clone()), good), None, "{kind}");
            assert!(value_problem(&input(kind.clone()), bad).is_some(), "{kind}");
        }
        let long = "x".repeat(MAX_TEXT_LEN + 1);
        assert!(value_problem(&input(json!({"kind": "textarea"})), &long).is_some());
    }

    #[test]
    fn conditions() {
        let holds = |is: Is, value: &str, given: &[(&str, &str)]| {
            ShowIf {
                field: "a".into(),
                is,
                value: value.into(),
            }
            .holds(&pairs(given))
        };
        assert!(holds(Is::Equal, "x", &[("a", "y"), ("a", "x")]));
        assert!(!holds(Is::Equal, "x", &[("b", "x")]));
        assert!(holds(Is::NotEqual, "x", &[]));
        assert!(holds(Is::AtLeast, "3", &[("a", "3")]) && !holds(Is::AtLeast, "3", &[("a", "2")]));
        assert!(holds(Is::AtMost, "3", &[("a", "2")]) && !holds(Is::AtMost, "3", &[("a", "x")]));
        assert!(holds(Is::Filled, "", &[("a", "x")]) && holds(Is::Empty, "", &[("a", "")]));
    }

    #[test]
    fn unusable_forms_are_refused() {
        use serde_json::json;
        let form = |fields: serde_json::Value, more: serde_json::Value| {
            let mut form =
                json!({"type": "form", "action": "x", "submit_label": "x", "fields": fields});
            for (key, value) in more.as_object().expect("object") {
                form[key] = value.clone();
            }
            errors_of(serde_json::from_value(form).expect("shape"))
        };
        let field = |input: serde_json::Value| json!([{"name": "a", "label": "x", "input": input}]);
        let text = || json!({"kind": "text"});
        let repeat = json!({"kind": "repeat", "max": 2, "fields": field(text())});
        for input in [
            json!({"kind": "date", "value": "tomorrow"}),
            json!({"kind": "date", "min": "x"}),
            json!({"kind": "time", "value": "9:30"}),
            json!({"kind": "datetime", "value": "2026-01-01"}),
            json!({"kind": "file", "accept": [], "max_bytes": 1}),
            json!({"kind": "range", "min": 1.0, "max": 1.0, "step": 1.0}),
            json!({"kind": "range", "min": 0.0, "max": 1.0, "step": 0.0}),
            json!({"kind": "colour", "value": "red"}),
            json!({"kind": "masked", "mask": "[0-9]+"}),
            json!({"kind": "masked", "mask": "99", "value": "1x"}),
            json!({"kind": "file", "accept": ["*/*"], "max_bytes": 1}),
            json!({"kind": "file", "accept": ["pdf"], "max_bytes": MAX_UPLOAD_BYTES + 1}),
            json!({"kind": "file", "accept": ["pdf"], "max_bytes": 1, "max_files": 0}),
            json!({"kind": "radio", "options": []}),
            json!({"kind": "checkboxes", "options": [{"value": "a", "label": "A"}], "values": ["b"]}),
            json!({"kind": "rating", "max": 0}),
            json!({"kind": "rating", "max": 5, "value": 6}),
            json!({"kind": "item", "entity_type": "Not A Type"}),
            json!({"kind": "repeat", "max": 0, "fields": field(text())}),
            json!({"kind": "repeat", "max": MAX_REPEAT + 1, "fields": field(text())}),
            json!({"kind": "repeat", "max": 2, "fields": []}),
            json!({"kind": "repeat", "max": 2, "fields": field(repeat)}),
        ] {
            assert!(!form(field(input.clone()), json!({})).is_empty(), "{input}");
        }
        for input in [
            json!({"kind": "password", "value": "x"}),
            json!({"kind": "captcha"}),
        ] {
            assert!(serde_json::from_value::<Input>(input).is_err());
        }
        let total = |currency: &str, term: serde_json::Value| json!({"totals": [{"label": "x", "currency": currency, "terms": [term]}]});
        for more in [
            json!({"steps": [{"title": "x", "fields": []}]}),
            json!({"steps": [{"title": "x", "fields": ["a", "a"]}]}),
            json!({"steps": [{"title": "x", "fields": ["a", "b"]}]}),
            total("eur", json!({"field": "a", "each": 1})),
            total("EUR", json!({"field": "a", "each": 1})),
            total("EUR", json!({"field": "b", "each": 1})),
        ] {
            assert!(!form(field(text()), more.clone()).is_empty(), "{more}");
        }
        assert!(
            form(
                field(text()),
                json!({"steps": [{"title": "x", "fields": ["a"]}]})
            )
            .is_empty()
        );
        let condition = |condition: serde_json::Value| {
            form(
                json!([{"name": "a", "label": "x", "input": text(), "show_if": [condition]}]),
                json!({}),
            )
        };
        assert!(
            !condition(json!({"field": "a", "is": "filled"})).is_empty(),
            "itself"
        );
        assert!(
            !condition(json!({"field": "z", "is": "filled"})).is_empty(),
            "unknown"
        );
    }

    #[test]
    fn a_quote_is_checked_like_the_nodes_it_is_made_of() {
        use serde_json::{Value, json};
        let good = json!({"type": "quote", "text": "Fine.", "title": "Good", "name": "Ann",
            "detail": "Lee & Co", "href": "https://example.org", "source": "Shortened",
            "picture": {"src": "/files/1", "alt": ""}, "rating": 5});
        let check = |node: Value| {
            let document = json!({"version": UI_VERSION, "title": "T", "body": [node]});
            UiDocument::parse(document.to_string().as_bytes(), "shop")
        };
        let parsed = check(good.clone()).expect("a quote");
        assert_eq!(
            serde_json::to_value(&parsed.body[0]).expect("written"),
            good
        );
        check(json!({"type": "quote", "text": "Fine."})).expect("words are enough");
        let long = "x".repeat(MAX_TEXT_LEN + 1);
        for (field, wrong) in [
            ("text", json!("")),
            ("text", json!(long)),
            ("name", json!(long)),
            ("detail", json!(long)),
            ("href", json!("javascript:alert(1)")),
            ("href", json!("http://example.org")),
            (
                "picture",
                json!({"src": "https://elsewhere.example/a.png", "alt": ""}),
            ),
            (
                "picture",
                json!({"src": "/files/1", "alt": "", "caption": "me"}),
            ),
            ("rating", json!(0)),
            ("rating", json!(6)),
            ("html", json!("<b>")),
        ] {
            let mut node = good.clone();
            node[field] = wrong.clone();
            assert!(check(node).is_err(), "{field}: {wrong}");
        }
    }

    #[test]
    fn a_form_is_quiet_only_when_it_says_so() {
        let mut form = Form::new("save", "Take back");
        let written = |form: &Form| serde_json::to_string(form).expect("written");
        assert!(!written(&form).contains("quiet"));
        form.quiet = true;
        assert!(written(&form).contains("\"quiet\":true"));
    }
}
