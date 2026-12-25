//! Links as a designed part holds them: one typed target, never a bare address.

use corlith_core::Identifier;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Where a link leads: exactly one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// A path of this site.
    Path(String),
    /// An `http(s)` address.
    Web(String),
    Email(String),
    Phone(String),
    /// The anchor name of a part, without `#`.
    Anchor(String),
    File(Uuid),
    Item(LinkedItem),
}

impl LinkTarget {
    /// The target as the link of a run; `None` for a file or an item, which have no address of
    /// their own.
    pub fn href(&self) -> Option<String> {
        match self {
            Self::Path(path) => Some(path.clone()),
            Self::Web(address) => Some(address.clone()),
            Self::Email(address) => Some(format!("mailto:{address}")),
            Self::Phone(number) => Some(format!(
                "tel:{}",
                number.split_whitespace().collect::<String>()
            )),
            Self::Anchor(name) => Some(format!("#{name}")),
            Self::File(_) | Self::Item(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedItem {
    pub entity_type: Identifier,
    pub id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkRel {
    Nofollow,
    Sponsored,
}

/// A link: its target, and how it is followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct LinkChoice {
    pub target: LinkTarget,
    pub new_tab: Option<bool>,
    pub rel: Option<Vec<LinkRel>>,
}

/// [`LinkChoice`] as stored: the target's key beside the others.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    web: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item: Option<LinkedItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_tab: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rel: Option<Vec<LinkRel>>,
}

impl TryFrom<Stored> for LinkChoice {
    type Error = &'static str;

    fn try_from(stored: Stored) -> Result<Self, Self::Error> {
        let mut targets = [
            stored.path.map(LinkTarget::Path),
            stored.web.map(LinkTarget::Web),
            stored.email.map(LinkTarget::Email),
            stored.phone.map(LinkTarget::Phone),
            stored.anchor.map(LinkTarget::Anchor),
            stored.file.map(LinkTarget::File),
            stored.item.map(LinkTarget::Item),
        ]
        .into_iter()
        .flatten();
        match (targets.next(), targets.next()) {
            (Some(target), None) => Ok(Self {
                target,
                new_tab: stored.new_tab,
                rel: stored.rel,
            }),
            _ => Err("a link has exactly one target"),
        }
    }
}

impl From<LinkChoice> for Stored {
    fn from(link: LinkChoice) -> Self {
        let mut stored = Self {
            new_tab: link.new_tab,
            rel: link.rel,
            ..Self::default()
        };
        match link.target {
            LinkTarget::Path(path) => stored.path = Some(path),
            LinkTarget::Web(address) => stored.web = Some(address),
            LinkTarget::Email(address) => stored.email = Some(address),
            LinkTarget::Phone(number) => stored.phone = Some(number),
            LinkTarget::Anchor(name) => stored.anchor = Some(name),
            LinkTarget::File(file) => stored.file = Some(file),
            LinkTarget::Item(item) => stored.item = Some(item),
        }
        stored
    }
}
