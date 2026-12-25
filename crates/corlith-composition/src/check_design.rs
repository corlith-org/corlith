//! The design itself: entries that belong to parts, names, anchors, conditions, motion, and
//! every look held to the table of properties (`crates/corlith-design/properties.json`): the
//! areas of the kind, the properties an area takes, their values, states and devices.
//!
//! A design that is switched off is checked like any other: it can be switched on again.
//! Problems name the part, and the key they are at when it is a known one.

use std::collections::{BTreeMap, HashMap, HashSet};

use corlith_core::{Identifier, Message, Text, msg};
use corlith_design::{Property, Table};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::check::{Limits, clean_text, id_ok, is_anchor, is_name};
use crate::check_kinds::{Teller, limit};
use crate::design::{
    AreaStyles, Design, Edge, OwnDesign, PageDesign, PartConditions, PartDesign, PartMotion,
    PartScroll, PlacedLook, STATES, StateLook,
};
use crate::model::Composition;
use crate::versions;

/// Bounds of single values of a design; what bounds it as a whole is in the table
/// ([`corlith_design::Table::limit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesignLimits;

impl DesignLimits {
    /// Characters of a part's name in the structure list.
    pub const NAME_CHARS: usize = 128;
    /// Roles or languages of one condition.
    pub const CHOICES: usize = 50;
}

/// Anchor names that would shadow what the page's scripts read from `window` or `document`, or
/// take an id Corlith's own pages use. An element's id becomes a global name.
const RESERVED: &[&str] = &[
    "about",
    "alert",
    "all",
    "anchors",
    "app",
    "body",
    "caches",
    "children",
    "close",
    "closed",
    "config",
    "confirm",
    "console",
    "content",
    "cookie",
    "crypto",
    "customElements",
    "data",
    "design",
    "document",
    "domain",
    "embeds",
    "event",
    "external",
    "fetch",
    "find",
    "focus",
    "forms",
    "frames",
    "global",
    "head",
    "history",
    "images",
    "inertia",
    "length",
    "links",
    "location",
    "main",
    "module",
    "name",
    "navigation",
    "navigator",
    "open",
    "opener",
    "origin",
    "page",
    "parent",
    "performance",
    "plugins",
    "print",
    "process",
    "prompt",
    "react",
    "referrer",
    "require",
    "root",
    "screen",
    "scripts",
    "scroll",
    "self",
    "status",
    "stop",
    "title",
    "top",
    "undefined",
    "url",
    "vite",
    "window",
];
/// Beginnings kept for Corlith's own ids.
const RESERVED_STARTS: &[&str] = &[
    "corlith-", "corlith_", "design-", "part-", "result-", "step-up",
];

/// Whether `name` is kept from being an anchor name.
pub fn is_reserved_anchor(name: &str) -> bool {
    RESERVED.contains(&name) || RESERVED_STARTS.iter().any(|start| name.starts_with(start))
}

/// The keys of `value` (all of them optional in `T`) that make it no `T`: with the known ones
/// their name, for the others nothing.
fn bad_keys<T: DeserializeOwned>(value: &Value, known: &[&'static str]) -> Vec<&'static str> {
    let Some(map) = value.as_object() else {
        return vec![""];
    };
    let mut out: Vec<&'static str> = map
        .iter()
        .filter(|(key, value)| {
            let alone = Map::from_iter([((*key).clone(), (*value).clone())]);
            serde_json::from_value::<T>(Value::Object(alone)).is_err()
        })
        .map(|(key, _)| {
            known
                .iter()
                .find(|name| *name == key)
                .copied()
                .unwrap_or("")
        })
        .collect();
    out.dedup();
    out
}

const PART_KEYS: [&str; 14] = [
    "name",
    "anchor",
    "element",
    "label",
    "hide_on",
    "motion",
    "scroll",
    "tilts",
    "conditions",
    "loads",
    "pattern",
    "edges",
    "shared",
    "styles",
];

fn join(path: &str, key: &str) -> String {
    match (path, key) {
        ("", key) => key.to_owned(),
        (path, "") => path.to_owned(),
        (path, key) => format!("{path}.{key}"),
    }
}

/// Where the areas in `styles` go wrong.
fn malformed_styles(styles: &Value, out: &mut Vec<String>) {
    let Some(areas) = styles.as_object() else {
        out.push("styles".to_owned());
        return;
    };
    for (area, styles) in areas {
        let path = join("styles", if is_name(area) { area } else { "" });
        malformed_area(styles, &path, out);
    }
}

fn malformed_area(styles: &Value, path: &str, out: &mut Vec<String>) {
    let known = ["base", "at", "hover", "focus", "active", "selected"];
    for key in bad_keys::<AreaStyles>(styles, &known) {
        let path = join(path, key);
        let state = styles.get(key).filter(|_| STATES.contains(&key));
        match state {
            Some(state) if state.is_object() => {
                out.extend(
                    bad_keys::<StateLook>(state, &["at"])
                        .into_iter()
                        .map(|key| join(&path, key)),
                );
            }
            _ => out.push(path),
        }
    }
}

/// Where a design that does not parse goes wrong.
pub(crate) fn malformed(design: &Value) -> Vec<Text> {
    let bad = |at: &str| -> Text { msg!("composition-design-bad", at = at).into() };
    let Some(map) = design.as_object() else {
        return vec![bad("design")];
    };
    if versions::of_design(design).is_none() {
        return vec![bad("design.version")];
    }
    if map.contains_key("follow") {
        // Nothing but its two keys may be there, and `true` alone.
        return vec![bad("design.follow")];
    }
    let mut out = Vec::new();
    for (key, value) in map {
        match key.as_str() {
            "version" => {}
            "off" => {
                if value != &Value::Bool(true) {
                    out.push(bad("design.off"));
                }
            }
            "page" => {
                for key in bad_keys::<PageDesign>(
                    value,
                    &[
                        "frame",
                        "hide_title",
                        "reading_bar",
                        "to_top",
                        "snaps",
                        "dots",
                        "styles",
                    ],
                ) {
                    let mut inner = Vec::new();
                    if key == "styles"
                        && let Some(styles) = value.get(key)
                    {
                        malformed_area(styles, "styles", &mut inner);
                    }
                    if inner.is_empty() {
                        inner.push(key.to_owned());
                    }
                    out.extend(inner.iter().map(|at| bad(&join("design.page", at))));
                }
            }
            "parts" => {
                let Some(entries) = value.as_object() else {
                    out.push(bad("design.parts"));
                    continue;
                };
                for (id, entry) in entries {
                    let entry_path = join("design.parts", if id_ok(id) { id } else { "" });
                    for key in bad_keys::<PartDesign>(entry, &PART_KEYS) {
                        let mut inner = Vec::new();
                        if key == "styles"
                            && let Some(styles) = entry.get(key)
                        {
                            malformed_styles(styles, &mut inner);
                        }
                        if inner.is_empty() {
                            inner.push(key.to_owned());
                        }
                        out.extend(inner.iter().map(|at| bad(&join(&entry_path, at))));
                    }
                }
            }
            _ => out.push(bad("design")),
        }
    }
    if out.is_empty() {
        out.push(bad("design"));
    }
    out.dedup();
    out
}

/// The entries of `design` that do not have the shape they have in `written`.
pub(crate) fn misshapen(
    design: &Value,
    written: &Value,
    same: &dyn Fn(&Value, &Value) -> bool,
) -> Vec<Text> {
    let bad = |at: &str| -> Text { msg!("composition-design-bad", at = at).into() };
    let mut out: Vec<Text> = design
        .get("parts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(id, entry)| {
            let written = written.get("parts").and_then(|parts| parts.get(*id));
            !written.is_some_and(|written| same(entry, written))
        })
        .map(|(id, _)| bad(&join("design.parts", if id_ok(id) { id } else { "" })))
        .collect();
    for key in ["off", "page"] {
        if let Some(value) = design.get(key)
            && !written.get(key).is_some_and(|written| same(value, written))
        {
            out.push(bad(&join("design", key)));
        }
    }
    if out.is_empty() {
        out.push(bad("design"));
    }
    out
}

/// One area's looks against the table. `takes` are the sets of properties the area takes;
/// nothing for a piece's own area, which its package declares. Gives how many values are set.
fn check_area(
    table: &Table,
    styles: &AreaStyles,
    path: &str,
    takes: Option<&[String]>,
    say: &mut dyn FnMut(Message),
) -> usize {
    let mut devices: HashSet<&str> = HashSet::new();
    let mut values = 0;
    for placed in styles.looks() {
        let at = join(path, &placed.path());
        if let Some(device) = placed.device {
            if !is_name(device) || device == "wide" {
                say(msg!("composition-design-device", at = at.as_str()));
            }
            devices.insert(device);
        }
        values += placed.look.len();
        check_look(table, placed, &at, takes, say);
    }
    if devices.len() > limit("devices") {
        say(msg!(
            "composition-design-devices",
            at = path,
            max = limit("devices")
        ));
    }
    values
}

fn check_look(
    table: &Table,
    placed: PlacedLook<'_>,
    path: &str,
    takes: Option<&[String]>,
    say: &mut dyn FnMut(Message),
) {
    let takes = |property: &Property| {
        takes.is_none_or(|sets| property.takers.iter().any(|taker| sets.contains(taker)))
    };
    for (name, value) in placed.look {
        let Some(property) = table.property(name) else {
            say(msg!("composition-design-property", at = path));
            continue;
        };
        let at = join(path, &property.name);
        if !takes(property) {
            say(msg!("composition-design-not-taken", at = at));
        } else if placed.state.is_some() && !property.states {
            say(msg!("composition-design-state", at = at));
        } else if placed.state == Some("focus") && !property.focus {
            say(msg!("composition-design-focus", at = at));
        } else if table.declaration(property, value).is_err() {
            say(msg!("composition-design-value", at = at));
        }
    }
}

fn check_conditions(conditions: &PartConditions, tell: &mut Teller<'_>) {
    if conditions == &PartConditions::default() {
        // Nobody could tell whether it was meant to keep someone out.
        (tell.say)(msg!("composition-design-condition-empty"));
    }
    if let Some(roles) = &conditions.roles {
        tell.count("conditions.roles", roles.len(), 1, DesignLimits::CHOICES);
        tell.once("conditions.roles", roles);
        let fine = roles
            .iter()
            .all(|role| Identifier::new(role.as_str()).is_ok());
        tell.name("conditions.roles", fine);
    }
    if let Some(languages) = &conditions.languages {
        let at = "conditions.languages";
        tell.count(at, languages.len(), 1, DesignLimits::CHOICES);
        tell.once(at, languages);
        tell.name(at, languages.iter().all(|language| is_language(language)));
    }
    let mut moment =
        |at: &str, text: &Option<String>| text.as_deref().and_then(|text| tell.moment(at, text));
    let from = moment("conditions.from", &conditions.from);
    let until = moment("conditions.until", &conditions.until);
    if let (Some(from), Some(until)) = (from, until)
        && until <= from
    {
        (tell.say)(msg!("composition-kind-order", at = "conditions.until"));
    }
}

/// A language tag: `fr`, `pt-BR`.
fn is_language(tag: &str) -> bool {
    let mut subtags = tag.split('-');
    let first = subtags.next().unwrap_or_default();
    tag.len() <= 35
        && (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_lowercase())
        && subtags.all(|tag| {
            (1..=8).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

fn check_devices(at: &str, devices: Option<&Vec<String>>, tell: &mut Teller<'_>) {
    if let Some(devices) = devices {
        // The wide screen may be named here too.
        tell.count(at, devices.len(), 0, limit("devices") + 1);
        tell.once(at, devices);
        tell.name(at, devices.iter().all(|device| is_name(device)));
    }
}

fn check_motion(motion: &PartMotion, tell: &mut Teller<'_>) {
    let most = |name: &str| (0, i64::from(Table::core().limit(name)));
    let time = most("motion_ms");
    tell.name("motion.name", is_name(&motion.name));
    tell.number("motion.time", motion.time, time);
    tell.number("motion.delay", motion.delay, time);
    tell.number("motion.each", motion.each, most("motion_each_ms"));
    check_devices("motion.not_on", motion.not_on.as_ref(), tell);
}

fn check_scroll(table: &Table, scroll: &PartScroll, tell: &mut Teller<'_>) {
    let known = |use_for: &str, name: &Option<String>| {
        name.as_ref()
            .is_none_or(|name| table.has_drawing(use_for, name))
    };
    tell.name("scroll.follows", known("follows", &scroll.follows));
    tell.name("scroll.leaves", known("leaves", &scroll.leaves));
    tell.number("scroll.strength", scroll.strength, (1, 3));
    check_devices("scroll.not_on", scroll.not_on.as_ref(), tell);
}

/// The problems of `design`, the design of `composition`.
pub(crate) fn check(composition: &Composition, design: &Design) -> Vec<Text> {
    let own = match design {
        Design::Own(own) => own,
        Design::Followed(_) => return Vec::new(),
        Design::Newer(_) => return vec![msg!("composition-design-newer").into()],
    };
    let table = Table::core();
    let mut problems: Vec<Text> = Vec::new();
    let mut page_values = 0;

    if let Some(styles) = own.page.as_ref().and_then(|page| page.styles.as_ref()) {
        let mut say = |problem: Message| {
            problems.push(
                problem
                    .arg("place", "page")
                    .arg("index", 0)
                    .arg("kind", "")
                    .into(),
            );
        };
        let takes = table.kinds.get("page").and_then(|areas| areas.get("self"));
        let takes = takes.map_or(&[][..], Vec::as_slice);
        let values = check_area(table, styles, "styles", Some(takes), &mut say);
        check_moving("page", "self", styles, "styles", &mut say);
        if values > limit("declarations_part") {
            say(msg!(
                "composition-design-values-part",
                max = limit("declarations_part")
            ));
        }
        page_values += values;
    }

    let parts: HashMap<&str, (usize, &str)> = composition
        .walk()
        .into_iter()
        .enumerate()
        .map(|(index, (part, _))| (part.id(), (index + 1, part.kind())))
        .collect();
    let none = BTreeMap::new();
    let mut anchors: HashSet<&str> = HashSet::new();
    for (id, entry) in own.parts.as_ref().unwrap_or(&none) {
        let Some((index, kind)) = parts.get(id.as_str()).copied() else {
            let id = if id_ok(id) { id.as_str() } else { "?" };
            problems.push(msg!("composition-design-no-part", id = id).into());
            continue;
        };
        let mut say = |problem: Message| {
            problems.push(
                problem
                    .arg("place", "part")
                    .arg("index", index)
                    .arg("kind", kind)
                    .into(),
            );
        };
        page_values += check_entry(table, kind, entry, &mut say);
        if let Some(anchor) = &entry.anchor {
            if !is_anchor(anchor) {
                say(msg!(
                    "composition-design-anchor",
                    max = Limits::ANCHOR_CHARS
                ));
            } else if is_reserved_anchor(anchor) {
                say(msg!("composition-design-anchor-reserved"));
            } else if !anchors.insert(anchor) {
                say(msg!("composition-design-anchor-twice"));
            }
        }
    }
    if page_values > limit("declarations_page") {
        problems.push(
            msg!(
                "composition-design-values-page",
                max = limit("declarations_page")
            )
            .into(),
        );
    }
    if problems.is_empty() {
        problems.extend(check_sheet(table, own));
    }
    problems
}

/// Report `at` of an entry whose kind of part does not take it.
fn only_for(tell: &mut Teller<'_>, at: &str, takes: bool) {
    if !takes {
        (tell.say)(msg!("composition-design-not-taken", at = at));
    }
}

/// One part's entry, its anchor aside. Gives how many values its looks set.
fn check_entry(
    table: &Table,
    kind: &str,
    entry: &PartDesign,
    say: &mut dyn FnMut(Message),
) -> usize {
    let mut tell = Teller { say };
    if entry.name.as_ref().is_some_and(|name| {
        name.chars().count() > DesignLimits::NAME_CHARS || !clean_text(name, false)
    }) {
        (tell.say)(msg!(
            "composition-kind-text-long",
            at = "name",
            max = DesignLimits::NAME_CHARS
        ));
    }
    tell.short("label", entry.label.as_ref());
    check_devices("hide_on", entry.hide_on.as_ref(), &mut tell);
    if let Some(motion) = &entry.motion {
        check_motion(motion, &mut tell);
    }
    if let Some(scroll) = &entry.scroll {
        check_scroll(table, scroll, &mut tell);
    }
    if let Some(conditions) = &entry.conditions {
        check_conditions(conditions, &mut tell);
    }
    if entry.loads.is_some() {
        only_for(&mut tell, "loads", kind == "image");
    }
    if let Some(pattern) = &entry.pattern {
        let most = |name: &str| i64::from(table.limit(name));
        only_for(&mut tell, "pattern", kind == "separator");
        tell.name("pattern.name", table.has_drawing("patterns", &pattern.name));
        let heights = (most("pattern_height_min"), most("pattern_height_max"));
        tell.number("pattern.height", Some(pattern.height), heights);
        let weights = (1, most("pattern_weight_max"));
        tell.number("pattern.weight", Some(pattern.weight), weights);
    }
    if let Some(edges) = &entry.edges {
        only_for(&mut tell, "edges", matches!(kind, "box" | "group"));
        for (at, edge) in [("edges.top", &edges.top), ("edges.bottom", &edges.bottom)] {
            let known = |edge: &Edge| table.has_drawing("edges", &edge.shape);
            tell.name(at, edge.as_ref().is_none_or(known));
        }
    }
    if let Some(shared) = &entry.shared {
        tell.count("shared", shared.len(), 0, limit("shared"));
        tell.once("shared", shared);
        tell.name("shared", shared.iter().all(|name| is_name(name)));
    }
    let Some(styles) = &entry.styles else {
        return 0;
    };
    tell.count("styles", styles.len(), 0, limit("areas"));
    let areas = table.kinds.get(kind);
    let mut values = 0;
    for (area, styles) in styles {
        let takes = areas.and_then(|areas| areas.get(area));
        if takes.is_none() && !(kind == "piece" && is_name(area)) {
            (tell.say)(msg!("composition-design-area", at = "styles"));
            continue;
        }
        let path = join("styles", area);
        values += check_area(table, styles, &path, takes.map(Vec::as_slice), tell.say);
        check_moving(kind, area, styles, &path, tell.say);
    }
    if values > limit("declarations_part") {
        (tell.say)(msg!(
            "composition-design-values-part",
            max = limit("declarations_part")
        ));
    }
    values
}

/// What moves by itself in `styles`, the styles of `area` of a part of `kind` (`page` for the page
/// itself): one film or slideshow, and only behind a whole part that holds others, on every
/// screen. Its pause button would have no place in the others.
fn check_moving(
    kind: &str,
    area: &str,
    styles: &AreaStyles,
    path: &str,
    say: &mut dyn FnMut(Message),
) {
    for placed in styles.looks() {
        let layers = placed.look.get("background").and_then(Value::as_array);
        let layers = layers.map_or(&[][..], Vec::as_slice);
        let films: Vec<&Value> = layers.iter().filter_map(|one| one.get("film")).collect();
        let slideshows = layers.iter().filter(|one| one.get("slideshow").is_some());
        let count = films.len() + slideshows.count();
        if count == 0 {
            continue;
        }
        let at = join(&join(path, &placed.path()), "background");
        let whole = area == "self" && placed.state.is_none() && placed.device.is_none();
        if !whole || !matches!(kind, "box" | "group" | "columns") {
            say(msg!("composition-design-moving-place", at = at.as_str()));
        }
        if count > 1 {
            say(msg!("composition-design-moving-one", at = at.as_str()));
        }
        for film in films {
            let second = |key: &str| film.get(key).and_then(Value::as_f64);
            if second("end").is_some_and(|end| end <= second("start").unwrap_or(0.0)) {
                say(msg!("composition-kind-order", at = join(&at, "film.end")));
            }
        }
    }
}

/// Whether the design compiles, and to a sheet within its limit. The devices are Corlith's own:
/// a site's may be others, so what is served is measured again.
fn check_sheet(table: &Table, own: &OwnDesign) -> Option<Text> {
    let design = serde_json::to_value(own).unwrap_or(Value::Null);
    match corlith_design::compile(table, &design, &table.devices) {
        Ok(compiled) if compiled.css.len() <= limit("sheet_bytes") => None,
        _ => Some(
            msg!(
                "composition-design-sheet",
                max = limit("sheet_bytes") / 1024
            )
            .into(),
        ),
    }
}
