//! A page's sheet as the server makes it: [`compile`] within the table's limits, and checked.
//!
//! The canvas's compiler has no such limits; what it draws beyond them is refused here.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::compile::{Compiled, STATES, compile};
use crate::table::{Device, Refusal, Table};

/// Why a page has no sheet.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Fault {
    /// A value the table does not allow.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// More than the table's limit of this name (`limits` in `properties.json`).
    #[error("{at}: over the limit `{limit}` of {most}")]
    TooMuch {
        limit: &'static str,
        most: u32,
        /// The part's id, or `design`.
        at: String,
    },
    /// The sheet did not pass its check: a fault in the compiler, to be logged.
    #[error("the compiled sheet did not pass its check: {0}")]
    Unsafe(String),
}

/// Reads a compiled sheet before it is served and says what is wrong with it:
/// `corlith_theme::css::check_design`.
pub type SheetCheck<'a> = dyn Fn(&str) -> Result<(), String> + 'a;

/// Compile `design` for visitors: refused before any work when it has more than the table's
/// limits allow, and never returned with a sheet that `check` refuses.
pub fn compile_page(
    table: &Table,
    design: &Value,
    devices: &[Device],
    check: &SheetCheck<'_>,
) -> Result<Compiled, Fault> {
    within_limits(table, design, devices)?;
    let compiled = compile(table, design, devices)?;
    limit(table, "sheet_bytes", compiled.css.len(), "design")?;
    check(&compiled.css).map_err(Fault::Unsafe)?;
    Ok(compiled)
}

/// A name for what [`compile_page`] is given, to find its result by without compiling: 64 hex
/// digits, different for another design, other devices or another table (so after an update of
/// Corlith that changes the table).
pub fn source_key(table: &Table, design: &Value, devices: &[Device]) -> String {
    let mut hash = Sha256::new();
    hash.update(table.digest);
    // Numbers of a fixed length around the one text, so no two lists of devices read alike.
    for device in devices {
        hash.update((device.name.len() as u64).to_be_bytes());
        hash.update(device.name.as_bytes());
        for side in [device.min, device.max] {
            hash.update([u8::from(side.is_some())]);
            hash.update(side.unwrap_or_default().to_be_bytes());
        }
    }
    hash.update(u64::MAX.to_be_bytes());
    hash.update(design.to_string().as_bytes());
    hex::encode(hash.finalize())
}

/// The permissions `design` needs beyond changing a page (`permission` in the table), each once
/// and in order: `design.overlay` for a fixed or sticky place and for stacking.
pub fn permissions(table: &Table, design: &Value) -> Vec<String> {
    let mut needed: Vec<String> = Vec::new();
    for styles in all_styles(design) {
        for (property, value) in values(styles) {
            let permission = table
                .property(property)
                .and_then(|property| property.permission.as_ref());
            let permission = match permission {
                Some(Value::Object(by_value)) => value.as_str().and_then(|word| by_value.get(word)),
                other => other,
            };
            needed.extend(permission.and_then(Value::as_str).map(str::to_owned));
        }
    }
    needed.sort_unstable();
    needed.dedup();
    needed
}

/// How many values the styles of a part or of the page set, over all its areas, devices and
/// states: what the limits `declarations_part` and `declarations_page` count.
pub fn count_values(styles: &Value) -> usize {
    values(styles).count()
}

fn limit(table: &Table, name: &'static str, count: usize, at: &str) -> Result<(), Fault> {
    let most = table.limit(name);
    if u32::try_from(count).is_ok_and(|count| count <= most) {
        Ok(())
    } else {
        Err(Fault::TooMuch {
            limit: name,
            most,
            at: at.to_owned(),
        })
    }
}

fn within_limits(table: &Table, design: &Value, devices: &[Device]) -> Result<(), Fault> {
    limit(table, "devices", devices.len(), "design")?;
    let page = design.get("page").and_then(|page| page.get("styles"));
    let mut total = page.map_or(0, count_values);
    limit(table, "declarations_part", total, "design")?;
    if let Some(parts) = design.get("parts").and_then(Value::as_object) {
        limit(table, "parts", parts.len(), "design")?;
        for (id, part) in parts {
            let count: usize = areas(part).map(count_values).sum();
            limit(table, "declarations_part", count, id)?;
            total += count;
        }
    }
    limit(table, "declarations_page", total, "design")
}

fn entries(value: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    value.and_then(Value::as_object).into_iter().flatten()
}

fn areas(part: &Value) -> impl Iterator<Item = &Value> {
    entries(part.get("styles")).map(|(_, styles)| styles)
}

/// The styles of the page and of every area of every part.
fn all_styles(design: &Value) -> impl Iterator<Item = &Value> {
    let page = design.get("page").and_then(|page| page.get("styles"));
    page.into_iter()
        .chain(entries(design.get("parts")).flat_map(|(_, part)| areas(part)))
}

/// Every value `styles` sets, with its property: the plain look's, each state's, and each
/// device's of both.
fn values(styles: &Value) -> impl Iterator<Item = (&String, &Value)> {
    let states = STATES.iter().filter_map(|state| styles.get(*state));
    let looks = styles.get("base").into_iter().chain(states.clone());
    let devices = std::iter::once(styles)
        .chain(states)
        .flat_map(|of| entries(of.get("at")).map(|(_, look)| look));
    looks
        .chain(devices)
        .filter_map(Value::as_object)
        .flat_map(Map::iter)
        .filter(|(name, _)| *name != "at")
}
