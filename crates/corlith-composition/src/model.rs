//! The stored shape of a composition.
//!
//! ```json
//! { "parts": [
//!   { "kind": "heading", "id": "h1", "level": 2, "text": [{ "text": "Hello" }] },
//!   { "kind": "paragraph", "id": "p1", "text": [
//!       { "text": "Read " },
//!       { "text": "this", "marks": ["strong"], "link": "/about" } ] },
//!   { "kind": "columns", "id": "c1", "columns": [
//!       { "parts": [{ "kind": "image", "id": "i1", "file": "<uuid>", "alt": "A tree" }] },
//!       { "parts": [{ "kind": "embed", "id": "e1", "entity_type": "content", "item": "<uuid>" }] } ] }
//! ] }
//! ```
//!
//! Every object refuses keys it does not declare, and `kind` must be a registered part kind:
//! nothing else is ever stored. Part ids are short lower-case identifiers the editor chooses,
//! unique within the composition (they give parts a stable identity for editing and undo).

//!
//! A field whose settings allow a design ([`crate::CompositionSettings::design`]) may also hold
//! the kinds after `group` in [`Part`], and a `design` beside `parts` ([`crate::design`]): the
//! looks, keyed by part id. The shape is `DesignedComposition` in
//! `frontend/src/types/design.ts`. Everything a design adds is optional and left out when
//! unset, so a value stored before designs existed keeps its exact bytes. Parts inside a part
//! are always in `parts`, `columns[].parts` or `items[].parts`.

use std::collections::{BTreeMap, HashSet};

use corlith_core::Identifier;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::design::{Design, OwnDesign, PartDesign};
use crate::link::{LinkChoice, LinkTarget};

/// One composition: the value of a `composition` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<Design>,
}

/// A stress mark on a [`Run`]. The first three are every field's; the others only a designed
/// field's, where its text format allows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Strong,
    Emphasis,
    Code,
    Underline,
    Strike,
    Raised,
    Lowered,
}

/// A span of inline text as stored: plain text with marks and, optionally, a link.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Only a designed field's, where its text format allows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<ColourToken>,
}

impl Run {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// An icon of the core's set, or of an installed one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IconChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    pub name: String,
}

/// One tab, panel, slide or side of a part, with the parts inside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconChoice>,
    pub parts: Vec<Part>,
}

/// A panel of an `accordion`: a [`PartItem`] that may be open at first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// Behind the title and the words of a strip ([`Part::Accordion`] with `strips`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Uuid>,
    pub parts: Vec<Part>,
}

/// How the lines of an `icon` are drawn. Without motion the drawing is simply finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draws {
    pub when: DrawStart,
    /// Milliseconds; not for `scroll`, which goes with the reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
    /// Each time it comes into view, not once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<bool>,
    /// Its surface is tinted from the start, or once its lines are there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled: Option<DrawFill>,
}

/// An entry of an `icon_list`. Without an icon it has the core's mark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IconItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconChoice>,
    pub text: Vec<Run>,
}

/// A picture of a `gallery`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub id: String,
    pub file: Uuid,
    pub alt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<Vec<Run>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
}

/// The picture of an `image` on one of the site's devices and those narrower.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmallPicture {
    pub file: Uuid,
    /// The device's name. One the site does not have shows the picture nowhere.
    pub on: String,
}

/// One of the two pictures of a `compare`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compared {
    pub file: Uuid,
    pub alt: String,
    pub label: String,
}

/// A place on a `map`, in millionths of a degree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapPlace {
    pub name: String,
    pub latitude: i64,
    pub longitude: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A row of a `chart`. The colour is a value of the property table (`text_colour`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartRow {
    pub label: String,
    pub value: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Value>,
}

/// Where a `video` comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum VideoSource {
    Own { file: Uuid },
    Outside { outside: VideoSite, code: String },
}

/// What a `countdown` shows when its time has come.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Afterwards {
    Hide(Yes),
    Text(Vec<Run>),
    Link(LinkChoice),
}

/// Only `true`: a flag that is left out when it is not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "bool", into = "bool")]
pub struct Yes;

impl From<Yes> for bool {
    fn from(_: Yes) -> Self {
        true
    }
}

impl TryFrom<bool> for Yes {
    type Error = &'static str;

    fn try_from(value: bool) -> Result<Self, Self::Error> {
        value.then_some(Self).ok_or("only `true`, or left out")
    }
}

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident { $($word:ident),+ })+) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($word),+ }
    )+};
}

words! {
    /// The theme's colours, by the names the table of properties has (`colours`). Words take no
    /// other colour: these are a fixed set of classes, so a page needs no sheet for them.
    ColourToken { Text, Muted, Background, Surface, Accent, AccentText, Link }
    VideoSite { Youtube, Vimeo, Dailymotion }
    /// The line the words of a `shape_text` follow.
    TextLine { Wave, Arc, Circle, Straight, Oval, Spiral }
    Tone { Information, Success, Warning, Error }
    FlipTurn { Sideways, Upwards }
    PanelSide { Start, End }
    ProgressForm { Bar, Ring, HalfRing }
    TimeUnit { Days, Hours, Minutes, Seconds }
    ChartForm { Pie, Ring, Bars }
    SiteShows { Logo, Name, Slogan }
    /// How the entries of a listing stand: one below the other, cards in rows, or along a line.
    /// `Ticker`: moving past in one line, with a button that stops it.
    ListingLayout { List, Cards, Timeline, Ticker }
    DrawStart { Seen, Load, Hover, Scroll }
    DrawFill { Before, After }
    /// What an entry of a listing shows: the first picture of the item, its title, date and author,
    /// everything else the listing shows of it (`text`), and a link "Read more".
    EntryPart { Picture, Title, Date, Author, Text, More }
    /// How later entries are reached: page after page, or more below those there are.
    ListingPages { Numbered, More }
    /// How a menu marks the page shown and the link pointed at: a line under it, or a field of colour.
    MenuMark { Line, Filled }
    WordChange { Typed, Faded, Slid }
}

/// A key that must be there, though it may be `null`.
fn nullable<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u8>, D::Error> {
    Option::deserialize(from)
}

/// One column of a `columns` part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub parts: Vec<Part>,
}

/// One part, by kind. Inline text (`text`, `items`, `caption`, table cells) is a list of runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Part {
    Paragraph {
        id: String,
        text: Vec<Run>,
    },
    Heading {
        id: String,
        /// 0 (designed fields only): a heading's look without a heading's meaning.
        level: u8,
        text: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
    },
    List {
        id: String,
        #[serde(default)]
        ordered: bool,
        items: Vec<Vec<Run>>,
        /// The mark before every entry.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
    },
    Quote {
        id: String,
        text: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        citation: Option<String>,
    },
    Code {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<Identifier>,
        /// Shown above it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_name: Option<String>,
        /// Whether its lines are numbered, and whether a button copies it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        numbers: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copies: Option<bool>,
    },
    Separator {
        id: String,
        /// Words in the middle of the line, and an icon before them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
    },
    Image {
        id: String,
        file: Uuid,
        alt: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        caption: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opens_large: Option<bool>,
        /// Another picture on small screens, of the same thing: `alt` is for both.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        small: Option<SmallPicture>,
    },
    File {
        id: String,
        file: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    Embed {
        id: String,
        entity_type: Identifier,
        item: Uuid,
    },
    Table {
        id: String,
        #[serde(default)]
        header: bool,
        rows: Vec<Vec<Vec<Run>>>,
    },
    Columns {
        id: String,
        columns: Vec<Column>,
    },
    Group {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        parts: Vec<Part>,
    },
    // The kinds only a designed field may hold, in the order of the contract.
    Box {
        id: String,
        parts: Vec<Part>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
    },
    Spacer {
        id: String,
    },
    Button {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon_after: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        second_text: Option<String>,
    },
    Icon {
        id: String,
        icon: IconChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
        /// Its lines are drawn, one along another.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draws: Option<Draws>,
    },
    IconList {
        id: String,
        items: Vec<IconItem>,
    },
    Video {
        id: String,
        source: VideoSource,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        captions: Option<Uuid>,
        #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
        repeats: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plays_itself: Option<bool>,
        /// Goes on in a corner of the window once it plays and is scrolled past.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corner: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opens_large: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<i64>,
    },
    Audio {
        id: String,
        file: Uuid,
        title: String,
    },
    ShapeText {
        id: String,
        text: String,
        line: TextLine,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reversed: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkChoice>,
    },
    Notice {
        id: String,
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        text: Vec<Run>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        closes: Option<bool>,
    },
    Tabs {
        id: String,
        label: String,
        items: Vec<PartItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_side: Option<bool>,
        /// The titles on a ring round what is open; beside one another on narrower screens.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ring: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folds_on: Option<String>,
    },
    Accordion {
        id: String,
        items: Vec<Panel>,
        #[serde(deserialize_with = "nullable")]
        level: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        one_open: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        questions: Option<bool>,
        /// Strips beside one another, of which the open one is wide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strips: Option<bool>,
    },
    Slides {
        id: String,
        label: String,
        items: Vec<PartItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arrows: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dots: Option<bool>,
        #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
        repeats: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plays_every: Option<i64>,
        /// Slides beside one another, and other numbers of them by device.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        across: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        across_on: Option<BTreeMap<String, i64>>,
    },
    Flip {
        id: String,
        items: Vec<PartItem>,
        turns: FlipTurn,
    },
    SidePanel {
        id: String,
        button: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
        side: PanelSide,
        label: String,
        parts: Vec<Part>,
    },
    Hint {
        id: String,
        text: String,
        parts: Vec<Part>,
    },
    Counter {
        id: String,
        from: i64,
        to: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decimals: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time: Option<i64>,
    },
    Progress {
        id: String,
        value: i64,
        label: String,
        form: ProgressForm,
    },
    Rating {
        id: String,
        value: i64,
        of: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Countdown {
        id: String,
        until: String,
        units: Vec<TimeUnit>,
        then: Afterwards,
    },
    Chart {
        id: String,
        form: ChartForm,
        title: String,
        rows: Vec<ChartRow>,
    },
    Gallery {
        id: String,
        items: Vec<Picture>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opens_large: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_first: Option<i64>,
    },
    Compare {
        id: String,
        before: Compared,
        after: Compared,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<i64>,
    },
    Map {
        id: String,
        places: Vec<MapPlace>,
        zoom: i64,
    },
    Listing {
        id: String,
        listing: Identifier,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<i64>,
        /// How the entries stand; as the listing itself shows them when unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layout: Option<ListingLayout>,
        /// Cards side by side where there is room.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        across: Option<i64>,
        /// What each entry shows, in this order; what the listing itself shows when unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shows: Option<Vec<EntryPart>>,
        /// How the entries after the first are reached; not at all when unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pages: Option<ListingPages>,
        /// What is said when there is nothing to show, instead of the listing's own words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
    },
    Menu {
        id: String,
        menu: Identifier,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        down: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button_on: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        marked: Option<MenuMark>,
    },
    Terms {
        id: String,
        vocabulary: Identifier,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        counts: Option<bool>,
    },
    Search {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        behind_icon: Option<bool>,
    },
    Trail {
        id: String,
        /// Between two pages, instead of a stroke.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        between: Option<IconChoice>,
        /// Before the first page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<IconChoice>,
    },
    Site {
        id: String,
        shows: SiteShows,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        links_home: Option<bool>,
    },
    Item {
        id: String,
        field: Identifier,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
    },
    /// What a plugin shows here: one of its pieces, with the settings filled in for it, and
    /// the page's own parts inside it where the piece holds some.
    Piece {
        id: String,
        plugin: Identifier,
        name: Identifier,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        settings: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parts: Option<Vec<Part>>,
    },
    ChangingText {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        words: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        how: WordChange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
        #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
        repeats: Option<bool>,
    },
}

impl Part {
    /// The part's kind name.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Paragraph { .. } => "paragraph",
            Self::Heading { .. } => "heading",
            Self::List { .. } => "list",
            Self::Quote { .. } => "quote",
            Self::Code { .. } => "code",
            Self::Separator { .. } => "separator",
            Self::Image { .. } => "image",
            Self::File { .. } => "file",
            Self::Embed { .. } => "embed",
            Self::Table { .. } => "table",
            Self::Columns { .. } => "columns",
            Self::Group { .. } => "group",
            Self::Box { .. } => "box",
            Self::Spacer { .. } => "spacer",
            Self::Button { .. } => "button",
            Self::Icon { .. } => "icon",
            Self::IconList { .. } => "icon_list",
            Self::Video { .. } => "video",
            Self::Audio { .. } => "audio",
            Self::ShapeText { .. } => "shape_text",
            Self::Notice { .. } => "notice",
            Self::Tabs { .. } => "tabs",
            Self::Accordion { .. } => "accordion",
            Self::Slides { .. } => "slides",
            Self::Flip { .. } => "flip",
            Self::SidePanel { .. } => "side_panel",
            Self::Hint { .. } => "hint",
            Self::Counter { .. } => "counter",
            Self::Progress { .. } => "progress",
            Self::Rating { .. } => "rating",
            Self::Countdown { .. } => "countdown",
            Self::Chart { .. } => "chart",
            Self::Gallery { .. } => "gallery",
            Self::Compare { .. } => "compare",
            Self::Map { .. } => "map",
            Self::Listing { .. } => "listing",
            Self::Menu { .. } => "menu",
            Self::Terms { .. } => "terms",
            Self::Search { .. } => "search",
            Self::Trail { .. } => "trail",
            Self::Site { .. } => "site",
            Self::Item { .. } => "item",
            Self::Piece { .. } => "piece",
            Self::ChangingText { .. } => "changing_text",
        }
    }

    /// The part's id.
    pub fn id(&self) -> &str {
        match self {
            Self::Paragraph { id, .. }
            | Self::Heading { id, .. }
            | Self::List { id, .. }
            | Self::Quote { id, .. }
            | Self::Code { id, .. }
            | Self::Separator { id, .. }
            | Self::Image { id, .. }
            | Self::File { id, .. }
            | Self::Embed { id, .. }
            | Self::Table { id, .. }
            | Self::Columns { id, .. }
            | Self::Group { id, .. }
            | Self::Box { id, .. }
            | Self::Spacer { id }
            | Self::Button { id, .. }
            | Self::Icon { id, .. }
            | Self::IconList { id, .. }
            | Self::Video { id, .. }
            | Self::Audio { id, .. }
            | Self::ShapeText { id, .. }
            | Self::Notice { id, .. }
            | Self::Tabs { id, .. }
            | Self::Accordion { id, .. }
            | Self::Slides { id, .. }
            | Self::Flip { id, .. }
            | Self::SidePanel { id, .. }
            | Self::Hint { id, .. }
            | Self::Counter { id, .. }
            | Self::Progress { id, .. }
            | Self::Rating { id, .. }
            | Self::Countdown { id, .. }
            | Self::Chart { id, .. }
            | Self::Gallery { id, .. }
            | Self::Compare { id, .. }
            | Self::Map { id, .. }
            | Self::Listing { id, .. }
            | Self::Menu { id, .. }
            | Self::Terms { id, .. }
            | Self::Search { id, .. }
            | Self::Trail { id, .. }
            | Self::Site { id, .. }
            | Self::Item { id, .. }
            | Self::Piece { id, .. }
            | Self::ChangingText { id, .. } => id,
        }
    }

    /// The lists of parts directly inside this one, in order: one for each column or item.
    pub fn slots(&self) -> Vec<&Vec<Part>> {
        match self {
            Self::Columns { columns, .. } => columns.iter().map(|column| &column.parts).collect(),
            Self::Group { parts, .. }
            | Self::Box { parts, .. }
            | Self::SidePanel { parts, .. }
            | Self::Hint { parts, .. }
            | Self::Piece {
                parts: Some(parts), ..
            } => vec![parts],
            Self::Tabs { items, .. } | Self::Slides { items, .. } | Self::Flip { items, .. } => {
                items.iter().map(|item| &item.parts).collect()
            }
            Self::Accordion { items, .. } => items.iter().map(|item| &item.parts).collect(),
            _ => Vec::new(),
        }
    }

    /// [`slots`](Self::slots), to change them.
    pub fn slots_mut(&mut self) -> Vec<&mut Vec<Part>> {
        match self {
            Self::Columns { columns, .. } => {
                columns.iter_mut().map(|column| &mut column.parts).collect()
            }
            Self::Group { parts, .. }
            | Self::Box { parts, .. }
            | Self::SidePanel { parts, .. }
            | Self::Hint { parts, .. }
            | Self::Piece {
                parts: Some(parts), ..
            } => vec![parts],
            Self::Tabs { items, .. } | Self::Slides { items, .. } | Self::Flip { items, .. } => {
                items.iter_mut().map(|item| &mut item.parts).collect()
            }
            Self::Accordion { items, .. } => items.iter_mut().map(|item| &mut item.parts).collect(),
            _ => Vec::new(),
        }
    }

    /// The parts directly inside this one (containers only).
    pub fn children(&self) -> Vec<&Part> {
        self.slots().into_iter().flatten().collect()
    }

    /// The ids of this part's own items (tabs, panels, slides, sides, pictures).
    pub fn item_ids(&self) -> Vec<&str> {
        match self {
            Self::Tabs { items, .. } | Self::Slides { items, .. } | Self::Flip { items, .. } => {
                items.iter().map(|item| item.id.as_str()).collect()
            }
            Self::Accordion { items, .. } => items.iter().map(|item| item.id.as_str()).collect(),
            Self::IconList { items, .. } => items.iter().map(|item| item.id.as_str()).collect(),
            Self::Gallery { items, .. } => items.iter().map(|item| item.id.as_str()).collect(),
            _ => Vec::new(),
        }
    }

    /// Every run list of this part (not of the parts inside it).
    pub fn inline(&self) -> Vec<&[Run]> {
        match self {
            Self::Paragraph { text, .. }
            | Self::Heading { text, .. }
            | Self::Quote { text, .. }
            | Self::Notice { text, .. }
            | Self::Countdown {
                then: Afterwards::Text(text),
                ..
            } => vec![text.as_slice()],
            Self::List { items, .. } => items.iter().map(Vec::as_slice).collect(),
            Self::IconList { items, .. } => items.iter().map(|item| item.text.as_slice()).collect(),
            Self::Image { caption, .. } => vec![caption.as_slice()],
            Self::Gallery { items, .. } => items
                .iter()
                .filter_map(|item| item.caption.as_deref())
                .collect(),
            Self::Table { rows, .. } => rows.iter().flatten().map(Vec::as_slice).collect(),
            _ => Vec::new(),
        }
    }

    /// The link of the part as a whole (links in its text are in its runs).
    pub fn link(&self) -> Option<&LinkChoice> {
        match self {
            Self::Heading { link, .. }
            | Self::Image { link, .. }
            | Self::Box { link, .. }
            | Self::Button { link, .. }
            | Self::Icon { link, .. }
            | Self::ShapeText { link, .. } => link.as_ref(),
            Self::Countdown {
                then: Afterwards::Link(link),
                ..
            } => Some(link),
            _ => None,
        }
    }

    /// This part without the link of the whole.
    fn unlink(&mut self) {
        match self {
            Self::Heading { link, .. }
            | Self::Image { link, .. }
            | Self::Box { link, .. }
            | Self::Button { link, .. }
            | Self::Icon { link, .. }
            | Self::ShapeText { link, .. } => *link = None,
            Self::Countdown { then, .. } if matches!(then, Afterwards::Link(_)) => {
                *then = Afterwards::Hide(Yes);
            }
            _ => {}
        }
    }

    /// The files this part itself shows or links (`(id, shown as an image)`).
    fn files(&self) -> Vec<(Uuid, bool)> {
        let mut out = match self {
            Self::Image { file, small, .. } => std::iter::once(*file)
                .chain(small.as_ref().map(|small| small.file))
                .map(|file| (file, true))
                .collect(),
            Self::File { file, .. } | Self::Audio { file, .. } => vec![(*file, false)],
            Self::Video {
                source,
                picture,
                captions,
                ..
            } => {
                let own = match source {
                    VideoSource::Own { file } => Some((*file, false)),
                    VideoSource::Outside { .. } => None,
                };
                own.into_iter()
                    .chain(picture.map(|file| (file, true)))
                    .chain(captions.map(|file| (file, false)))
                    .collect()
            }
            Self::Gallery { items, .. } => items.iter().map(|item| (item.file, true)).collect(),
            Self::Accordion { items, .. } => {
                let pictures = items.iter().filter_map(|item| item.picture);
                pictures.map(|file| (file, true)).collect()
            }
            Self::Compare { before, after, .. } => vec![(before.file, true), (after.file, true)],
            _ => Vec::new(),
        };
        if let Some(LinkTarget::File(file)) = self.link().map(|link| &link.target) {
            out.push((*file, false));
        }
        out
    }
}

impl Composition {
    /// A composition of `parts` without a design.
    pub fn plain(parts: Vec<Part>) -> Self {
        Self {
            parts,
            design: None,
        }
    }

    /// Parse a stored or submitted value (strict: unknown kinds and keys refused; a value
    /// nested deeper than [`MAX_JSON_DEPTH`](crate::MAX_JSON_DEPTH) is not even parsed, so no
    /// caller recurses through a hostile tree). A design of an older version is brought up to
    /// this one, and one of a newer version is kept as it is and not understood
    /// ([`crate::versions`]).
    pub fn from_value(value: &Value) -> Option<Self> {
        if json_depth_exceeds(value, crate::MAX_JSON_DEPTH) {
            return None;
        }
        serde_json::from_value(crate::versions::open(value)?.into_owned()).ok()
    }

    /// Every part, depth first, with its depth (1 for a part directly in the composition).
    pub fn walk(&self) -> Vec<(&Part, u8)> {
        fn visit<'a>(parts: &'a [Part], depth: u8, out: &mut Vec<(&'a Part, u8)>) {
            for part in parts {
                out.push((part, depth));
                for slot in part.slots() {
                    visit(slot, depth.saturating_add(1), out);
                }
            }
        }
        let mut out = Vec::new();
        visit(&self.parts, 1, &mut out);
        out
    }

    /// The items embedded or linked anywhere in the composition (`(entity type, id)`), in
    /// order: what an author must be allowed to view, and what is resolved for each viewer.
    pub fn embeds(&self) -> Vec<(&Identifier, Uuid)> {
        self.walk()
            .into_iter()
            .filter_map(|(part, _)| match part {
                Part::Embed {
                    entity_type, item, ..
                } => Some((entity_type, *item)),
                other => match other.link().map(|link| &link.target) {
                    Some(LinkTarget::Item(item)) => Some((&item.entity_type, item.id)),
                    _ => None,
                },
            })
            .collect()
    }

    /// The files shown or linked anywhere in the composition (`(id, shown as an image)`), the
    /// pictures behind parts included, whether the design is shown or not.
    pub fn files(&self) -> Vec<(Uuid, bool)> {
        let mut out: Vec<(Uuid, bool)> = self
            .walk()
            .into_iter()
            .flat_map(|(part, _)| part.files())
            .collect();
        if let Some(design) = &self.design {
            out.extend(design.files());
        }
        out
    }

    /// This composition without the embeds `keep` refuses, at any depth, and without links to
    /// the items it refuses (the linked part stays).
    pub fn retain_embeds(&mut self, keep: &dyn Fn(Uuid) -> bool) {
        fn unlink(parts: &mut [Part], keep: &dyn Fn(Uuid) -> bool) {
            for part in parts {
                if let Some(LinkTarget::Item(item)) = part.link().map(|link| &link.target)
                    && !keep(item.id)
                {
                    part.unlink();
                }
                for slot in part.slots_mut() {
                    unlink(slot, keep);
                }
            }
        }
        self.retain(&|part, _| match part {
            Part::Embed { item, .. } => keep(*item),
            _ => true,
        });
        unlink(&mut self.parts, keep);
    }

    /// This composition without the parts `keep` refuses, at any depth, each with the parts
    /// inside it and their entries in the design. `keep` gets a part's own entry; in a
    /// translation that follows the original's design there is none until
    /// [`follow`](Self::follow) has put it in.
    pub fn retain(&mut self, keep: &dyn Fn(&Part, Option<&PartDesign>) -> bool) {
        fn visit(
            parts: &mut Vec<Part>,
            entries: &BTreeMap<String, PartDesign>,
            keep: &dyn Fn(&Part, Option<&PartDesign>) -> bool,
        ) -> bool {
            let before = parts.len();
            parts.retain(|part| keep(part, entries.get(part.id())));
            let mut removed = parts.len() != before;
            for slot in parts.iter_mut().flat_map(Part::slots_mut) {
                removed |= visit(slot, entries, keep);
            }
            removed
        }
        let none = BTreeMap::new();
        let entries = match &self.design {
            Some(Design::Own(own)) => own.parts.as_ref().unwrap_or(&none),
            _ => &none,
        };
        if visit(&mut self.parts, entries, keep) {
            self.drop_orphans();
        }
    }

    /// Remove the design's entries of parts that are not here (any more).
    pub fn drop_orphans(&mut self) {
        let ids: HashSet<String> = self
            .walk()
            .into_iter()
            .map(|(part, _)| part.id().to_owned())
            .collect();
        if let Some(Design::Own(own)) = &mut self.design
            && let Some(entries) = &mut own.parts
        {
            entries.retain(|id, _| ids.contains(id));
        }
    }

    /// A translation that follows the original's design, with that design in it: the entries of
    /// the parts it has. Any other composition stays as it is.
    pub fn follow(&mut self, original: &OwnDesign) {
        if matches!(self.design, Some(Design::Followed(_))) {
            self.design = Some(Design::Own(original.clone()));
            self.drop_orphans();
        }
    }
}

/// Whether `value` is nested deeper than `limit`, counted without recursion.
pub(crate) fn json_depth_exceeds(value: &serde_json::Value, limit: usize) -> bool {
    use serde_json::Value;
    let mut stack = vec![(value, 1_usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        match value {
            Value::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|item| (item, depth + 1))),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_shape_is_closed_and_walks_in_order() {
        let (file, item) = (Uuid::now_v7(), Uuid::now_v7());
        let value = json!({ "parts": [
            { "kind": "heading", "id": "h", "level": 2, "text": [{ "text": "Hi" }] },
            { "kind": "columns", "id": "c", "columns": [
                { "parts": [{ "kind": "image", "id": "i", "file": file, "alt": "A" }] },
                { "parts": [{ "kind": "group", "id": "g", "parts": [
                    { "kind": "embed", "id": "e", "entity_type": "content", "item": item }
                ] }] }
            ] },
            { "kind": "separator", "id": "s" }
        ] });
        let mut composition = Composition::from_value(&value).expect("valid");
        let walked: Vec<(&str, u8)> = composition
            .walk()
            .into_iter()
            .map(|(part, depth)| (part.id(), depth))
            .collect();
        assert_eq!(
            walked,
            [("h", 1), ("c", 1), ("i", 2), ("g", 2), ("e", 3), ("s", 1)]
        );
        assert_eq!(composition.files(), [(file, true)]);
        assert_eq!(composition.embeds().len(), 1);
        assert_eq!(
            serde_json::to_value(&composition).expect("json"),
            value,
            "round trips exactly"
        );
        composition.retain_embeds(&|_| false);
        assert!(composition.embeds().is_empty());

        let mut deep = json!({ "kind": "separator", "id": "s" });
        for level in 0..30 {
            deep = json!({ "kind": "group", "id": format!("g{level}"), "parts": [deep] });
        }
        assert!(Composition::from_value(&json!({ "parts": [deep] })).is_none());
        for bad in [
            json!({ "parts": [{ "kind": "script", "id": "x" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [], "html": "<b>" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [{ "text": "a", "class": "x" }] }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": "<b>a</b>" }] }),
            json!({ "parts": [{ "kind": "embed", "id": "x", "entity_type": "Bad Type", "item": item }] }),
            json!({ "parts": [], "style": "x" }),
            json!([{ "kind": "separator", "id": "x" }]),
        ] {
            assert!(Composition::from_value(&bad).is_none(), "{bad}");
        }
    }
}
