//! The fixed vocabulary a theme chooses from: zones, arrangements and page kinds.
//!
//! A theme never ships markup or components. Corlith's own components render every page;
//! a theme only names which of these zones its pages have and which arrangement each kind
//! of page uses, and styles the result.

use serde::{Deserialize, Serialize};

/// An area of a public page that pieces can be placed into. The page's own content is
/// always there and is not a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    /// A band above everything (a site notice).
    Announcement,
    /// The top of the page: the site's name and logo by default.
    Header,
    /// The main navigation: the `main` menu by default.
    Navigation,
    /// A wide area between the navigation and the content.
    Feature,
    /// Inside the main area, before the page's content.
    BeforeContent,
    /// Inside the main area, after the page's content.
    AfterContent,
    /// A sidebar at the start (left in left-to-right languages).
    SidebarStart,
    /// A sidebar at the end.
    SidebarEnd,
    /// The bottom of the page: the `footer` menu and the site's name by default.
    Footer,
}

impl Zone {
    /// Every zone, in page order.
    pub const ALL: [Zone; 9] = [
        Zone::Announcement,
        Zone::Header,
        Zone::Navigation,
        Zone::Feature,
        Zone::BeforeContent,
        Zone::AfterContent,
        Zone::SidebarStart,
        Zone::SidebarEnd,
        Zone::Footer,
    ];

    /// The identifier (as in manifests, documents and the page contract).
    pub fn name(self) -> &'static str {
        match self {
            Zone::Announcement => "announcement",
            Zone::Header => "header",
            Zone::Navigation => "navigation",
            Zone::Feature => "feature",
            Zone::BeforeContent => "before_content",
            Zone::AfterContent => "after_content",
            Zone::SidebarStart => "sidebar_start",
            Zone::SidebarEnd => "sidebar_end",
            Zone::Footer => "footer",
        }
    }

    /// The label site builders see.
    pub fn label(self) -> &'static str {
        match self {
            Zone::Announcement => "Announcement",
            Zone::Header => "Header",
            Zone::Navigation => "Navigation",
            Zone::Feature => "Feature",
            Zone::BeforeContent => "Before content",
            Zone::AfterContent => "After content",
            Zone::SidebarStart => "Start sidebar",
            Zone::SidebarEnd => "End sidebar",
            Zone::Footer => "Footer",
        }
    }

    pub fn parse(name: &str) -> Option<Zone> {
        Zone::ALL.into_iter().find(|zone| zone.name() == name)
    }

    /// Whether the zone is a sidebar (shown only by arrangements that have it).
    pub fn is_sidebar(self) -> bool {
        matches!(self, Zone::SidebarStart | Zone::SidebarEnd)
    }
}

/// How a page's main area is laid out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrangement {
    /// One column.
    #[default]
    Single,
    /// A sidebar at the start, then the content.
    SidebarStart,
    /// The content, then a sidebar at the end.
    SidebarEnd,
    /// Sidebars on both sides.
    TwoSidebars,
}

impl Arrangement {
    pub const ALL: [Arrangement; 4] = [
        Arrangement::Single,
        Arrangement::SidebarStart,
        Arrangement::SidebarEnd,
        Arrangement::TwoSidebars,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Arrangement::Single => "single",
            Arrangement::SidebarStart => "sidebar_start",
            Arrangement::SidebarEnd => "sidebar_end",
            Arrangement::TwoSidebars => "two_sidebars",
        }
    }

    /// Whether this arrangement shows `zone` (every zone that is not a sidebar always).
    pub fn shows(self, zone: Zone) -> bool {
        match zone {
            Zone::SidebarStart => {
                matches!(self, Arrangement::SidebarStart | Arrangement::TwoSidebars)
            }
            Zone::SidebarEnd => matches!(self, Arrangement::SidebarEnd | Arrangement::TwoSidebars),
            _ => true,
        }
    }
}

/// The kinds of public page, each of which a theme gives an arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    /// The front page.
    Home,
    /// An item's page (and its live preview).
    Item,
    /// A term's page.
    Term,
    /// A listing's page.
    Listing,
    /// The search page.
    Search,
    /// Error pages (not found, access denied, server errors).
    Error,
    /// Sign-in, sign-up and password pages. The theme's stylesheets are never loaded on
    /// them (see `docs/ARCHITECTURE.md`, "Themes").
    Account,
}

impl PageKind {
    pub const ALL: [PageKind; 7] = [
        PageKind::Home,
        PageKind::Item,
        PageKind::Term,
        PageKind::Listing,
        PageKind::Search,
        PageKind::Error,
        PageKind::Account,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PageKind::Home => "home",
            PageKind::Item => "item",
            PageKind::Term => "term",
            PageKind::Listing => "listing",
            PageKind::Search => "search",
            PageKind::Error => "error",
            PageKind::Account => "account",
        }
    }

    pub fn parse(name: &str) -> Option<PageKind> {
        PageKind::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The page kind of a page component (`Site/Home` → home, `Auth/Login` → account,
    /// `Error` → error); `None` for pages no theme applies to (the admin).
    pub fn of_component(component: &str) -> Option<PageKind> {
        match component {
            "Site/Home" => Some(PageKind::Home),
            "Site/Entity" | "Site/Preview" | "Site/Card" | "Site/Plugin" | "Site/Account" => {
                Some(PageKind::Item)
            }
            "Site/Term" => Some(PageKind::Term),
            "Site/Listing" => Some(PageKind::Listing),
            "Site/Search" => Some(PageKind::Search),
            "Error" | "Site/Closed" => Some(PageKind::Error),
            _ if component.starts_with("Auth/") => Some(PageKind::Account),
            _ => None,
        }
    }

    /// Whether the theme's own stylesheets apply on this kind of page. Account pages take
    /// the same sheets as the rest of the site, so sign-in matches the public look.
    pub fn themed_styles(self) -> bool {
        true
    }

    /// Whether a page's own design sheets apply. Account pages keep the site theme and skip
    /// designs, so a designed page cannot restyle the credential form.
    pub fn design_styles(self) -> bool {
        self != PageKind::Account
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for zone in Zone::ALL {
            assert_eq!(Zone::parse(zone.name()), Some(zone));
            let json = serde_json::to_value(zone).expect("serialises");
            assert_eq!(json, zone.name());
        }
        for kind in PageKind::ALL {
            assert_eq!(PageKind::parse(kind.name()), Some(kind));
        }
        for arrangement in Arrangement::ALL {
            let json = serde_json::to_value(arrangement).expect("serialises");
            assert_eq!(json, arrangement.name());
        }
        assert_eq!(Zone::parse("content"), None);
    }

    #[test]
    fn arrangements_show_their_sidebars_only() {
        assert!(!Arrangement::Single.shows(Zone::SidebarStart));
        assert!(!Arrangement::Single.shows(Zone::SidebarEnd));
        assert!(Arrangement::SidebarStart.shows(Zone::SidebarStart));
        assert!(!Arrangement::SidebarStart.shows(Zone::SidebarEnd));
        assert!(Arrangement::TwoSidebars.shows(Zone::SidebarEnd));
        assert!(Arrangement::Single.shows(Zone::Footer));
    }

    #[test]
    fn page_kinds_of_components() {
        assert_eq!(PageKind::of_component("Site/Home"), Some(PageKind::Home));
        assert_eq!(PageKind::of_component("Site/Preview"), Some(PageKind::Item));
        assert_eq!(
            PageKind::of_component("Auth/Login"),
            Some(PageKind::Account)
        );
        assert_eq!(PageKind::of_component("Error"), Some(PageKind::Error));
        assert_eq!(
            PageKind::of_component("Site/Listing"),
            Some(PageKind::Listing)
        );
        assert_eq!(
            PageKind::of_component("Site/Search"),
            Some(PageKind::Search)
        );
        assert_eq!(PageKind::of_component("Admin/Dashboard"), None);
        assert_eq!(PageKind::of_component("Admin/Plugins/Page"), None);
        assert!(PageKind::Account.themed_styles());
        assert!(PageKind::Home.themed_styles());
        assert!(!PageKind::Account.design_styles());
        assert!(PageKind::Home.design_styles());
    }
}
