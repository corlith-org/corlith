//! The table of properties, and a typed value of it as CSS.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const CORE: &str = include_str!("../properties.json");

/// A value the table does not allow, and where it was found.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{at}: {reason}")]
pub struct Refusal {
    pub at: String,
    pub reason: &'static str,
}

impl Refusal {
    pub(crate) fn new(at: impl Into<String>, reason: &'static str) -> Self {
        Self {
            at: at.into(),
            reason,
        }
    }
}

/// One screen size beside the wide one: a limit downwards (`max`) or upwards (`min`), in pixels.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub name: String,
    #[serde(default)]
    pub max: Option<u32>,
    #[serde(default)]
    pub min: Option<u32>,
}

/// `properties.json`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub version: u32,
    /// The theme's colours by token, as CSS.
    pub colours: BTreeMap<String, String>,
    /// The theme's fonts by token, as CSS.
    pub fonts: BTreeMap<String, String>,
    /// The named steps the site styles start from, by scale (`size`, `radius`, `shadow`, `type`).
    pub scales: BTreeMap<String, BTreeMap<String, String>>,
    /// The devices of a site that has not chosen its own.
    pub devices: Vec<Device>,
    /// The limits of a design (docs/design/page-designer.md, section 3.3), here and nowhere
    /// else: [`Table::limit`].
    pub limits: BTreeMap<String, u32>,
    /// The names of the core's own drawings, by what they are for. A component draws them: none
    /// reaches CSS.
    pub drawings: BTreeMap<String, Vec<String>>,
    /// Rules of the core's own parts that depend on the site's screens. The site's sheet has them
    /// once for each device, within its widths, with the device's name for `@`: a part names the
    /// device in a class, and changes there without a script.
    pub screens: Vec<String>,
    /// The areas that are no element of their own, and what of the element they are written as.
    /// Their class is on the part's root element.
    pub pseudo: BTreeMap<String, String>,
    /// Every kind of part: its areas, and which sets of properties each takes (`Property::for`).
    /// `page` is no part but the page itself (`design.page.styles` is its `self`).
    pub kinds: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    types: BTreeMap<String, ValueType>,
    pub properties: Vec<Property>,
    /// The SHA-256 of the text this was read from.
    #[serde(skip)]
    pub(crate) digest: [u8; 32],
}

/// One row: declarations are written in the order of the rows.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub name: String,
    /// Where the inspector shows it.
    pub group: String,
    #[serde(rename = "for")]
    pub takers: Vec<String>,
    /// May differ on hover, focus, while pressed and when chosen.
    #[serde(default = "yes")]
    pub states: bool,
    /// May be written for keyboard focus: `false` for what could hide the focus ring.
    #[serde(default = "yes")]
    pub focus: bool,
    /// The permission needed to set it, for every value or by value.
    #[serde(default)]
    pub permission: Option<Value>,
    /// The declaration, `{}` standing for the value (without it the value is the declaration).
    #[serde(default)]
    pub css: Option<String>,
    value: TypeRef,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum TypeRef {
    Named(String),
    Inline(Box<ValueType>),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ValueType {
    Choice {
        choices: BTreeMap<String, String>,
    },
    Colour {},
    Font {},
    /// A media file's id: drawn by a component, never written to CSS.
    File {},
    Name {
        scale: String,
    },
    Length {
        units: Vec<String>,
        min: i64,
        max: i64,
        #[serde(default)]
        scale: Option<String>,
        #[serde(default)]
        auto: bool,
        #[serde(default)]
        css: Option<String>,
    },
    /// Whole thousandths.
    Number {
        min: i64,
        max: i64,
        #[serde(default)]
        unit: String,
        #[serde(default)]
        css: Option<String>,
    },
    Whole {
        min: i64,
        max: i64,
        #[serde(default)]
        unit: String,
        #[serde(default)]
        css: Option<String>,
    },
    /// A fixed number of values, each number with its own CSS (`{0}`, `{1}`…).
    List {
        of: TypeRef,
        css: BTreeMap<String, String>,
    },
    Layers {
        of: TypeRef,
        #[serde(default = "one")]
        min: usize,
        max: usize,
        join: String,
        /// Variants only the last layer may be.
        #[serde(default)]
        last_only: Vec<String>,
    },
    Record {
        css: String,
        fields: BTreeMap<String, Field>,
    },
    OneOf {
        variants: BTreeMap<String, TypeRef>,
    },
}

fn one() -> usize {
    1
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    value: TypeRef,
    /// The CSS when the field is left out (without it the field is required).
    #[serde(default)]
    default: Option<String>,
}

type Css = Result<String, &'static str>;

/// A name a person gave a colour, a size, a type style: `[a-z][a-z0-9_]*`, at most 32 long.
/// This is the only text of a design that reaches CSS.
pub(crate) fn is_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub(crate) fn dashed(name: &str) -> String {
    name.replace('_', "-")
}

/// Whole thousandths as the shortest decimal: `1500` is `1.5`, `-250` is `-0.25`.
fn thousandths(value: i64) -> String {
    let whole = value.unsigned_abs() / 1000;
    let rest = format!("{:03}", value.unsigned_abs() % 1000);
    let rest = rest.trim_end_matches('0');
    let sign = if value < 0 { "-" } else { "" };
    if rest.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{rest}")
    }
}

/// A whole number however JSON spells it (`1000`, `1000.0`, `1e3`), as the canvas's compiler
/// cannot tell these apart.
fn whole(value: &Value, min: i64, max: i64) -> Result<i64, &'static str> {
    value
        .as_i64()
        .or_else(|| {
            // Every bound in the table is far inside what an `f64` holds exactly.
            let number = value.as_f64()?;
            (number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0)
                .then_some(number as i64)
        })
        .filter(|number| (min..=max).contains(number))
        .ok_or("not a whole number within the limits")
}

fn within(css: Option<&String>, value: String) -> String {
    match css {
        Some(css) => css.replace("{}", &value),
        None => value,
    }
}

/// The text at `key` of an object holding exactly that key (and `also`).
fn only<'a>(object: &'a Map<String, Value>, key: &str, also: &[&str]) -> Option<&'a Value> {
    object
        .keys()
        .all(|name| name == key || also.contains(&name.as_str()))
        .then(|| object.get(key))
        .flatten()
}

fn is_hex(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 6 | 8)
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn is_file_id(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, b)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

impl Table {
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let mut table: Self = serde_json::from_str(text)?;
        table.digest = Sha256::digest(text.as_bytes()).into();
        Ok(table)
    }

    /// Corlith's own table (`properties.json`; a test holds that it parses).
    pub fn core() -> &'static Self {
        static TABLE: LazyLock<Table> = LazyLock::new(|| Table::parse(CORE).unwrap_or_default());
        &TABLE
    }

    /// The limit called `name`; 0 when the table lacks it, which allows nothing.
    pub fn limit(&self, name: &str) -> u32 {
        self.limits.get(name).copied().unwrap_or(0)
    }

    /// Whether the core has a drawing `name` for `use_for`.
    pub fn has_drawing(&self, use_for: &str, name: &str) -> bool {
        self.drawings
            .get(use_for)
            .is_some_and(|names| names.iter().any(|known| known == name))
    }

    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties
            .iter()
            .find(|property| property.name == name)
    }

    /// `value` of `property` as its declarations.
    pub fn declaration(&self, property: &Property, value: &Value) -> Result<String, Refusal> {
        self.css(&property.value, value)
            .map(|css| within(property.css.as_ref(), css))
            .map_err(|reason| Refusal::new(property.name.clone(), reason))
    }

    fn css(&self, of: &TypeRef, value: &Value) -> Css {
        let of = match of {
            TypeRef::Inline(of) => of,
            TypeRef::Named(name) => self.types.get(name).ok_or("the table lacks this type")?,
        };
        match of {
            ValueType::Choice { choices } => value
                .as_str()
                .and_then(|word| choices.get(word))
                .cloned()
                .ok_or("not one of the choices"),
            ValueType::Colour {} => self.colour(value),
            ValueType::Font {} => {
                let font = value.as_object().ok_or("not a font")?;
                if let Some(Value::String(token)) = only(font, "token", &[]) {
                    return self.fonts.get(token).cloned().ok_or("no such font");
                }
                match only(font, "site", &[]) {
                    Some(Value::String(name)) if is_name(name) => {
                        Ok(format!("var(--corlith-family-{})", dashed(name)))
                    }
                    _ => Err("not a font"),
                }
            }
            ValueType::File {} => match value.as_str() {
                Some(id) if is_file_id(id) => Ok(String::new()),
                _ => Err("not a file"),
            },
            ValueType::Name { scale } => match value.as_str() {
                Some(name) if is_name(name) => {
                    Ok(format!("var(--corlith-{scale}-{})", dashed(name)))
                }
                _ => Err("not a name"),
            },
            ValueType::Length { auto, css, .. } => {
                let object = value.as_object().ok_or("not a length")?;
                let length = if *auto && only(object, "auto", &[]) == Some(&Value::Bool(true)) {
                    "auto".to_owned()
                } else if let Some(Value::Array(three)) = only(object, "between", &[]) {
                    let [least, wanted, most] = three.as_slice() else {
                        return Err("smallest, wanted and largest are needed");
                    };
                    format!(
                        "clamp({},{},{})",
                        Self::length(of, least)?,
                        Self::length(of, wanted)?,
                        Self::length(of, most)?
                    )
                } else {
                    Self::length(of, value)?
                };
                Ok(within(css.as_ref(), length))
            }
            ValueType::Number {
                min,
                max,
                unit,
                css,
            } => Ok(within(
                css.as_ref(),
                format!("{}{unit}", thousandths(whole(value, *min, *max)?)),
            )),
            ValueType::Whole {
                min,
                max,
                unit,
                css,
            } => Ok(within(
                css.as_ref(),
                format!("{}{unit}", whole(value, *min, *max)?),
            )),
            ValueType::List { of, css } => {
                let values = value.as_array().ok_or("not a list")?;
                let template = css
                    .get(&values.len().to_string())
                    .ok_or("not a number of values this takes")?;
                let mut out = template.clone();
                for (at, value) in values.iter().enumerate() {
                    out = out.replace(&format!("{{{at}}}"), &self.css(of, value)?);
                }
                Ok(out)
            }
            ValueType::Layers {
                of,
                min,
                max,
                join,
                last_only,
            } => {
                let layers = value.as_array().ok_or("not a list")?;
                if !(*min..=*max).contains(&layers.len()) {
                    return Err("too few or too many layers");
                }
                let mut out = Vec::with_capacity(layers.len());
                for (at, layer) in layers.iter().enumerate() {
                    if at + 1 < layers.len()
                        && last_only.iter().any(|name| layer.get(name).is_some())
                    {
                        return Err("this layer may only be the last");
                    }
                    out.push(self.css(of, layer)?);
                }
                Ok(out.join(join))
            }
            ValueType::Record { css, fields } => {
                let record = value.as_object().ok_or("not a group of values")?;
                if record.keys().any(|name| !fields.contains_key(name)) {
                    return Err("an unknown value");
                }
                let mut out = css.clone();
                for (name, field) in fields {
                    let text = match (record.get(name), &field.default) {
                        (Some(value), _) => self.css(&field.value, value)?,
                        (None, Some(default)) => default.clone(),
                        (None, None) => return Err("a value is missing"),
                    };
                    out = out.replace(&format!("{{{name}}}"), &text);
                }
                Ok(out)
            }
            ValueType::OneOf { variants } => {
                let object = value.as_object().ok_or("not a group of values")?;
                let mut entries = object.iter();
                match (entries.next(), entries.next()) {
                    (Some((name, value)), None) => {
                        let of = variants.get(name).ok_or("an unknown form")?;
                        self.css(of, value)
                    }
                    _ => Err("exactly one form is needed"),
                }
            }
        }
    }

    /// `{ size }` or `{ length, unit }`.
    fn length(of: &ValueType, value: &Value) -> Css {
        let ValueType::Length {
            units,
            min,
            max,
            scale,
            ..
        } = of
        else {
            return Err("not a length");
        };
        let object = value.as_object().ok_or("not a length")?;
        if let (Some(scale), Some(Value::String(name))) = (scale, only(object, "size", &[])) {
            return if is_name(name) {
                Ok(format!("var(--corlith-{scale}-{})", dashed(name)))
            } else {
                Err("not a name")
            };
        }
        let number = only(object, "length", &["unit"]).ok_or("not a length")?;
        let unit = object
            .get("unit")
            .and_then(Value::as_str)
            .filter(|unit| units.iter().any(|allowed| allowed == unit))
            .ok_or("not a unit this takes")?;
        Ok(format!("{}{unit}", thousandths(whole(number, *min, *max)?)))
    }

    /// `{ token }` or `{ site }`, either with `opacity`, or `{ hex }`.
    fn colour(&self, value: &Value) -> Css {
        let object = value.as_object().ok_or("not a colour")?;
        if let Some(Value::String(hex)) = only(object, "hex", &[]) {
            return if is_hex(hex) {
                Ok(hex.clone())
            } else {
                Err("not a colour code")
            };
        }
        let colour = if let Some(Value::String(token)) = only(object, "token", &["opacity"]) {
            self.colours.get(token).cloned().ok_or("no such colour")?
        } else {
            match only(object, "site", &["opacity"]) {
                Some(Value::String(name)) if is_name(name) => {
                    format!("var(--corlith-colour-{})", dashed(name))
                }
                _ => return Err("not a colour"),
            }
        };
        match object.get("opacity") {
            None => Ok(colour),
            Some(opacity) => Ok(format!(
                "color-mix(in srgb,{colour} {}%,transparent)",
                thousandths(whole(opacity, 0, 1000)? * 100)
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_table_parses_and_is_consistent() {
        let table = Table::parse(CORE).expect("parses");
        assert_eq!(table.version, 1);
        let mut names: Vec<&str> = table.properties.iter().map(|p| p.name.as_str()).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "each property once");
        let takers: Vec<&String> = table
            .kinds
            .values()
            .flat_map(|a| a.values())
            .flatten()
            .collect();
        for property in &table.properties {
            assert!(
                is_name(&property.name) && property.name != "at",
                "{}",
                property.name
            );
            for taker in &property.takers {
                assert!(takers.contains(&taker), "{}: {taker}", property.name);
            }
        }
        for (kind, areas) in &table.kinds {
            assert!(
                areas.contains_key("self"),
                "{kind} can be styled as a whole"
            );
        }
        for area in table.pseudo.keys() {
            assert!(
                table.kinds.values().any(|areas| areas.contains_key(area)),
                "{area} is an area"
            );
        }
        // Every named type exists, wherever it is used.
        fn walk(table: &Table, value: &Value) {
            match value {
                Value::Object(map) => {
                    for (key, value) in map {
                        if matches!(key.as_str(), "value" | "of")
                            && let Value::String(name) = value
                        {
                            assert!(table.types.contains_key(name), "type {name}");
                        }
                        walk(table, value);
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| walk(table, item)),
                _ => {}
            }
        }
        walk(&table, &serde_json::from_str(CORE).expect("json"));
    }

    #[test]
    fn thousandths_are_the_shortest_decimal() {
        for (value, text) in [
            (0, "0"),
            (1, "0.001"),
            (500, "0.5"),
            (1500, "1.5"),
            (-250, "-0.25"),
            (-2000, "-2"),
            (100_010, "100.01"),
        ] {
            assert_eq!(thousandths(value), text);
        }
    }
}
