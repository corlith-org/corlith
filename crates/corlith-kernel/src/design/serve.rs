//! The sheets of designs: compiled once for each design, found by name, served to anyone who
//! has the name.
//!
//! * `GET /design-styles/<revision>/<fingerprint>.css`: every sheet a composition of that
//!   revision has. A sheet is compiled from the **whole** design of its revision, so it is the
//!   same for every viewer and can be made again from the revision alone; it holds looks and no
//!   words, names or addresses ([`super::check_sheet`]).
//! * `GET /design-styles/site/<fingerprint>.css`: the site's ([`super::site`]).
//! * `GET /design-styles/draft/<random>.css`: that of an unsaved value being previewed, kept ten
//!   minutes under a name nobody can guess.
//!
//! Served like theme files: outside the session layer (no cookie is read or set), immutable,
//! `nosniff`, same-origin, with a policy that lets nothing run. A name that is wrong and a
//! revision that does not exist give one and the same 404. The one exception is an address an
//! outside cache kept over an update of Corlith: for the published revision of an item every
//! visitor may view, an old name gets the current sheets, not to be kept.
//!
//! What the cache gives back is served only when it still is what its name says.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderValue;
use axum::http::header::CACHE_CONTROL;
use axum::response::Response;
use axum::routing::get;
use corlith_cache::Computed;
use corlith_composition::design::{Frame, ToTop};
use corlith_composition::{Composition, Design, OwnDesign};
use corlith_core::{Error, Result};
use corlith_design::{Device, Fault, Table};
use corlith_display::tree::CompositionStyles;
use corlith_entity::Entity;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::themes::serve::{is_fingerprint, not_found, respond};

/// Where the sheets are served.
pub const MOUNT: &str = "/design-styles";
const CSS: &str = "text/css; charset=utf-8";
/// How long a preview's sheet is kept.
const DRAFT_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a compiled design is kept after it was made: made again from its revision after.
const SHEET_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The routes (state: the application).
pub fn router(ctx: AppContext) -> Router {
    Router::new()
        .route("/design-styles/{of}/{file}", get(sheet))
        .with_state(ctx)
}

/// A compiled design: `corlith_design::Compiled`, as the cache keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Sheet {
    pub css: String,
    pub fingerprint: String,
    pub page: Option<String>,
    pub classes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// The name of a sheet: the first 16 hexadecimal digits of its SHA-256.
pub(crate) fn fingerprint(css: &str) -> String {
    let mut name = hex::encode(Sha256::digest(css.as_bytes()));
    name.truncate(16);
    name
}

/// `design` compiled for visitors on `devices`, or why it cannot be. Not cached.
pub(crate) fn compile(design: &OwnDesign, devices: &[Device]) -> std::result::Result<Sheet, Fault> {
    let design = serde_json::to_value(design).unwrap_or(Value::Null);
    let compiled =
        corlith_design::compile_page(Table::core(), &design, devices, &super::check_sheet)?;
    Ok(Sheet {
        css: compiled.css,
        fingerprint: compiled.fingerprint,
        page: compiled.page,
        classes: compiled.classes,
    })
}

/// [`compile`], once for each design and devices. A design that cannot be compiled is logged
/// and shown without a sheet; so is one the cache fails on, compiled directly.
pub(crate) async fn compiled(
    ctx: &AppContext,
    design: &OwnDesign,
    devices: &[Device],
) -> Option<Sheet> {
    let source = serde_json::to_value(design).ok()?;
    let name = corlith_design::source_key(Table::core(), &source, devices);
    let compile_now = || async {
        match compile(design, devices) {
            Ok(sheet) => Some(sheet),
            Err(fault) => {
                tracing::error!(%fault, design = %name, "a design cannot be compiled; its page is shown without its sheet");
                None
            }
        }
    };
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(&format!("design:{name}"), || async {
            Ok(Computed {
                // One that cannot be compiled is remembered too: it is the same next time.
                value: compile_now().await,
                ttl: Some(SHEET_TTL),
                tags: Vec::new(),
            })
        })
        .await;
    match cached {
        Ok(Some(sheet)) if fingerprint(&sheet.css) == sheet.fingerprint => Some(sheet),
        Ok(None) => None,
        Ok(Some(_)) => {
            tracing::error!(design = %name, "the cache gave back another sheet than was put in; compiled again");
            compile_now().await
        }
        Err(error) => {
            tracing::warn!(%error, "the cache failed; compiling a design directly");
            compile_now().await
        }
    }
}

/// What drawing one designed composition needs beside its parts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawing {
    pub styles: CompositionStyles,
    sheet: Sheet,
    /// The site's looks for a kind of part whatever its design says.
    elements: BTreeMap<String, String>,
    /// The site's screen sizes: a page knows widths, not their names.
    devices: Vec<Device>,
}

/// `{ min?, max? }` (`WindowRange`).
fn range(min: Option<u32>, max: Option<u32>) -> Value {
    let sides = [("min", min), ("max", max)];
    Value::Object(Map::from_iter(sides.into_iter().filter_map(
        |(name, side)| Some((name.to_owned(), Value::from(side?))),
    )))
}

impl Drawing {
    #[cfg(test)]
    pub(crate) fn for_devices(devices: &[Device]) -> Self {
        Self {
            devices: devices.to_vec(),
            ..Self::default()
        }
    }

    /// The widths `device` alone means, as `hide_on` has it.
    fn alone_on(&self, device: &str) -> Option<Value> {
        let all = corlith_design::widths(&self.devices);
        let (_, widths) = all.into_iter().find(|(name, _)| *name == device)?;
        Some(range(widths.min, widths.max))
    }

    /// The widths the looks of `device` hold for: narrower ones too, or wider.
    pub(crate) fn looks_of(&self, device: &str) -> Option<Value> {
        let device = self.devices.iter().find(|known| known.name == device)?;
        let mut widths = range(device.min, device.max);
        if let Some(object) = widths.as_object_mut() {
            object.insert("on".to_owned(), Value::String(device.name.clone()));
        }
        Some(widths)
    }

    /// The widest window of `device` and those narrower.
    pub(crate) fn up_to(&self, device: &str) -> Option<u32> {
        self.devices.iter().find(|known| known.name == device)?.max
    }

    /// What moves as a page is sent it: the `motion` or `scroll` of a part (`ShownMotion`,
    /// `ShownScroll`) or a film behind it, which stands still on the devices `not_on`. One the site no longer has is left out.
    pub(crate) fn moving(
        &self,
        motion: &impl serde::Serialize,
        not_on: Option<&Vec<String>>,
    ) -> Value {
        let mut shown = serde_json::to_value(motion).unwrap_or_default();
        if let Some(object) = shown.as_object_mut() {
            object.remove("not_on");
            let not_on: Vec<Value> = not_on
                .into_iter()
                .flatten()
                .filter_map(|device| self.alone_on(device))
                .collect();
            if !not_on.is_empty() {
                object.insert("not_on".to_owned(), Value::Array(not_on));
            }
        }
        shown
    }

    /// The class names of part `id` of kind `kind`, by area.
    pub(crate) fn classes(&self, id: &str, kind: &str) -> BTreeMap<String, Vec<String>> {
        let mut out = self.sheet.classes.get(id).cloned().unwrap_or_default();
        if let Some(class) = super::site::element_of(kind).and_then(|name| self.elements.get(name))
        {
            out.entry("self".to_owned())
                .or_default()
                .insert(0, class.clone());
        }
        out
    }
}

/// The sheets, frame and class names of `design`, which is that of a composition of revision
/// `revision`; a preview's sheet (`crate::display::is_preview`) is kept as a draft instead: no
/// revision has it.
pub(crate) async fn drawing(ctx: &AppContext, revision: Uuid, design: &OwnDesign) -> Drawing {
    let site = super::site::sheet(ctx).await;
    let sheet = compiled(ctx, design, &site.devices)
        .await
        .unwrap_or_default();
    let mut sheets = vec![format!("{MOUNT}/site/{}.css", site.fingerprint)];
    if !sheet.css.is_empty() {
        let own = if crate::display::is_preview() {
            keep_draft(ctx, &sheet.css).await
        } else {
            Some(format!("{MOUNT}/{revision}/{}.css", sheet.fingerprint))
        };
        sheets.extend(own);
    }
    let page = design.page.clone().unwrap_or_default();
    Drawing {
        styles: CompositionStyles {
            sheets,
            frame: match page.frame.unwrap_or(Frame::Theme) {
                Frame::Theme => "theme",
                Frame::FullWidth => "full_width",
                Frame::Blank => "blank",
            }
            .to_owned(),
            hide_title: page.hide_title.unwrap_or(false),
            reading_bar: page.reading_bar.unwrap_or(false),
            snaps: page.snaps.unwrap_or(false),
            dots: page.dots.unwrap_or(false),
            to_top: (page.to_top.or(site.to_top))
                .and_then(ToTop::shown)
                .map(str::to_owned),
            class: sheet.page.clone(),
        },
        sheet,
        elements: site.elements.clone(),
        devices: site.devices.clone(),
    }
}

/// Keep `css` for a preview; the address it is at for ten minutes.
pub(crate) async fn keep_draft(ctx: &AppContext, css: &str) -> Option<String> {
    let name = hex::encode(rand::random::<[u8; 16]>());
    let kept = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(&format!("design:draft:{name}"), || async {
            Ok(Computed {
                value: Some(css.to_owned()),
                ttl: Some(DRAFT_TTL),
                tags: Vec::new(),
            })
        })
        .await;
    match kept {
        Ok(_) => Some(format!("{MOUNT}/draft/{name}.css")),
        Err(error) => {
            tracing::warn!(%error, "the sheet of a preview could not be kept; it is shown without");
            None
        }
    }
}

/// The page's `page_styles` (`PageStyles` of docs/PAGES.md, "Designer") from its props: the
/// site's sheet, those of designed blocks in the zones and of listed items, then the page's own;
/// frame, title and class are those of the page's own composition. `None` when nothing on the
/// page has a design.
pub fn page_styles(props: &Map<String, Value>) -> Option<Value> {
    page_styles_of(|key| props.get(key))
}

/// [`page_styles`] of the props `prop` gives: what every page is sent with
/// (`crate::shared`).
pub(crate) fn page_styles_of<'a>(prop: impl Fn(&str) -> Option<&'a Value>) -> Option<Value> {
    fn styles_in(value: &Value, out: &mut Vec<CompositionStyles>) {
        match value {
            Value::Array(values) => values.iter().for_each(|value| styles_in(value, out)),
            Value::Object(map) => {
                if map.get("kind").and_then(Value::as_str) == Some("composition") {
                    out.extend(
                        map.get("styles")
                            .and_then(|styles| serde_json::from_value(styles.clone()).ok()),
                    );
                    // The items its listings show may be designed too.
                    if let Some(parts) = map.get("parts") {
                        styles_in(parts, out);
                    }
                } else {
                    map.values().for_each(|value| styles_in(value, out));
                }
            }
            _ => {}
        }
    }
    let within = |key: &str| {
        let mut found = Vec::new();
        if let Some(value) = prop(key) {
            styles_in(value, &mut found);
        }
        found
    };
    let own = within("display");
    // The zones of a page without a layout (sign-in and error pages) come with the theme.
    let mut all = within("theme");
    all.extend(within("layout"));
    all.extend(within("displays"));
    all.extend(own.iter().cloned());
    if all.is_empty() {
        return None;
    }
    let mut sheets: Vec<&String> = Vec::new();
    for sheet in all.iter().flat_map(|styles| &styles.sheets) {
        if !sheets.contains(&sheet) {
            sheets.push(sheet);
        }
    }
    // The site's first: a part's own look wins over a shared one.
    let site = format!("{MOUNT}/site/");
    sheets.sort_by_key(|sheet| !sheet.starts_with(&site));
    let page = own.first();
    Some(serde_json::json!({
        "sheets": sheets,
        "frame": page.map_or("theme", |page| page.frame.as_str()),
        "hide_title": page.is_some_and(|page| page.hide_title),
        "class": page.and_then(|page| page.class.clone()),
        "reading_bar": page.is_some_and(|page| page.reading_bar),
        "snaps": page.is_some_and(|page| page.snaps),
        "dots": page.is_some_and(|page| page.dots),
        // `none` where the page has a design and no button; nothing where the site decides.
        "to_top": page.map(|page| page.to_top.as_deref().unwrap_or("none")),
    }))
}

// ---------------------------------------------------------------------------------------
// Answering
// ---------------------------------------------------------------------------------------

async fn sheet(
    State(ctx): State<AppContext>,
    Path((of, file)): Path<(String, String)>,
) -> Response {
    let Some(name) = file.strip_suffix(".css") else {
        return not_found();
    };
    let found = match of.as_str() {
        "site" => site_sheet(&ctx, name).await,
        "draft" => draft(&ctx, name).await,
        revision => match Uuid::parse_str(revision) {
            Ok(id) if id.hyphenated().to_string() == revision => of_revision(&ctx, id, name).await,
            _ => Ok(Found::Nothing),
        },
    };
    match found {
        Ok(Found::Sheet(css)) => respond(CSS, css.into_bytes()),
        Ok(Found::Newer(css)) => passing(css),
        Ok(Found::Nothing) => not_found(),
        Err(error) => {
            tracing::warn!(%error, "a design's sheet could not be read");
            not_found()
        }
    }
}

enum Found {
    Sheet(String),
    /// Not what was asked for, but what there is now.
    Newer(String),
    Nothing,
}

/// A sheet that is not to be kept under the name it was asked by.
fn passing(css: String) -> Response {
    let mut response = respond(CSS, css.into_bytes());
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

async fn site_sheet(ctx: &AppContext, name: &str) -> Result<Found> {
    if !is_fingerprint(name) {
        return Ok(Found::Nothing);
    }
    let site = super::site::sheet(ctx).await;
    Ok(if site.fingerprint == name {
        Found::Sheet(site.css.clone())
    } else {
        // The site's looks are on every designed page: an old name says nothing.
        Found::Newer(site.css.clone())
    })
}

async fn draft(ctx: &AppContext, name: &str) -> Result<Found> {
    if name.len() != 32 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Found::Nothing);
    }
    let kept: Option<String> = ctx
        .pages
        .kernel_bin()
        .get_json(&format!("design:draft:{name}"))
        .await?;
    Ok(match kept {
        Some(css) if super::check_sheet(&css).is_ok() => Found::Newer(css),
        _ => Found::Nothing,
    })
}

async fn of_revision(ctx: &AppContext, id: Uuid, name: &str) -> Result<Found> {
    if !is_fingerprint(name) {
        return Ok(Found::Nothing);
    }
    let revision = match ctx.entities.get_revision(id).await {
        Ok(revision) => revision,
        Err(Error::NotFound(_)) => return Ok(Found::Nothing),
        Err(error) => return Err(error),
    };
    let entity = match ctx.entities.get_raw(revision.entity_id).await {
        Ok(entity) => entity,
        Err(Error::NotFound(_)) => return Ok(Found::Nothing),
        Err(error) => return Err(error),
    };
    let subtype = match ctx.subtypes.get(&entity.entity_type, &entity.subtype).await {
        Ok(subtype) => subtype,
        Err(Error::NotFound(_)) => return Ok(Found::Nothing),
        Err(error) => return Err(error),
    };
    let devices = super::site::sheet(ctx).await.devices.clone();
    let mut now: Vec<String> = Vec::new();
    for (_, value) in super::designed_values(&subtype, &revision.fields) {
        let Some(Design::Own(design)) =
            Composition::from_value(value).and_then(|composition| composition.design)
        else {
            continue;
        };
        if design.off.is_some() {
            continue;
        }
        if let Some(sheet) = compiled(ctx, &design, &devices).await {
            if sheet.fingerprint == name {
                return Ok(Found::Sheet(sheet.css));
            }
            if !sheet.css.is_empty() && !now.contains(&sheet.css) {
                now.push(sheet.css);
            }
        }
    }
    Ok(if !now.is_empty() && public(ctx, &entity, id).await? {
        Found::Newer(now.concat())
    } else {
        Found::Nothing
    })
}

/// Whether `revision` is what every visitor is shown of `entity`.
async fn public(ctx: &AppContext, entity: &Entity, revision: Uuid) -> Result<bool> {
    if !entity.status || entity.revision_id != revision {
        return Ok(false);
    }
    let anonymous = ctx.access.principal_for(None).await?;
    ctx.entity_access
        .allows(&anonymous, Operation::View, &Target::entity(entity))
        .await
}
