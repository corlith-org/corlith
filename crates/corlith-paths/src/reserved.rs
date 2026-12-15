//! The path prefixes that belong to the site itself, so no alias or redirect may take them.
//!
//! The list is **derived from the router** ([`Reserved::from_routes`]): the first segment of
//! every route any module declares (`/admin`, `/login`, `/content`, `/plugins`, …) plus the
//! paths mounted beside the routes (the asset prefix, the health check). It cannot drift from
//! the routes: a module that adds a route reserves its first segment by doing so. A route
//! whose first segment is a capture (`/{slug}`) would match every path, so it reserves
//! everything.
//!
//! The check compares the first segment *as an alias would be cleaned*, transliterated and
//! lower-cased, so `/ADMIN`, `/Admin/` or `/ΑDMIN` (with a Greek capital alpha) are refused
//! like `/admin`.

use std::collections::BTreeSet;

use crate::slug::clean_segment;

/// The reserved first segments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reserved {
    /// Cleaned and transliterated first segments.
    segments: BTreeSet<String>,
    /// As written (for messages and documentation).
    raw: BTreeSet<String>,
    /// A route captures its first segment: every path is reserved.
    everything: bool,
}

/// The first segment of a route template, or `None` for the root route `/`.
fn first_segment(template: &str) -> Option<&str> {
    template
        .trim_start_matches('/')
        .split('/')
        .next()
        .filter(|segment| !segment.is_empty())
}

impl Reserved {
    /// The prefixes of `routes` (route templates such as `/admin/content/{type}`).
    pub fn from_routes<'a>(routes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut reserved = Self::default();
        for route in routes {
            reserved.add(route);
        }
        reserved
    }

    /// Reserve the first segment of `route`.
    pub fn add(&mut self, route: &str) {
        let Some(segment) = first_segment(route) else {
            return;
        };
        if segment.starts_with('{') {
            self.everything = true;
            return;
        }
        self.raw.insert(segment.to_owned());
        // Characters an alias cannot hold (`.` in `/robots.txt`) make the segment
        // unreachable by an alias; it is still recorded as written for redirects.
        self.segments.insert(clean_segment(segment, true));
        self.segments.insert(segment.to_lowercase());
    }

    /// The reserved first segments, as the routes write them.
    pub fn prefixes(&self) -> impl Iterator<Item = &str> {
        self.raw.iter().map(String::as_str)
    }

    /// Whether every path is reserved (a route captures its first segment).
    pub fn everything(&self) -> bool {
        self.everything
    }

    /// The reserved first segment `path` (a canonical or alias path) starts with, if any.
    /// The root itself (`/`) is always reserved: it is the front page. So is every first
    /// segment starting with a dot (`/.well-known`, `/.env`): protocols trust the site's
    /// answers there (ACME HTTP-01 follows redirects to other hosts, password managers open
    /// `/.well-known/change-password`), so no alias or redirect may take one (tenth review
    /// A14).
    pub fn reserved_by(&self, path: &str) -> Option<String> {
        let Some(segment) = first_segment(path) else {
            return Some(String::new());
        };
        if self.everything || segment.starts_with('.') {
            return Some(segment.to_owned());
        }
        let lowered = segment.to_lowercase();
        let cleaned = clean_segment(segment, true);
        let found = self.segments.contains(&lowered)
            || (!cleaned.is_empty() && self.segments.contains(&cleaned));
        found.then(|| segment.to_owned())
    }

    pub fn is_reserved(&self, path: &str) -> bool {
        self.reserved_by(path).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_segments_of_routes_are_reserved() {
        let reserved = Reserved::from_routes([
            "/",
            "/admin",
            "/admin/content/{type}",
            "/login",
            "/forgot-password",
            "/plugin-assets/{id}/{version}/{*path}",
            "/robots.txt",
        ]);
        for path in [
            "/admin",
            "/admin/x",
            "/ADMIN",
            "/Admin/",
            "/\u{391}DMIN",
            "/login",
            "/forgot-password",
            "/plugin-assets",
            "/robots.txt",
            "/",
            "",
        ] {
            assert!(reserved.is_reserved(path), "{path}");
        }
        for path in ["/about", "/administrivia", "/logins", "/robots"] {
            assert!(!reserved.is_reserved(path), "{path}");
        }
        assert!(!reserved.everything());
        assert_eq!(reserved.prefixes().count(), 5);
        let all = Reserved::from_routes(["/{slug}"]);
        assert!(all.everything() && all.is_reserved("/anything"));
    }
}
