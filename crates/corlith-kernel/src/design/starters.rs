//! What a site keeps for its designers: sections and whole pages to put in again, and the look new
//! parts of a kind start with.
//!
//! One is what the designer's clipboard holds, as text would (`frontend/src/design/clipboard`):
//! parts with their looks, or a look alone. So putting one in is a paste, read by the same rules
//! again whoever wrote it, and a file of one can go to another site. Nothing here is shown to
//! visitors: a page that took one has its own copy.
//!
//! They are entries of the key/value store, which records the files they name
//! (`crate::file_uses`): what is told in a list under `about:<id>`, the parts under `value:<id>`.
//! The parts are written first and removed last, so that one in the list can always be read.

use corlith_auth::Principal;
use corlith_composition::Composition;
use corlith_composition::design::Design;
use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use corlith_entity::{KvLimits, KvNamespace};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::DESIGN_USE;
use crate::context::AppContext;

/// Keep, rename and remove starters. Whoever may design may put them in.
pub const DESIGN_STARTERS: &str = "design.starters";

const NAMESPACE: &str = "design_starters";
const ABOUT: &str = "about:";
const VALUE: &str = "value:";
/// Most of them on a site.
pub const MOST: usize = 500;
/// Most characters of a name or a category.
pub const NAME_CHARS: usize = 80;
/// Largest one, as JSON.
pub const BYTES: usize = 768 * 1024;

/// What one is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum For {
    /// Parts to put into a page.
    Section,
    /// All of a page, with its own settings.
    Page,
    /// The look new parts of the kind `name` start with: one for each kind.
    Default,
}

/// One as a list tells of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub id: Uuid,
    #[serde(rename = "for")]
    pub is_for: For,
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub saved_at: chrono::DateTime<chrono::Utc>,
}

fn store(ctx: &AppContext) -> Result<KvNamespace> {
    let limits = KvLimits {
        max_value_bytes: BYTES + 1024,
        max_namespace_bytes: 64 * 1024 * 1024,
        ..KvLimits::default()
    };
    Ok(ctx
        .kv
        .limited(limits)
        .namespace(Identifier::new(NAMESPACE)?))
}

/// All of them, by category and name.
pub async fn all(ctx: &AppContext, principal: &Principal) -> Result<Vec<About>> {
    principal.require(DESIGN_USE)?;
    let store = store(ctx)?;
    let mut out = Vec::new();
    for key in store.keys(ABOUT).await? {
        let about = store.get(&key).await?.map(serde_json::from_value::<About>);
        match about {
            Some(Ok(about)) => out.push(about),
            Some(Err(error)) => {
                tracing::warn!(%error, key, "a saved section cannot be read; it is not listed");
            }
            // Removed meanwhile.
            None => {}
        }
    }
    out.sort_by(|a, b| {
        (&a.category, a.name.to_lowercase(), a.id).cmp(&(&b.category, b.name.to_lowercase(), b.id))
    });
    Ok(out)
}

/// One, with what it holds.
#[derive(Debug, Clone, Serialize)]
pub struct Kept {
    pub about: About,
    pub value: Value,
    /// The files it shows, by id, for the canvas: only those `principal` may see.
    pub files: Map<String, Value>,
}

pub async fn get(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<Kept> {
    principal.require(DESIGN_USE)?;
    let store = store(ctx)?;
    let (about, value) = (about(&store, id).await?, value(&store, id).await?);
    let mut files = Map::new();
    let shown = read(about.is_for, &value).map(|parts| parts.files());
    for (file, _) in shown.unwrap_or_default() {
        match ctx.media.files().get(file).await {
            Ok(file) if ctx.media.may_view(ctx, principal, &file).await? => {
                let view = serde_json::to_value(ctx.media.view(&file)).map_err(Error::internal)?;
                files.insert(file.id.to_string(), view);
            }
            Ok(_) | Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Kept {
        about,
        value,
        files,
    })
}

async fn about(store: &KvNamespace, id: Uuid) -> Result<About> {
    let stored = store.get(&format!("{ABOUT}{id}")).await?;
    let stored = stored.ok_or_else(|| Error::not_found("page"))?;
    serde_json::from_value(stored).map_err(Error::internal)
}

async fn value(store: &KvNamespace, id: Uuid) -> Result<Value> {
    let stored = store.get(&format!("{VALUE}{id}")).await?;
    stored.ok_or_else(|| Error::not_found("page"))
}

fn named(name: &str, needed: bool, field: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if (needed && name.is_empty()) || name.chars().count() > NAME_CHARS {
        return Err(Error::invalid(
            field,
            msg!("kernel-design-starter-name", most = NAME_CHARS),
        ));
    }
    Ok(name)
}

/// The parts and looks in `value`, when it is what the designer copies for `is_for`.
fn read(is_for: For, value: &Value) -> Option<Composition> {
    Composition::from_value(&as_page(is_for, value)?)
}

/// [`read`], as a page would store it.
fn as_page(is_for: For, value: &Value) -> Option<Value> {
    let value = value.as_object()?;
    let holds = value.get("corlith").and_then(Value::as_str)?;
    if value.get("version").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let (parts, looks) = match (is_for, holds) {
        (For::Section | For::Page, "parts") => (
            value
                .get("parts")
                .filter(|parts| parts.as_array().is_some_and(|parts| !parts.is_empty()))?
                .clone(),
            value.get("design")?.clone(),
        ),
        (For::Default, "look") => (
            json!([{ "kind": "box", "id": "a", "parts": [] }]),
            json!({ "a": value.get("look")? }),
        ),
        _ => return None,
    };
    let mut design = Map::from_iter([("version".to_owned(), json!(1))]);
    if looks.as_object().is_some_and(|looks| !looks.is_empty()) {
        design.insert("parts".to_owned(), looks);
    }
    if let Some(page) = value.get("page") {
        design.insert("page".to_owned(), page.clone());
    }
    Some(json!({ "parts": parts, "design": design }))
}

/// Keep `value`. One for a kind of part takes the place of the one before it. Problems are keyed
/// `name`, `category` or `value`.
pub async fn keep(
    ctx: &AppContext,
    principal: &Principal,
    is_for: For,
    name: &str,
    category: &str,
    value: &Value,
) -> Result<About> {
    principal.require(DESIGN_USE)?;
    principal.require(DESIGN_STARTERS)?;
    let (name, category) = (
        named(name, true, "name")?,
        named(category, false, "category")?,
    );
    if serde_json::to_vec(value).map_err(Error::internal)?.len() > BYTES {
        let most = BYTES / 1024;
        return Err(Error::invalid(
            "value",
            msg!("kernel-design-starter-large", most = most),
        ));
    }
    let shape = || Error::invalid("value", msg!("kernel-design-starter-shape"));
    let page = as_page(is_for, value).ok_or_else(shape)?;
    let composition = Composition::from_value(&page).ok_or_else(shape)?;
    let problems = if is_for == For::Default {
        look_problems(ctx, principal, &page, &composition).await
    } else {
        // As a page with it is checked: nobody is handed what could not be saved, and its keeper
        // names no item they may not see.
        crate::composition::problems_alone(ctx, principal, &page).await?
    };
    if !problems.is_empty() {
        let mut errors = ValidationErrors::new();
        for problem in problems {
            errors.add("value", problem);
        }
        errors.into_result()?;
    }
    for (file, _) in composition.files() {
        let may = match ctx.media.files().get(file).await {
            Ok(file) => ctx.media.may_view(ctx, principal, &file).await?,
            // An empty place, which the designer shows as one.
            Err(Error::NotFound(_)) => true,
            Err(error) => return Err(error),
        };
        if !may {
            return Err(Error::invalid("value", msg!("kernel-design-starter-file")));
        }
    }
    let known = all(ctx, principal).await?;
    let before = (is_for == For::Default)
        .then(|| {
            known
                .iter()
                .find(|one| one.is_for == is_for && one.name == name)
        })
        .flatten();
    if before.is_none() && known.len() >= MOST {
        return Err(Error::invalid(
            "value",
            msg!("kernel-design-starter-many", most = MOST),
        ));
    }
    let about = About {
        id: before.map_or_else(Uuid::now_v7, |before| before.id),
        is_for,
        name,
        category,
        saved_at: chrono::Utc::now(),
    };
    let store = store(ctx)?;
    store.set(&format!("{VALUE}{}", about.id), value).await?;
    write(&store, &about).await?;
    Ok(about)
}

/// What is wrong with a look alone, which stands on no part of its kind here: whether it can be
/// drawn, and whether it needs a permission.
async fn look_problems(
    ctx: &AppContext,
    principal: &Principal,
    page: &Value,
    composition: &Composition,
) -> Vec<Text> {
    let mut problems = super::check_change(
        Some(principal),
        None,
        Some(page),
        super::Translated::default(),
    );
    if let Some(own) = composition.design.as_ref().and_then(Design::own) {
        let devices = super::site::sheet(ctx).await.devices.clone();
        if let Err(fault) = super::serve::compile(own, &devices) {
            problems.push(msg!("kernel-design-not-compiled", problem = fault.to_string()).into());
        }
    }
    problems
}

async fn write(store: &KvNamespace, about: &About) -> Result<()> {
    let told = serde_json::to_value(about).map_err(Error::internal)?;
    store.set(&format!("{ABOUT}{}", about.id), &told).await
}

/// Give one another name and category.
pub async fn rename(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    name: &str,
    category: &str,
) -> Result<About> {
    principal.require(DESIGN_USE)?;
    principal.require(DESIGN_STARTERS)?;
    let store = store(ctx)?;
    let mut about = about(&store, id).await?;
    if about.is_for == For::Default {
        // Its name is the kind it is for.
        return Err(Error::not_found("page"));
    }
    about.name = named(name, true, "name")?;
    about.category = named(category, false, "category")?;
    write(&store, &about).await?;
    Ok(about)
}

/// Remove one; whether it was there. Pages that took it keep what they have.
pub async fn remove(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<bool> {
    principal.require(DESIGN_USE)?;
    principal.require(DESIGN_STARTERS)?;
    let store = store(ctx)?;
    let there = store.delete(&format!("{ABOUT}{id}")).await?;
    store.delete(&format!("{VALUE}{id}")).await?;
    Ok(there)
}

/// The look new parts of a kind start with, by kind, for the designer.
pub async fn defaults(ctx: &AppContext, principal: &Principal) -> Result<Map<String, Value>> {
    if !principal.can(DESIGN_USE) {
        return Ok(Map::new());
    }
    let store = store(ctx)?;
    let mut out = Map::new();
    for about in all(ctx, principal).await? {
        if about.is_for == For::Default {
            match value(&store, about.id).await {
                Ok(value) => {
                    out.insert(about.name, value);
                }
                Err(Error::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(out)
}
