//! The contents of the kinds only designed fields hold. Text, links and ids are checked with
//! every other part's ([`crate::check`]); here is what each kind asks of its own values.
//!
//! Problems name the key they are at, never what was in it.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use corlith_core::{Message, msg};
use serde_json::Value;

use crate::check::{Limits, clean_text, id_ok, is_name, short_ok};
use crate::link::LinkChoice;
use crate::model::{IconChoice, ListingLayout, Part, VideoSource};

/// A limit of the table of properties (`limits` in `properties.json`), the one place the limits of
/// a design are.
pub(crate) fn limit(name: &str) -> usize {
    corlith_design::Table::core().limit(name) as usize
}

/// The limits a number has from two names of the table.
fn range(least: &str, most: &str) -> (i64, i64) {
    let table = corlith_design::Table::core();
    (table.limit(least).into(), table.limit(most).into())
}

/// Bounds of single values of the kinds designs add; what bounds a design as a whole is in the
/// table ([`corlith_design::Table::limit`]). Values "in thousandths" are whole numbers: 1500 is
/// 1.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindLimits;

impl KindLimits {
    /// A counter's and a chart's numbers, in thousandths (a million million).
    pub const NUMBER: i64 = 1_000_000_000_000_000;
    /// A full per cent, in thousandths.
    pub const PERCENT: i64 = 100_000;
    /// The highest mark of a rating, in thousandths.
    pub const RATING: i64 = 10_000;
    /// The longest a counter runs, in milliseconds.
    pub const COUNT_TIME: i64 = 10_000;
    /// Seconds into a video.
    pub const VIDEO_SECONDS: i64 = 86_400;
    /// Groups of one picture.
    pub const GROUPS: usize = 20;
    /// Entries a listing or gallery shows at first.
    pub const SHOWN: i64 = 50;
    /// Cards of a listing in a row.
    pub const ACROSS: i64 = 6;
    /// Characters of a video's code at the site it is on.
    pub const CODE_CHARS: usize = 64;
    /// Tabs on a ring.
    pub const ON_RING: usize = 8;
}

/// Reports problems of one part.
pub(crate) struct Teller<'a> {
    pub say: &'a mut dyn FnMut(Message),
}

impl Teller<'_> {
    /// Text that must be there: 1 to 512 characters, not only spaces.
    fn needed(&mut self, at: &str, text: &str) {
        if text.trim().is_empty() || !short_ok(text) {
            (self.say)(msg!(
                "composition-kind-text-needed",
                at = at,
                max = Limits::SHORT_CHARS
            ));
        }
    }

    pub fn short(&mut self, at: &str, text: Option<&String>) {
        if text.is_some_and(|text| !short_ok(text)) {
            (self.say)(msg!(
                "composition-kind-text-long",
                at = at,
                max = Limits::SHORT_CHARS
            ));
        }
    }

    pub fn number(&mut self, at: &str, value: Option<i64>, (min, max): (i64, i64)) {
        if value.is_some_and(|value| !(min..=max).contains(&value)) {
            (self.say)(msg!(
                "composition-kind-number",
                at = at,
                min = min,
                max = max
            ));
        }
    }

    pub fn count(&mut self, at: &str, count: usize, min: usize, max: usize) {
        if !(min..=max).contains(&count) {
            (self.say)(msg!(
                "composition-kind-count",
                at = at,
                min = min,
                max = max
            ));
        }
    }

    pub fn name(&mut self, at: &str, fine: bool) {
        if !fine {
            (self.say)(msg!("composition-kind-name", at = at));
        }
    }

    pub fn once<T: Ord>(&mut self, at: &str, values: &[T]) {
        if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
            (self.say)(msg!("composition-kind-twice", at = at));
        }
    }

    /// The moment `text` names (RFC 3339).
    pub fn moment(&mut self, at: &str, text: &str) -> Option<DateTime<Utc>> {
        let moment = moment(text);
        if moment.is_none() {
            (self.say)(msg!("composition-kind-time", at = at));
        }
        moment
    }

    fn icon(&mut self, icon: Option<&IconChoice>) {
        if let Some(icon) = icon {
            self.name(
                "icon",
                is_icon(&icon.name) && icon.set.as_deref().is_none_or(is_icon),
            );
        }
    }

    fn items(&mut self, count: usize) {
        self.count("items", count, 1, limit("items"));
    }

    /// What a picture shows, for people who cannot see it.
    fn picture(&mut self, alt: &str) {
        if alt.trim().is_empty() || !short_ok(alt) {
            (self.say)(msg!("composition-part-image-alt"));
        }
    }

    fn item(&mut self, title: &str, icon: Option<&IconChoice>) {
        self.needed("items.title", title);
        self.icon(icon);
    }

    fn level(&mut self, level: Option<u8>) {
        self.number("level", level.map(i64::from), (1, 6));
    }

    fn link(&mut self, link: Option<&LinkChoice>) {
        if let Some(rel) = link.and_then(|link| link.rel.as_ref()) {
            self.once("link.rel", rel);
        }
    }
}

/// The moment `text` names, in the form dates are stored in: RFC 3339, years 1 to 9999.
pub fn moment(text: &str) -> Option<DateTime<Utc>> {
    if text.len() > 40 || !text.is_ascii() {
        return None;
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|moment| moment.with_timezone(&Utc))
}

/// The name of an icon or of a set of icons.
fn is_icon(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Whether `value` is a colour of the property table.
fn is_colour(value: &Value) -> bool {
    let table = corlith_design::Table::core();
    table
        .property("text_colour")
        .is_some_and(|property| table.declaration(property, value).is_ok())
}

/// Whether every text in `value` is free of control characters but line breaks and tabs.
fn clean_json(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::String(text) if !clean_text(text, true) => return false,
            Value::Array(values) => stack.extend(values),
            Value::Object(map) => {
                if map.keys().any(|key| !clean_text(key, false)) {
                    return false;
                }
                stack.extend(map.values());
            }
            _ => {}
        }
    }
    true
}

/// The problems of `part`'s own values.
pub(crate) fn check(part: &Part, say: &mut dyn FnMut(Message)) {
    let mut tell = Teller { say };
    tell.link(part.link());
    match part {
        Part::Image { small, .. } => {
            let device = |on: &str| is_name(on) && on != "wide";
            tell.name("small.on", small.as_ref().is_none_or(|one| device(&one.on)));
        }
        Part::List { icon, .. } => tell.icon(icon.as_ref()),
        Part::Code { file_name, .. } => tell.short("file_name", file_name.as_ref()),
        Part::Separator { text, icon, .. } => {
            tell.short("text", text.as_ref());
            tell.icon(icon.as_ref());
        }
        Part::Button {
            text,
            icon,
            second_text,
            ..
        } => {
            tell.needed("text", text);
            tell.short("second_text", second_text.as_ref());
            tell.icon(icon.as_ref());
        }
        Part::Icon {
            icon, alt, draws, ..
        } => {
            let time = draws.as_ref().and_then(|draws| draws.time);
            tell.number("draws.time", time, (100, range("motion_ms", "motion_ms").1));
            tell.icon(Some(icon));
            tell.short("alt", alt.as_ref());
        }
        Part::IconList { items, .. } => {
            tell.items(items.len());
            for item in items {
                tell.icon(item.icon.as_ref());
            }
        }
        Part::Video {
            source,
            title,
            plays_itself,
            opens_large,
            corner,
            start,
            end,
            ..
        } => {
            tell.needed("title", title);
            if let VideoSource::Outside { code, .. } = source {
                tell.name(
                    "source.code",
                    (1..=KindLimits::CODE_CHARS).contains(&code.len())
                        && code
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                );
                if *plays_itself == Some(true) {
                    (tell.say)(msg!("composition-kind-plays-itself"));
                }
            }
            // Only what plays on the page can go on beside it.
            if *corner == Some(true)
                && (*opens_large == Some(true) || matches!(source, VideoSource::Outside { .. }))
            {
                (tell.say)(msg!("composition-kind-corner"));
            }
            tell.number("start", *start, (0, KindLimits::VIDEO_SECONDS));
            tell.number("end", *end, (0, KindLimits::VIDEO_SECONDS));
            if end.is_some_and(|end| end <= start.unwrap_or(0)) {
                (tell.say)(msg!("composition-kind-order", at = "end"));
            }
        }
        Part::Audio { title, .. } => tell.needed("title", title),
        Part::ShapeText { text, start, .. } => {
            tell.needed("text", text);
            tell.number("start", *start, (0, KindLimits::PERCENT));
        }
        Part::Notice { title, .. } => tell.short("title", title.as_ref()),
        Part::Tabs {
            label,
            items,
            at_side,
            ring,
            folds_on,
            ..
        } => {
            tell.needed("label", label);
            tell.items(items.len());
            if *ring == Some(true) {
                tell.count("items", items.len(), 1, KindLimits::ON_RING);
                if *at_side == Some(true) || folds_on.is_some() {
                    (tell.say)(msg!("composition-kind-ring"));
                }
            }
            for item in items {
                tell.item(&item.title, item.icon.as_ref());
            }
            tell.name("folds_on", folds_on.as_deref().is_none_or(is_name));
        }
        Part::Accordion { items, level, .. } => {
            tell.items(items.len());
            for item in items {
                tell.item(&item.title, item.icon.as_ref());
            }
            tell.level(*level);
        }
        Part::Slides {
            label,
            items,
            plays_every,
            across,
            across_on,
            ..
        } => {
            tell.needed("label", label);
            let beside = (1, KindLimits::ACROSS);
            tell.number("across", *across, beside);
            for (device, count) in across_on.iter().flatten() {
                tell.name("across_on", is_name(device));
                tell.number("across_on", Some(*count), beside);
            }
            tell.count(
                "across_on",
                across_on.as_ref().map_or(0, BTreeMap::len),
                0,
                limit("devices"),
            );
            tell.items(items.len());
            for item in items {
                tell.item(&item.title, item.icon.as_ref());
            }
            tell.number(
                "plays_every",
                *plays_every,
                range("slide_ms_min", "slide_ms_max"),
            );
        }
        Part::Flip { items, .. } => {
            tell.count("items", items.len(), 2, 2);
            for item in items {
                tell.item(&item.title, item.icon.as_ref());
            }
        }
        Part::SidePanel {
            button,
            icon,
            label,
            ..
        } => {
            tell.needed("button", button);
            tell.needed("label", label);
            tell.icon(icon.as_ref());
        }
        Part::Hint { text, .. } => tell.needed("text", text),
        Part::Counter {
            from,
            to,
            decimals,
            before,
            after,
            label,
            time,
            ..
        } => {
            let bounds = (-KindLimits::NUMBER, KindLimits::NUMBER);
            tell.number("from", Some(*from), bounds);
            tell.number("to", Some(*to), bounds);
            tell.number("decimals", *decimals, (0, 3));
            tell.short("before", before.as_ref());
            tell.short("after", after.as_ref());
            tell.short("label", label.as_ref());
            tell.number("time", *time, (0, KindLimits::COUNT_TIME));
        }
        Part::Progress { value, label, .. } => {
            tell.number("value", Some(*value), (0, KindLimits::PERCENT));
            tell.needed("label", label);
        }
        Part::Rating {
            value,
            of,
            icon,
            label,
            ..
        } => {
            tell.number("of", Some(*of), (1_000, KindLimits::RATING));
            tell.number(
                "value",
                Some(*value),
                (0, (*of).clamp(0, KindLimits::RATING)),
            );
            tell.icon(icon.as_ref());
            tell.short("label", label.as_ref());
        }
        Part::Countdown { until, units, .. } => {
            tell.moment("until", until);
            tell.count("units", units.len(), 1, 4);
            tell.once("units", units);
        }
        Part::Chart { title, rows, .. } => {
            tell.needed("title", title);
            tell.count("rows", rows.len(), 1, limit("items"));
            for row in rows {
                tell.needed("rows.label", &row.label);
                tell.number("rows.value", Some(row.value), (0, KindLimits::NUMBER));
                if row.colour.as_ref().is_some_and(|colour| !is_colour(colour)) {
                    (tell.say)(msg!("composition-kind-colour", at = "rows.colour"));
                }
            }
        }
        Part::Gallery {
            items, at_first, ..
        } => {
            tell.items(items.len());
            for item in items {
                tell.picture(&item.alt);
                if let Some(groups) = &item.groups {
                    tell.count("items.groups", groups.len(), 0, KindLimits::GROUPS);
                    tell.once("items.groups", groups);
                    for group in groups {
                        tell.needed("items.groups", group);
                    }
                }
            }
            tell.number("at_first", *at_first, (1, KindLimits::SHOWN));
        }
        Part::Compare {
            before,
            after,
            start,
            ..
        } => {
            for (at, side) in [("before", before), ("after", after)] {
                tell.picture(&side.alt);
                tell.needed(&format!("{at}.label"), &side.label);
            }
            tell.number("start", *start, (0, KindLimits::PERCENT));
        }
        Part::Map { places, zoom, .. } => {
            tell.count("places", places.len(), 1, limit("items"));
            for place in places {
                tell.needed("places.name", &place.name);
                tell.number(
                    "places.latitude",
                    Some(place.latitude),
                    (-90_000_000, 90_000_000),
                );
                tell.number(
                    "places.longitude",
                    Some(place.longitude),
                    (-180_000_000, 180_000_000),
                );
                tell.short("places.text", place.text.as_ref());
            }
            tell.number("zoom", Some(*zoom), range("zoom_min", "zoom_max"));
        }
        Part::Listing {
            limit: shown,
            layout,
            pages,
            across,
            shows,
            empty,
            ..
        } => {
            tell.number("limit", *shown, (1, KindLimits::SHOWN));
            tell.number("across", *across, (1, KindLimits::ACROSS));
            // What moves past has no pages to turn.
            tell.name(
                "pages",
                *layout != Some(ListingLayout::Ticker) || pages.is_none(),
            );
            if let Some(shows) = shows {
                // Nothing at all is no entry, and nothing is shown twice.
                tell.count("shows", shows.len(), 1, 6);
                let twice = |(at, one)| shows[..at].contains(one);
                tell.name("shows", !shows.iter().enumerate().any(twice));
            }
            tell.short("empty", empty.as_ref());
        }
        Part::Menu { button_on, .. } => {
            tell.name("button_on", button_on.as_deref().is_none_or(is_name));
        }
        Part::Trail { between, icon, .. } => {
            tell.icon(between.as_ref());
            tell.icon(icon.as_ref());
        }
        Part::Search { label, .. } => tell.short("label", label.as_ref()),
        Part::Item { level, .. } => tell.level(*level),
        Part::Piece { settings, .. } => {
            let bytes = serde_json::to_vec(settings).map_or(usize::MAX, |bytes| bytes.len());
            if bytes > limit("piece_settings_bytes") {
                (tell.say)(msg!(
                    "composition-kind-settings-large",
                    at = "settings",
                    max = limit("piece_settings_bytes")
                ));
            }
            // What each setting may hold is the package's manifest's to say.
            tell.name("settings", settings.keys().all(|key| id_ok(key)));
            if !settings.values().all(clean_json) {
                (tell.say)(msg!("composition-part-control"));
            }
        }
        Part::ChangingText {
            before,
            words,
            after,
            level,
            ..
        } => {
            tell.short("before", before.as_ref());
            tell.count("words", words.len(), 1, limit("items"));
            for word in words {
                tell.needed("words", word);
            }
            tell.short("after", after.as_ref());
            tell.level(*level);
        }
        _ => {}
    }
}
