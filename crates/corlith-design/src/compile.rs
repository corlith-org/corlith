//! A design as a stylesheet.
//!
//! Each distinct look is one class named by its content (`d-` and ten characters of the
//! SHA-256 of its rules in base 32), so parts that look the same share one class. An element
//! carries at most one such class, so looks never compete with each other and are written in
//! the order of their names: the sheet depends on the design alone, not on the order of its
//! keys. Shared styles are in the site's sheet, linked before the page's, so a part's own look
//! wins over them.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::table::{Device, Refusal, Table, dashed, is_name};

/// A compiled page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Compiled {
    pub css: String,
    /// The first 16 hex digits of the SHA-256 of `css`: the sheet's name.
    pub fingerprint: String,
    /// The class of the page itself (`design.page.styles`).
    pub page: Option<String>,
    /// Part id → area → class names, for the parts that have any.
    pub classes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// The states after the plain look, in the order they are written.
pub(crate) const STATES: [&str; 4] = ["hover", "focus", "active", "selected"];
const SELECTED: &str = "&[aria-selected=\"true\"]~,&[aria-current=\"page\"]~,&[aria-expanded=\"true\"]~,&[aria-pressed=\"true\"]~,[open] > &~";
/// The device name of screens no limit names.
const WIDE: &str = "wide";

fn object<'a>(value: &'a Value, at: &str) -> Result<&'a Map<String, Value>, Refusal> {
    value
        .as_object()
        .ok_or_else(|| Refusal::new(at, "not an object"))
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// Ten characters of base 32 (RFC 4648, lower case): fifty bits.
fn short_name(digest: &[u8; 32]) -> String {
    let bits = digest[..7]
        .iter()
        .fold(0_u64, |bits, byte| (bits << 8) | u64::from(*byte));
    (0..10)
        .map(|at| {
            let five = (bits >> (51 - 5 * at)) & 31;
            char::from(b"abcdefghijklmnopqrstuvwxyz234567"[five as usize])
        })
        .collect()
}

/// Devices in the order their rules are written: wider screens upwards, then narrower ones
/// downwards.
fn ordered(devices: &[Device]) -> Vec<(&str, String)> {
    let mut up: Vec<(u32, &str)> = Vec::new();
    let mut down: Vec<(u32, &str)> = Vec::new();
    for device in devices {
        match (device.min, device.max) {
            (Some(min), None) => up.push((min, &device.name)),
            (None, Some(max)) => down.push((max, &device.name)),
            _ => {}
        }
    }
    up.sort_unstable();
    down.sort_unstable_by(|a, b| b.cmp(a));
    up.into_iter()
        .map(|(min, name)| (name, format!("(min-width:{min}px)")))
        .chain(
            down.into_iter()
                .map(|(max, name)| (name, format!("(max-width:{max}px)"))),
        )
        .collect()
}

/// Widths of the window in pixels, both included; with neither, every width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Widths {
    pub min: Option<u32>,
    pub max: Option<u32>,
}

/// Each device's own range of widths, by its name: what "on that device alone" means.
pub fn widths(devices: &[Device]) -> Vec<(&str, Widths)> {
    let mut limits: Vec<(u32, &str)> = Vec::new();
    let mut wide_from = 0;
    for device in devices {
        if let (None, Some(max)) = (device.min, device.max) {
            wide_from = wide_from.max(max.saturating_add(1));
        }
    }
    limits.push((wide_from, WIDE));
    let mut lower: Vec<(u32, &str)> = devices
        .iter()
        .filter(|device| device.min.is_none())
        .filter_map(|device| Some((device.max?, device.name.as_str())))
        .collect();
    lower.sort_unstable();
    let mut from = 0;
    for (max, name) in lower {
        limits.push((from, name));
        from = max.saturating_add(1);
    }
    limits.extend(
        devices
            .iter()
            .filter(|device| device.max.is_none())
            .filter_map(|device| Some((device.min?, device.name.as_str()))),
    );
    limits.sort_unstable();
    limits
        .iter()
        .enumerate()
        .map(|(at, (from, name))| {
            let max = limits.get(at + 1).map(|(next, _)| next.saturating_sub(1));
            let min = Some(*from).filter(|from| *from > 0);
            (*name, Widths { min, max })
        })
        .collect()
}

/// [`widths`] as media queries, for hiding on one device.
fn ranges(devices: &[Device]) -> Vec<(&str, String)> {
    widths(devices)
        .into_iter()
        .map(|(name, Widths { min, max })| {
            let query = match (min, max) {
                (None, None) => "all".to_owned(),
                (None, Some(max)) => format!("(max-width:{max}px)"),
                (Some(min), None) => format!("(min-width:{min}px)"),
                (Some(min), Some(max)) => format!("(min-width:{min}px) and (max-width:{max}px)"),
            };
            (name, query)
        })
        .collect()
}

/// The declarations of `look`, in the table's order. `at` is left to the caller.
fn declarations(
    table: &Table,
    look: &Map<String, Value>,
    state: Option<&str>,
    focus_only: bool,
) -> Result<String, Refusal> {
    if let Some(unknown) = look
        .keys()
        .find(|name| table.property(name).is_none() && !(state.is_some() && *name == "at"))
    {
        return Err(Refusal::new(unknown.clone(), "no such property"));
    }
    let mut out = String::new();
    for property in &table.properties {
        let Some(value) = look.get(&property.name) else {
            continue;
        };
        if state.is_some() && !property.states {
            return Err(Refusal::new(
                property.name.clone(),
                "does not differ by state",
            ));
        }
        if state == Some("focus") && !property.focus {
            return Err(Refusal::new(
                property.name.clone(),
                "could hide the focus ring",
            ));
        }
        let declaration = table.declaration(property, value)?;
        if property.focus || !focus_only {
            if !out.is_empty() {
                out.push(';');
            }
            out.push_str(&declaration);
        }
    }
    Ok(out)
}

/// The rules of `look` in `state`, `&` standing for the class and `~` for what of the element
/// has the look.
fn state_rules(
    table: &Table,
    look: &Map<String, Value>,
    state: Option<&str>,
) -> Result<String, Refusal> {
    let all = declarations(table, look, state, false)?;
    if all.is_empty() {
        return Ok(String::new());
    }
    Ok(match state {
        None => format!("&~{{{all}}}"),
        Some("hover") => {
            // Whatever pointing at a part shows, reaching it by keyboard shows too, except what
            // could hide the focus ring.
            let hiding = table
                .properties
                .iter()
                .any(|property| !property.focus && look.contains_key(&property.name));
            let focus = if hiding {
                declarations(table, look, state, true)?
            } else {
                all.clone()
            };
            if focus == all {
                format!("&:hover~,&:focus-visible~{{{all}}}")
            } else if focus.is_empty() {
                format!("&:hover~{{{all}}}")
            } else {
                format!("&:hover~{{{all}}}&:focus-visible~{{{focus}}}")
            }
        }
        Some("focus") => format!("&:focus-visible~{{{all}}}"),
        Some("active") => format!("&:active~{{{all}}}"),
        Some(_) => format!("{SELECTED}{{{all}}}"),
    })
}

/// The rules of `look` and of its devices.
fn look_rules(
    table: &Table,
    look: Option<&Value>,
    at: Option<&Value>,
    state: Option<&str>,
    devices: &[(&str, String)],
) -> Result<String, Refusal> {
    let mut out = match look {
        Some(look) => state_rules(table, object(look, "look")?, state)?,
        None => String::new(),
    };
    if let Some(at) = at {
        let at = object(at, "at")?;
        // A device the site no longer has is left out, but its values are still checked.
        let mut rules: BTreeMap<&str, String> = BTreeMap::new();
        for (name, look) in at {
            rules.insert(name, state_rules(table, object(look, "at")?, state)?);
        }
        for (name, query) in devices {
            if let Some(rules) = rules.get(name).filter(|rules| !rules.is_empty()) {
                out.push_str(&format!("@media {query}{{{rules}}}"));
            }
        }
    }
    Ok(out)
}

/// Every rule of `area`, `&` standing for the class.
fn area_rules(
    table: &Table,
    area: &str,
    styles: &Value,
    devices: &[(&str, String)],
) -> Result<String, Refusal> {
    let styles = object(styles, "styles")?;
    if let Some(unknown) = styles
        .keys()
        .find(|key| *key != "base" && *key != "at" && !STATES.contains(&key.as_str()))
    {
        return Err(Refusal::new(unknown.clone(), "no such state"));
    }
    let mut out = look_rules(table, styles.get("base"), styles.get("at"), None, devices)?;
    for state in STATES {
        if let Some(look) = styles.get(state) {
            out.push_str(&look_rules(
                table,
                Some(look),
                look.get("at"),
                Some(state),
                devices,
            )?);
        }
    }
    // No text the table writes has a `~`.
    Ok(out.replace('~', table.pseudo.get(area).map_or("", String::as_str)))
}

#[derive(Default)]
struct Sheet {
    rules: BTreeMap<String, String>,
}

impl Sheet {
    /// The class of `rules`; `None` when there are none.
    fn class(&mut self, rules: String) -> Result<Option<String>, Refusal> {
        if rules.is_empty() {
            return Ok(None);
        }
        let name = format!("d-{}", short_name(&digest(&rules)));
        match self.rules.get(&name) {
            Some(known) if *known != rules => {
                return Err(Refusal::new(name, "two looks have one name"));
            }
            Some(_) => {}
            None => {
                self.rules.insert(name.clone(), rules);
            }
        }
        Ok(Some(name))
    }

    fn css(&self) -> String {
        self.rules
            .iter()
            .map(|(name, rules)| rules.replace('&', &format!(".{name}")))
            .collect()
    }
}

/// Compile `design` (the `design` of a composition) for a site with `devices`.
pub fn compile(table: &Table, design: &Value, devices: &[Device]) -> Result<Compiled, Refusal> {
    let design = object(design, "design")?;
    let order = ordered(devices);
    let ranges = ranges(devices);
    let mut sheet = Sheet::default();
    let mut out = Compiled::default();
    if let Some(styles) = design.get("page").and_then(|page| page.get("styles")) {
        out.page = sheet.class(area_rules(table, "self", styles, &order)?)?;
    }
    if let Some(parts) = design.get("parts") {
        for (id, part) in object(parts, "parts")? {
            let part = object(part, id)?;
            let mut areas: BTreeMap<String, Vec<String>> = BTreeMap::new();
            if let Some(shared) = part.get("shared") {
                let shared = shared
                    .as_array()
                    .ok_or_else(|| Refusal::new(id.clone(), "not a list"))?;
                for name in shared {
                    let name = name
                        .as_str()
                        .filter(|name| is_name(name))
                        .ok_or_else(|| Refusal::new(id.clone(), "not a shared style"))?;
                    areas
                        .entry("self".to_owned())
                        .or_default()
                        .push(format!("s-{}", dashed(name)));
                }
            }
            let empty = Value::Object(Map::new());
            let styles = object(part.get("styles").unwrap_or(&empty), id)?;
            let mut hidden = String::new();
            if let Some(hide_on) = part.get("hide_on") {
                let hide_on = hide_on
                    .as_array()
                    .ok_or_else(|| Refusal::new(id.clone(), "not a list"))?;
                for (name, query) in &ranges {
                    if hide_on.iter().any(|hide| hide == name) {
                        hidden.push_str(&format!("@media {query}{{&{{display:none}}}}"));
                    }
                }
            }
            let mut looks: BTreeMap<&str, String> = BTreeMap::new();
            for (area, styles) in styles {
                looks.insert(area, area_rules(table, area, styles, &order)?);
            }
            if !hidden.is_empty() {
                looks.entry("self").or_default().push_str(&hidden);
            }
            for (area, rules) in looks {
                if let Some(class) = sheet.class(rules)? {
                    areas.entry(area.to_owned()).or_default().push(class);
                }
            }
            if !areas.is_empty() {
                out.classes.insert(id.clone(), areas);
            }
        }
    }
    out.css = sheet.css();
    out.fingerprint = hex::encode(&digest(&out.css)[..8]);
    Ok(out)
}

/// The site's shared styles (`[{ "name", "styles" }]`, in the order of the site's list, later
/// ones winning): `.s-<name>` each. Part of the site's sheet.
pub fn compile_shared(
    table: &Table,
    shared: &Value,
    devices: &[Device],
) -> Result<String, Refusal> {
    let shared = shared
        .as_array()
        .ok_or_else(|| Refusal::new("shared", "not a list"))?;
    let order = ordered(devices);
    let mut out = String::new();
    for style in shared {
        let name = style
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| is_name(name))
            .ok_or_else(|| Refusal::new("shared", "not a name"))?;
        if let Some(styles) = style.get("styles") {
            out.push_str(
                &area_rules(table, "self", styles, &order)?
                    .replace('&', &format!(".s-{}", dashed(name))),
            );
        }
    }
    Ok(out)
}
