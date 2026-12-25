//! The site's styles: the `design.site` document, how it is changed, and its sheet.
//!
//! Colours, fonts, type styles and sizes become custom properties, which designs refer to by
//! name, so changing one compiles no page again. The looks of kinds of parts and the shared
//! styles are classes in the same sheet, linked before every page's own.
//!
//! Every value is typed. What is written into the sheet is made by the compiler from numbers,
//! names and colour codes; the one text, a font family, is held to letters, digits, spaces and
//! hyphens and must be one the site's theme brings when it is chosen.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use corlith_composition::design::{AreaStyles, ToTop};
use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use corlith_design::{Device, Table};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::context::AppContext;
use crate::governance::{Actor, Target};

/// The document.
pub const SITE_DOCUMENT: &str = "design.site";
/// Change it.
pub const DESIGN_SITE_ADMINISTER: &str = "design.site.administer";
/// Most entries of one list.
const MAX_ENTRIES: usize = 100;
const MAX_TITLE_CHARS: usize = 100;
const MAX_FAMILY_CHARS: usize = 64;
/// Widths a device may name, in pixels.
const DEVICE_PIXELS: std::ops::RangeInclusive<u32> = 200..=10_000;
/// The start of the class names of [`SiteStyles::elements`]; no shared style may have it.
const ELEMENT_PREFIX: &str = "element_";
/// Kinds of parts the site has one look for, with the kind each is checked as.
const ELEMENTS: [(&str, &str); 6] = [
    ("heading", "heading"),
    ("text", "paragraph"),
    ("link", "paragraph"),
    ("button", "button"),
    ("image", "image"),
    ("field", "paragraph"),
];

/// `design.site` (`SiteStyles` of `frontend/src/types/design.ts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteStyles {
    pub version: u32,
    #[serde(default)]
    pub colours: Vec<SiteColour>,
    #[serde(default)]
    pub fonts: Vec<SiteFont>,
    #[serde(default)]
    pub type_styles: Vec<TypeStyle>,
    #[serde(default)]
    pub sizes: Vec<SiteSize>,
    /// In order: of two on one part the later wins.
    #[serde(default)]
    pub shared: Vec<SharedStyle>,
    #[serde(default)]
    pub elements: BTreeMap<String, AreaStyles>,
    /// Empty: the two every site starts with.
    #[serde(default)]
    pub devices: Vec<SiteDevice>,
    /// The button back to the top of designed pages that do not say otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_top: Option<ToTop>,
    /// Kinds of parts the designer does not offer, named as [`super::survey`] has them. Those
    /// on pages stay and can be changed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub parts_off: BTreeSet<String>,
}

impl Default for SiteStyles {
    fn default() -> Self {
        Self {
            version: 1,
            colours: Vec::new(),
            fonts: Vec::new(),
            type_styles: Vec::new(),
            sizes: Vec::new(),
            shared: Vec::new(),
            elements: BTreeMap::new(),
            devices: Vec::new(),
            to_top: None,
            parts_off: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteColour {
    pub name: String,
    pub title: String,
    pub colour: Hex,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hex {
    /// `#rrggbb` or `#rrggbbaa`, lower case.
    pub hex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteFont {
    pub name: String,
    pub title: String,
    pub family: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeStyle {
    pub name: String,
    pub title: String,
    /// `{ token }` or `{ site }`, as in a design.
    pub font: Value,
    /// `font_size`, `font_weight` and `line_height`, all three.
    pub look: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSize {
    pub name: String,
    pub title: String,
    pub scale: Scale,
    /// `{ length, unit }` or `{ between }`: never another named size.
    pub length: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Size,
    Radius,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedStyle {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub styles: AreaStyles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteDevice {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<u32>,
}

/// The site's sheet and what compiling a page needs of the site.
#[derive(Debug)]
pub(crate) struct SiteSheet {
    pub css: String,
    pub fingerprint: String,
    pub devices: Vec<Device>,
    /// Element → class name, for those that have a look.
    pub elements: BTreeMap<String, String>,
    pub to_top: Option<ToTop>,
}

/// The element of [`SiteStyles::elements`] a part of kind `kind` is, if any.
pub(crate) fn element_of(kind: &str) -> Option<&'static str> {
    match kind {
        "heading" => Some("heading"),
        "paragraph" | "list" | "quote" => Some("text"),
        "button" => Some("button"),
        "image" => Some("image"),
        _ => None,
    }
}

/// `[a-z][a-z0-9_]*`, at most 32 long: as the compiler has it.
fn is_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_hex(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 6 | 8)
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn is_family(family: &str) -> bool {
    !family.trim().is_empty()
        && family.len() <= MAX_FAMILY_CHARS
        && family
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-'))
}

/// Whether `value` names a step of a scale anywhere: a definition that did could go in a circle.
fn names_a_size(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("size") || map.values().any(names_a_size),
        Value::Array(values) => values.iter().any(names_a_size),
        _ => false,
    }
}

/// The CSS value of property `name` set to `value`.
fn css_of(name: &str, value: &Value) -> std::result::Result<String, String> {
    let table = Table::core();
    let property = table
        .property(name)
        .ok_or_else(|| format!("no property {name}"))?;
    let declaration = table
        .declaration(property, value)
        .map_err(|refusal| refusal.to_string())?;
    declaration
        .split_once(':')
        .map(|(_, css)| css.to_owned())
        .ok_or_else(|| format!("{name} is not one declaration"))
}

fn dashed(name: &str) -> String {
    name.replace('_', "-")
}

impl SiteStyles {
    /// The devices pages are compiled for.
    pub fn devices(&self) -> Vec<Device> {
        if self.devices.is_empty() {
            return Table::core().devices.clone();
        }
        self.devices
            .iter()
            .map(|device| Device {
                name: device.name.clone(),
                max: device.max,
                min: device.min,
            })
            .collect()
    }

    /// With the devices every site starts with written out: what the designer is given, and in
    /// which form two are compared.
    pub fn written_out(mut self) -> Self {
        if self.devices.is_empty() {
            self.devices = Table::core()
                .devices
                .iter()
                .map(|device| SiteDevice {
                    name: device.name.clone(),
                    max: device.max,
                    min: device.min,
                })
                .collect();
        }
        self
    }

    /// Every problem, keyed by where it is (`colours.<name>`, `devices.<name>`…).
    pub fn check(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if self.version != 1 {
            errors.add("version", msg!("kernel-design-site-version"));
        }
        if self.parts_off.len() > MAX_ENTRIES * 2 {
            errors.add(
                "parts_off",
                msg!("kernel-design-site-too-many", most = MAX_ENTRIES * 2),
            );
        }
        for kind in &self.parts_off {
            let of_package = kind.split_once('/').is_some_and(|(plugin, name)| {
                Identifier::new(plugin).is_ok() && Identifier::new(name).is_ok()
            });
            if !of_package && corlith_composition::PartKinds.get(kind).is_none() {
                errors.add(
                    "parts_off",
                    msg!("kernel-design-site-name", name = kind.as_str()),
                );
            }
        }
        let mut named = |list: &str, entries: Vec<(&str, Option<&str>)>, most: usize| {
            if entries.len() > most {
                errors.add(list, msg!("kernel-design-site-too-many", most = most));
            }
            let mut seen = BTreeSet::new();
            for (name, title) in entries {
                if !is_name(name) || (list == "shared" && name.starts_with(ELEMENT_PREFIX)) {
                    errors.add(list, msg!("kernel-design-site-name", name = name));
                } else if !seen.insert(name) {
                    errors.add(list, msg!("kernel-design-site-twice", name = name));
                }
                if title.is_some_and(|title| {
                    title.trim().is_empty()
                        || title.chars().count() > MAX_TITLE_CHARS
                        || title.chars().any(char::is_control)
                }) {
                    errors.add(
                        format!("{list}.{name}"),
                        msg!("kernel-design-site-title", most = MAX_TITLE_CHARS),
                    );
                }
            }
        };
        fn names<'a, T>(
            list: &'a [T],
            of: impl Fn(&'a T) -> (&'a str, &'a str),
        ) -> Vec<(&'a str, Option<&'a str>)> {
            list.iter()
                .map(|entry| {
                    let (name, title) = of(entry);
                    (name, Some(title))
                })
                .collect()
        }
        named(
            "colours",
            names(&self.colours, |e| (&e.name, &e.title)),
            MAX_ENTRIES,
        );
        named(
            "fonts",
            names(&self.fonts, |e| (&e.name, &e.title)),
            MAX_ENTRIES,
        );
        named(
            "type_styles",
            names(&self.type_styles, |e| (&e.name, &e.title)),
            MAX_ENTRIES,
        );
        for scale in [Scale::Size, Scale::Radius] {
            let sizes = self.sizes.iter().filter(|size| size.scale == scale);
            named(
                "sizes",
                sizes
                    .map(|e| (e.name.as_str(), Some(e.title.as_str())))
                    .collect(),
                MAX_ENTRIES,
            );
        }
        named(
            "shared",
            names(&self.shared, |e| (&e.name, &e.title)),
            MAX_ENTRIES,
        );
        let most = usize::try_from(Table::core().limit("devices")).unwrap_or(usize::MAX);
        named(
            "devices",
            self.devices
                .iter()
                .map(|e| (e.name.as_str(), None))
                .collect(),
            most,
        );
        for device in &self.devices {
            let limit = match (device.max, device.min) {
                (Some(limit), None) | (None, Some(limit)) => Some(limit),
                _ => None,
            };
            if device.name == "wide" || limit.is_none_or(|limit| !DEVICE_PIXELS.contains(&limit)) {
                errors.add(
                    format!("devices.{}", device.name),
                    msg!(
                        "kernel-design-site-device",
                        least = *DEVICE_PIXELS.start(),
                        most = *DEVICE_PIXELS.end()
                    ),
                );
            }
        }
        let limits: BTreeSet<_> = self.devices.iter().map(|d| (d.max, d.min)).collect();
        if limits.len() != self.devices.len() {
            errors.add("devices", msg!("kernel-design-site-same-limit"));
        }
        if errors.is_empty()
            && let Err((at, problem)) = self.compile()
        {
            errors.add(at, problem);
        }
        errors
    }

    /// The sheet, or what is wrong and where.
    pub(crate) fn compile(&self) -> std::result::Result<SiteSheet, (String, Text)> {
        let table = Table::core();
        let wrong = |at: String| {
            move |problem: String| {
                (
                    at,
                    Text::from(msg!("kernel-design-site-value", problem = problem)),
                )
            }
        };
        // Name → value: the scales every site starts with, then the site's own steps.
        let mut properties: BTreeMap<String, String> = BTreeMap::new();
        for (scale, steps) in &table.scales {
            for (name, value) in steps {
                properties.insert(format!("--corlith-{scale}-{}", dashed(name)), value.clone());
            }
        }
        for colour in &self.colours {
            let at = format!("colours.{}", colour.name);
            if !is_hex(&colour.colour.hex) {
                return Err(wrong(at)("not a colour code".to_owned()));
            }
            properties.insert(
                format!("--corlith-colour-{}", dashed(&colour.name)),
                colour.colour.hex.clone(),
            );
        }
        for font in &self.fonts {
            if !is_family(&font.family) {
                return Err(wrong(format!("fonts.{}", font.name))(
                    "not a font family".to_owned(),
                ));
            }
            let rest = table.fonts.get("body").map_or("sans-serif", String::as_str);
            properties.insert(
                format!("--corlith-family-{}", dashed(&font.name)),
                format!("\"{}\",{rest}", font.family),
            );
        }
        for size in &self.sizes {
            let at = format!("sizes.{}", size.name);
            if names_a_size(&size.length) {
                return Err(wrong(at)("a size cannot name another".to_owned()));
            }
            let (scale, property) = match size.scale {
                Scale::Size => ("size", "padding"),
                Scale::Radius => ("radius", "radius"),
            };
            let css = css_of(property, &json!([size.length])).map_err(wrong(at))?;
            properties.insert(format!("--corlith-{scale}-{}", dashed(&size.name)), css);
        }
        for style in &self.type_styles {
            let at = format!("type_styles.{}", style.name);
            let known = ["font_size", "font_weight", "line_height"];
            if style.look.len() != known.len()
                || !known.iter().all(|name| style.look.contains_key(*name))
            {
                return Err(wrong(at)(
                    "a size, a weight and a line height are needed".to_owned(),
                ));
            }
            let look = |name: &str| {
                css_of(name, style.look.get(name).unwrap_or(&Value::Null))
                    .map_err(wrong(at.clone()))
            };
            let font = css_of("font", &style.font).map_err(wrong(at.clone()))?;
            let css = format!(
                "{} {}/{} {font}",
                look("font_weight")?,
                look("font_size")?,
                look("line_height")?
            );
            properties.insert(format!("--corlith-type-{}", dashed(&style.name)), css);
        }
        let devices = self.devices();
        let mut elements = BTreeMap::new();
        let mut classes = Vec::new();
        for (name, styles) in &self.elements {
            let at = format!("elements.{name}");
            let Some((_, kind)) = ELEMENTS.iter().find(|(element, _)| element == name) else {
                return Err(wrong(at)("no such element".to_owned()));
            };
            fits(kind, styles).map_err(wrong(at))?;
            let class = format!("{ELEMENT_PREFIX}{name}");
            elements.insert(name.clone(), format!("s-{}", dashed(&class)));
            classes.push(json!({ "name": class, "styles": styles }));
        }
        for style in &self.shared {
            // A shared style may be put on any kind.
            fits("box", &style.styles).map_err(wrong(format!("shared.{}", style.name)))?;
            classes.push(json!({ "name": style.name, "styles": style.styles }));
        }
        let rules = corlith_design::compile_shared(table, &Value::Array(classes), &devices)
            .map_err(|refusal| wrong("shared".to_owned())(refusal.to_string()))?;
        super::check_sheet(&rules).map_err(wrong("shared".to_owned()))?;
        // Where the theme declares its colours and fonts, which these name.
        let mut css = String::from(".corlith-site{");
        for (at, (name, value)) in properties.iter().enumerate() {
            // The compiler made each from typed values: nothing here can end a declaration.
            if value.contains([';', '{', '}', '<', '>', '\\', '@', '!', '\n'])
                || value.contains("/*")
                || value.to_ascii_lowercase().contains("url(")
            {
                return Err(wrong(name.clone())("not a plain value".to_owned()));
            }
            if at > 0 {
                css.push(';');
            }
            css.push_str(&format!("{name}:{value}"));
        }
        css.push('}');
        for device in &devices {
            css.push_str(&on_screen(device));
        }
        css.push_str(&rules);
        let most = usize::try_from(table.limit("sheet_bytes")).unwrap_or(usize::MAX);
        if css.len() > most {
            return Err(wrong("shared".to_owned())(
                "the sheet is too large".to_owned(),
            ));
        }
        Ok(SiteSheet {
            fingerprint: super::serve::fingerprint(&css),
            css,
            devices,
            elements,
            to_top: self.to_top,
        })
    }
}

/// What the core's own parts do on `device` alone (`Table::screens`): only the site knows how
/// wide its devices are. Their names are checked ([`SiteStyles::check`]).
fn on_screen(device: &Device) -> String {
    let least = device.min.map(|min| format!("(min-width:{min}px)"));
    let most = device.max.map(|max| format!("(max-width:{max}px)"));
    let within: Vec<String> = [least, most].into_iter().flatten().collect();
    if within.is_empty() {
        return String::new();
    }
    let name = dashed(&device.name);
    let rules: String = Table::core()
        .screens
        .iter()
        .map(|rule| rule.replace('@', &name))
        .collect();
    format!("@media {}{{{rules}}}", within.join(" and "))
}

/// Whether every property of `styles` is one a part of kind `kind` takes, and none needs a
/// permission of its own (nothing is put over every page at once).
fn fits(kind: &str, styles: &AreaStyles) -> std::result::Result<(), String> {
    let table = Table::core();
    let takes = table.kinds.get(kind).and_then(|areas| areas.get("self"));
    for placed in styles.looks() {
        for name in placed.look.keys() {
            let property = table
                .property(name)
                .ok_or_else(|| format!("no property {name}"))?;
            if !takes.is_some_and(|takes| property.takers.iter().any(|taker| takes.contains(taker)))
            {
                return Err(format!("{name} does not fit"));
            }
        }
    }
    let alone = json!({ "page": { "styles": styles } });
    if corlith_design::permissions(table, &alone).is_empty() {
        Ok(())
    } else {
        Err("nothing may be put over the page here".to_owned())
    }
}

/// The site's styles (the defaults when none were saved, or what is stored cannot be read:
/// logged, the pages stay up).
pub async fn styles(ctx: &AppContext) -> SiteStyles {
    match ctx.config.get_as::<SiteStyles>(SITE_DOCUMENT).await {
        Ok(styles) => styles.unwrap_or_default(),
        Err(error) => {
            tracing::error!(%error, "the site's styles cannot be read; the defaults are used");
            SiteStyles::default()
        }
    }
}

/// Where the site's sheet is, for the designer's canvas: pages name it in `page_styles`.
pub async fn sheet_address(ctx: &AppContext) -> String {
    let sheet = sheet(ctx).await;
    format!("{}/site/{}.css", super::serve::MOUNT, sheet.fingerprint)
}

/// The site's sheet: compiled once while the document stays as it is.
pub(crate) async fn sheet(ctx: &AppContext) -> Arc<SiteSheet> {
    /// The last document compiled in this process and its sheet.
    static LAST: Mutex<Option<(SiteStyles, Arc<SiteSheet>)>> = Mutex::new(None);
    let styles = styles(ctx).await;
    if let Some((of, sheet)) = &*LAST.lock().unwrap_or_else(PoisonError::into_inner)
        && *of == styles
    {
        return Arc::clone(sheet);
    }
    let sheet = styles.compile().or_else(|(at, problem)| {
        tracing::error!(at, problem = %problem.current(), "the site's styles cannot be compiled; the defaults are used");
        SiteStyles::default().compile()
    });
    let sheet = Arc::new(sheet.unwrap_or_else(|_| SiteSheet {
        css: String::new(),
        fingerprint: super::serve::fingerprint(""),
        devices: Table::core().devices.clone(),
        elements: BTreeMap::new(),
        to_top: None,
    }));
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some((styles, Arc::clone(&sheet)));
    sheet
}

/// The font families theme `id` brings (none for one that does not run).
async fn families(ctx: &AppContext, id: Option<&Identifier>) -> BTreeSet<String> {
    let Some(id) = id else {
        return BTreeSet::new();
    };
    let theme = ctx.themes.compiled(id).await;
    theme
        .map(|theme| {
            let fonts = theme.spec.fonts.iter();
            fonts.map(|font| font.family.clone()).collect()
        })
        .unwrap_or_default()
}

/// The fonts of `styles` whose family is neither one of `offered` nor in `kept` already.
fn strange_fonts(
    styles: &SiteStyles,
    kept: &SiteStyles,
    offered: &BTreeSet<String>,
) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    for font in &styles.fonts {
        if !offered.contains(&font.family)
            && !kept.fonts.iter().any(|old| old.family == font.family)
        {
            errors.add(
                format!("fonts.{}", font.name),
                msg!("kernel-design-site-font", family = font.family.as_str()),
            );
        }
    }
    errors
}

/// The site's styles of an import: `documents` is what the store will hold after it, `stored` what
/// it holds. Its fonts are held to the theme the site will have, as [`save`] holds them to the one
/// it has. (What does not parse is refused by [`DocumentSchema`].)
pub(crate) async fn check_import(
    ctx: &AppContext,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let styles = |all: &BTreeMap<String, Value>| {
        all.get(SITE_DOCUMENT)
            .and_then(|styles| serde_json::from_value::<SiteStyles>(styles.clone()).ok())
    };
    let Some(after) = styles(documents) else {
        return Ok(());
    };
    let theme = documents
        .get(crate::themes::SITE_DOCUMENT)
        .and_then(|theme| serde_json::from_value::<crate::themes::SiteTheme>(theme.clone()).ok())
        .and_then(|theme| theme.active);
    let offered = families(ctx, theme.as_ref()).await;
    let mut errors = ValidationErrors::new();
    let strange = strange_fonts(&after, &styles(stored).unwrap_or_default(), &offered);
    for (key, messages) in strange.iter() {
        for message in messages {
            errors.add(
                SITE_DOCUMENT,
                msg!("kernel-problem-at", key = key, problem = message.current()),
            );
        }
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

/// Save the site's styles as `actor` holding `design.site.administer`, in one transaction with
/// the audit record (`design.site.update`, before and after). Problems are keyed as
/// [`SiteStyles::check`] has them; a font family must be one the site's theme brings, unless it
/// was there before. `before` is what the change was made from: when the stored styles are others
/// by now nothing is written ([`Error::Conflict`]).
pub async fn save(
    ctx: &AppContext,
    actor: &Actor,
    before: SiteStyles,
    styles: SiteStyles,
) -> Result<SiteStyles> {
    let mut errors = styles.check();
    let theme = ctx.themes.site_theme().await?.active;
    let offered = families(ctx, theme.as_ref()).await;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, DESIGN_SITE_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let stored = config.get(SITE_DOCUMENT).await?;
    let kept: SiteStyles = stored
        .clone()
        .and_then(|before| serde_json::from_value(before).ok())
        .unwrap_or_default();
    if kept.clone().written_out() != before.written_out() {
        return Err(Error::conflict("the site styles were changed meanwhile"));
    }
    errors.merge_prefixed("", strange_fonts(&styles, &kept, &offered));
    errors.into_result()?;
    config.set_as(SITE_DOCUMENT, &styles).await?;
    drop(config);
    lock.record(
        actor,
        crate::governance::actions::DESIGN_SITE_UPDATE,
        Target::config(SITE_DOCUMENT),
        json!({ "before": stored, "after": styles }),
    )
    .await?;
    lock.release().await?;
    Ok(styles)
}

/// The schema of `design.*` documents, for every write and import.
#[derive(Debug, Clone, Copy, Default)]
pub struct DocumentSchema;

impl corlith_entity::ConfigSchema for DocumentSchema {
    fn prefix(&self) -> &str {
        "design."
    }

    /// Site styles name no content type.
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// The titles are for those who design; no visitor is shown any.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name != SITE_DOCUMENT {
            errors.add("", msg!("kernel-language-unknown-document"));
            return errors;
        }
        match serde_json::from_value::<SiteStyles>(data.clone()) {
            Ok(styles) => styles.check(),
            Err(error) => {
                errors.add(
                    "",
                    msg!("kernel-design-site-shape", error = error.to_string()),
                );
                errors
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(value: Value) -> SiteStyles {
        serde_json::from_value(value).expect("the shape of site styles")
    }

    /// A `var()` in a custom property is replaced where the property is declared. The theme's fonts
    /// are declared at `.corlith-site`, so type styles declared further out would never get them.
    #[test]
    fn type_styles_are_declared_where_the_theme_declares_its_fonts() {
        let css = SiteStyles::default().compile().expect("compiles").css;
        let (selector, rest) = css.split_once('{').expect("a rule");
        assert_eq!(selector, ".corlith-site");
        assert!(rest.contains("--corlith-type-title:700 2rem/1.2 var(--corlith-font-heading"));
        assert!(!css.contains(":root"));
    }

    #[test]
    fn the_sheet_holds_the_steps_every_site_has_and_its_own() {
        let sheet = styles(json!({
            "version": 1,
            "colours": [{ "name": "brand_red", "title": "Red", "colour": { "hex": "#aa1122" } }],
            "fonts": [{ "name": "serif", "title": "Serif", "family": "Source Serif 4" }],
            "type_styles": [{ "name": "lead", "title": "Lead", "font": { "site": "serif" }, "look": {
                "font_size": { "length": 1250, "unit": "rem" }, "font_weight": 500, "line_height": 1400 } }],
            "sizes": [
                { "name": "huge", "title": "Huge", "scale": "size", "length": { "length": 6000, "unit": "rem" } },
                { "name": "m", "title": "Middle", "scale": "radius", "length": { "length": 12000, "unit": "px" } },
            ],
            "shared": [{ "name": "card", "title": "Card", "styles": { "base": { "padding": [{ "size": "huge" }] } } }],
            "elements": { "heading": { "base": { "text_colour": { "site": "brand_red" } } } },
            "devices": [{ "name": "small", "max": 600 }],
        }))
        .compile()
        .expect("compiles");
        for part in [
            "--corlith-size-m:1rem",
            "--corlith-size-huge:6rem",
            "--corlith-radius-m:12px",
            "--corlith-colour-brand-red:#aa1122",
            "--corlith-family-serif:\"Source Serif 4\",var(--corlith-font-body",
            "--corlith-type-lead:500 1.25rem/1.4 var(--corlith-family-serif)",
            ".s-card{padding:var(--corlith-size-huge)}",
            ".s-element-heading{color:var(--corlith-colour-brand-red)}",
            "@media (max-width:600px){.part-menu--on-small .part-menu__links{display:none}",
            ".part-tabs--on-small>.part-tabs__titles{display:none}",
        ] {
            assert!(sheet.css.contains(part), "{part}: {}", sheet.css);
        }
        assert_eq!(sheet.devices.len(), 1);
        assert_eq!(sheet.elements["heading"], "s-element-heading");
        assert!(SiteStyles::default().check().is_empty());
    }

    #[test]
    fn nothing_but_typed_values_gets_in() {
        for (bad, at) in [
            (json!({ "version": 2 }), "version"),
            (
                json!({ "version": 1, "colours": [{ "name": "a", "title": "A", "colour": { "hex": "red;}" } }] }),
                "colours.a",
            ),
            (
                json!({ "version": 1, "colours": [{ "name": "A b", "title": "A", "colour": { "hex": "#aabbcc" } }] }),
                "colours",
            ),
            (
                json!({ "version": 1, "fonts": [{ "name": "a", "title": "A", "family": "x\";}" }] }),
                "fonts.a",
            ),
            (
                json!({ "version": 1, "sizes": [{ "name": "a", "title": "A", "scale": "size", "length": { "size": "a" } }] }),
                "sizes.a",
            ),
            (
                json!({ "version": 1, "sizes": [{ "name": "a", "title": "A", "scale": "size", "length": { "between": [{ "size": "a" }, { "length": 1, "unit": "px" }, { "length": 2, "unit": "px" }] } }] }),
                "sizes.a",
            ),
            (
                json!({ "version": 1, "devices": [{ "name": "wide", "max": 900 }] }),
                "devices.wide",
            ),
            (
                json!({ "version": 1, "devices": [{ "name": "a", "max": 900, "min": 2 }] }),
                "devices.a",
            ),
            (
                json!({ "version": 1, "devices": [{ "name": "a", "max": 900 }, { "name": "b", "max": 900 }] }),
                "devices",
            ),
            (
                json!({ "version": 1, "shared": [{ "name": "element_heading", "title": "A" }] }),
                "shared",
            ),
            (
                json!({ "version": 1, "shared": [{ "name": "a", "title": "A", "styles": { "base": { "no_such": 1 } } }] }),
                "shared.a",
            ),
            (
                json!({ "version": 1, "elements": { "script": {} } }),
                "elements.script",
            ),
        ] {
            let errors = styles(bad.clone()).check();
            assert!(!errors.get(at).is_empty(), "{bad}: {errors:?}");
        }
    }

    #[test]
    fn a_shared_style_cannot_cover_the_page() {
        let errors = styles(
            json!({ "version": 1, "shared": [{ "name": "a", "title": "A",
            "styles": { "base": { "position": "fixed" } } }] }),
        )
        .check();
        assert!(!errors.get("shared.a").is_empty(), "{errors:?}");
    }
}
