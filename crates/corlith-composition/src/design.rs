//! The design stored beside a composition's parts (docs/design/page-designer.md, section 3).
//!
//! Words, pictures, links and structure are content and stay in `parts`; `design` holds looks,
//! keyed by part id, and conditions. A [`Look`]'s properties and values are not types here:
//! `crates/corlith-design/properties.json` is the only place a property is defined, and
//! [`crate::check`] holds every value to it.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::model::Yes;
use crate::versions;

/// Property name → value, as the table of properties defines them.
pub type Look = Map<String, Value>;
/// Device name → what differs on it.
pub type PerDevice = BTreeMap<String, Look>;

/// The states after the plain look.
pub const STATES: [&str; 4] = ["hover", "focus", "active", "selected"];

/// `design`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
// One for a composition, never in a list: a box would save nothing.
#[allow(clippy::large_enum_variant)]
pub enum Design {
    /// A translation shown with the original's design.
    Followed(FollowedDesign),
    Own(OwnDesign),
    /// Stored by a newer Corlith: kept as it is, drawn as "design off", never saved over.
    Newer(Value),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FollowedDesign {
    pub version: u32,
    pub follow: Yes,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnDesign {
    pub version: u32,
    /// "Show without design": kept, and not drawn. Conditions still apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<Yes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageDesign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<BTreeMap<String, PartDesign>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    Theme,
    FullWidth,
    Blank,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageDesign {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_title: Option<bool>,
    /// A line at the top of the window that fills as the page is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_bar: Option<bool>,
    /// The button back to the top; the site's ([`ToTop`]) when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_top: Option<ToTop>,
    /// Scrolling comes to rest at the beginning of a box at the top of the page when it is near.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snaps: Option<bool>,
    /// A list of those boxes at the side of the window, a dot each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dots: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<AreaStyles>,
}

/// The button that leads back to the top of a page, once the page has been scrolled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToTop {
    None,
    Arrow,
    Words,
    /// An arrow in a ring that fills as the page is read.
    Ring,
}

impl ToTop {
    /// Its name, unless there is none to be.
    pub fn shown(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Arrow => Some("arrow"),
            Self::Words => Some("words"),
            Self::Ring => Some("ring"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxElement {
    Div,
    Section,
    Header,
    Footer,
    Article,
    Aside,
    Nav,
    Main,
}

/// The design of one part.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartDesign {
    /// Shown in the structure list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<BoxElement>,
    /// Read by screen readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_on: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<PartMotion>,
    /// What it does as the reader scrolls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll: Option<PartScroll>,
    /// Leans towards the mouse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilts: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<PartConditions>,
    /// When the picture of an `image` is loaded; left out, Corlith decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loads: Option<Loads>,
    /// The line of a divider, drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<LinePattern>,
    /// The upper and lower edge of a box or a group, drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<Edges>,
    /// Shared styles of the site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<Vec<String>>,
    /// By area (`self`, and the areas the table lists for the kind).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<BTreeMap<String, AreaStyles>>,
}

/// A drawing repeated along a line: its name (`drawings.patterns` of the table), and its height
/// and the weight of its strokes in whole pixels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinePattern {
    pub name: String,
    pub height: i64,
    pub weight: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Edge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Edge>,
}

/// When a picture is loaded: before others, or when it comes near the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Loads {
    First,
    Late,
}

/// A shape in the colour of what is beside the part, over the part's edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// `drawings.edges` of the table.
    pub shape: String,
    /// Start and end changed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turned: Option<Yes>,
    /// Filled where it would be open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverted: Option<Yes>,
    /// Over what is in the part, not under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_front: Option<Yes>,
}

/// Who sees a part: all must hold, decided by the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartConditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionStart {
    Seen,
    Load,
}

/// One of the core's effects; times in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartMotion {
    pub name: String,
    pub when: MotionStart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_on: Option<Vec<String>>,
}

/// Movement tied to the scrolling of the page: names of the core's own (`drawings.follows` and
/// `drawings.leaves` of the table). A browser without scroll timelines leaves the part still.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartScroll {
    /// While it passes through the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<String>,
    /// As it goes out at the top, and only so far that it can still be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaves: Option<String>,
    /// 1 (little) to 3; 2 when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_on: Option<Vec<String>>,
}

/// The looks of one area: plain, by device and by state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaStyles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Look>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<PerDevice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover: Option<StateLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<StateLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<StateLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<StateLook>,
}

/// The look in one state, and what differs in it by device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StateLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<PerDevice>,
    #[serde(flatten)]
    pub look: Look,
}

/// One look, and where it is.
#[derive(Debug, Clone, Copy)]
pub struct PlacedLook<'a> {
    pub state: Option<&'static str>,
    pub device: Option<&'a str>,
    pub look: &'a Look,
}

impl PlacedLook<'_> {
    /// `base`, `at.phone`, `hover`, `hover.at.phone`. A device name that is not a name is
    /// left out, so that a message never repeats it.
    pub fn path(&self) -> String {
        let device = self.device.map(|device| {
            if crate::check::is_name(device) {
                format!("at.{device}")
            } else {
                "at".to_owned()
            }
        });
        match (self.state, device) {
            (None, None) => "base".to_owned(),
            (None, Some(device)) => device,
            (Some(state), None) => state.to_owned(),
            (Some(state), Some(device)) => format!("{state}.{device}"),
        }
    }
}

impl AreaStyles {
    /// The states that are set, in their fixed order.
    pub fn states(&self) -> impl Iterator<Item = (&'static str, &StateLook)> {
        STATES
            .into_iter()
            .zip([&self.hover, &self.focus, &self.active, &self.selected])
            .filter_map(|(name, look)| Some((name, look.as_ref()?)))
    }

    /// Every look of the area.
    pub fn looks(&self) -> Vec<PlacedLook<'_>> {
        fn devices<'a>(
            state: Option<&'static str>,
            at: Option<&'a PerDevice>,
            out: &mut Vec<PlacedLook<'a>>,
        ) {
            out.extend(at.into_iter().flatten().map(|(device, look)| PlacedLook {
                state,
                device: Some(device),
                look,
            }));
        }
        let mut out = Vec::new();
        out.extend(self.base.as_ref().map(|look| PlacedLook {
            state: None,
            device: None,
            look,
        }));
        devices(None, self.at.as_ref(), &mut out);
        for (state, look) in self.states() {
            out.push(PlacedLook {
                state: Some(state),
                device: None,
                look: &look.look,
            });
            devices(Some(state), look.at.as_ref(), &mut out);
        }
        out
    }
}

impl OwnDesign {
    /// A design that says nothing: what an ordinary composition gets when it is designed.
    pub fn empty() -> Self {
        Self {
            version: versions::CURRENT,
            ..Self::default()
        }
    }

    /// The entry of part `id`.
    pub fn part(&self, id: &str) -> Option<&PartDesign> {
        self.parts.as_ref()?.get(id)
    }

    fn areas(&self) -> impl Iterator<Item = &AreaStyles> {
        let page = self.page.iter().filter_map(|page| page.styles.as_ref());
        let parts = self
            .parts
            .iter()
            .flat_map(BTreeMap::values)
            .filter_map(|part| part.styles.as_ref())
            .flat_map(BTreeMap::values);
        page.chain(parts)
    }
}

impl Design {
    pub fn own(&self) -> Option<&OwnDesign> {
        match self {
            Self::Own(own) => Some(own),
            _ => None,
        }
    }

    /// The files behind parts, with whether each must be an image: pictures, films with the
    /// pictures in their place, and those of slideshows. In a design of a newer version they are
    /// found by their keys, so that they stay counted as used.
    pub fn files(&self) -> Vec<(Uuid, bool)> {
        let id = |value: &Value| value.as_str().and_then(|id| Uuid::parse_str(id).ok());
        let mut stack: Vec<&Value> = match self {
            Self::Followed(_) => Vec::new(),
            Self::Own(own) => own
                .areas()
                .flat_map(AreaStyles::looks)
                .flat_map(|placed| placed.look.values())
                .collect(),
            Self::Newer(value) => vec![value],
        };
        stack.reverse();
        let mut out = Vec::new();
        while let Some(value) = stack.pop() {
            match value {
                Value::Array(values) => stack.extend(values.iter().rev()),
                Value::Object(map) => {
                    out.extend(map.get("file").and_then(id).map(|file| (file, true)));
                    if let Some(Value::Object(film)) = map.get("film") {
                        out.extend(film.get("file").and_then(id).map(|file| (file, false)));
                        out.extend(film.get("picture").and_then(id).map(|file| (file, true)));
                    }
                    if let Some(Value::Object(slideshow)) = map.get("slideshow") {
                        let files = slideshow.get("files").and_then(Value::as_array);
                        out.extend(
                            files
                                .into_iter()
                                .flatten()
                                .filter_map(id)
                                .map(|f| (f, true)),
                        );
                    }
                    let further = map.iter().rev();
                    stack.extend(
                        further
                            .filter(|(key, _)| !matches!(key.as_str(), "film" | "slideshow"))
                            .map(|(_, value)| value),
                    );
                }
                _ => {}
            }
        }
        out
    }

    /// Whether part `id` has conditions. This is the one key of a design that every version
    /// keeps where it is (`parts.<id>.conditions`), so that going back to an older Corlith
    /// never shows a part to people it was kept from.
    pub fn has_conditions(&self, id: &str) -> bool {
        match self {
            Self::Followed(_) => false,
            Self::Own(own) => own.part(id).is_some_and(|part| part.conditions.is_some()),
            Self::Newer(value) => value
                .get("parts")
                .and_then(|parts| parts.get(id)?.get("conditions"))
                .is_some_and(|conditions| !conditions.is_null()),
        }
    }
}

impl<'de> Deserialize<'de> for Design {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let value = Value::deserialize(from)?;
        match versions::of_design(&value) {
            Some(version) if version > versions::CURRENT => Ok(Self::Newer(value)),
            Some(versions::CURRENT) => if value.get("follow").is_some() {
                serde_json::from_value(value).map(Self::Followed)
            } else {
                serde_json::from_value(value).map(Self::Own)
            }
            .map_err(D::Error::custom),
            _ => Err(D::Error::custom("not a version of a design")),
        }
    }
}
