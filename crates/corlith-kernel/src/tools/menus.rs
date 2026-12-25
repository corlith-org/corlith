//! The menu tools (ARCHITECTURE "Tools", "Content tools"): a menu made and given another label, and
//! its links read and changed one at
//! a time, each change through the gate's own save of the menu (`menus.administer`; every new
//! link to an item or a term checked against what the caller may view; recorded `menu.update`).
//!
//! One tool, one effect (forty-first review): adding and changing a link are writes, removing one
//! is destructive — confirmed, never run for an API token on any front and not offered to agents,
//! who may ask for it through the approval inbox. A link's `id` is its stable key within its menu: the tools,
//! and files, name a link by it. Each change is planned on the menu as stored and made again on
//! the menu as stored when it is committed, and saved only if the stored menu is still the one it
//! was made on (`paths::save_menu_over`, under the gate's lock): two changes at once never lose
//! one — the later is a conflict (forty-third review AJ10).

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_paths::menu::{LinkTarget, Menu, MenuLink};
use corlith_tools::{CliShape, Definition, Description, Effect, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;

/// Who administers menus (declared by the paths module).
const MENUS_ADMINISTER: &str = crate::paths::MENUS_ADMINISTER;

/// Every menu tool, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(MenuList)?
        .with_preview(MenuMade(&MENU_CREATE_TOOL))?
        .with_preview(MenuMade(&MENU_RENAME_TOOL))?
        .with_preview(MenuChange(&MENU_ADD_TOOL))?
        .with_preview(MenuChange(&MENU_UPDATE_TOOL))?
        .with_preview(MenuChange(&MENU_REMOVE_TOOL))
}

// ---------------------------------------------------------------------------------------
// menu.list
// ---------------------------------------------------------------------------------------

const MENU_LIST_TOOL: Definition = Definition {
    name: "menu.list",
    summary: "Every menu's links as stored, depth first (each with its menu, its key and its parent's).",
    permissions: &[MENUS_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("links"),
        ..CliShape::words(&["menu", "list"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LinkRow {
    /// The menu it is in.
    menu: String,
    /// Its key, stable within its menu.
    id: String,
    title: String,
    /// `item`, `term`, `path` or `url`.
    kind: String,
    /// The item's or term's id, the path or the URL.
    target: String,
    /// The key of the link it is below (none: the top level).
    parent: Option<String>,
    /// 1 for a top-level link.
    depth: usize,
    position: i32,
    enabled: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct MenuLinks {
    links: Vec<LinkRow>,
}

fn kind_and_target(target: &LinkTarget) -> (&'static str, String) {
    match target {
        LinkTarget::Item { id } => ("item", id.to_string()),
        LinkTarget::Term { id } => ("term", id.to_string()),
        LinkTarget::KeyedItem(name) => ("item", name.to_string()),
        LinkTarget::KeyedTerm(name) => ("term", name.to_string()),
        LinkTarget::Path { path } => ("path", path.clone()),
        LinkTarget::Url { url } => ("url", url.clone()),
    }
}

fn rows_of(menu: &Menu) -> Vec<LinkRow> {
    menu.flatten()
        .into_iter()
        .map(|(depth, parent, link)| {
            let (kind, target) = kind_and_target(&link.target);
            LinkRow {
                menu: menu.name.to_string(),
                id: link.id.clone(),
                title: link.title.clone(),
                kind: kind.to_owned(),
                target,
                parent: parent.map(str::to_owned),
                depth,
                position: link.position,
                enabled: link.enabled,
            }
        })
        .collect()
}

struct MenuList;

#[async_trait]
impl Tool<AppContext, Invoker> for MenuList {
    type Input = super::defs::Nothing;
    type Output = MenuLinks;
    type Plan = MenuLinks;

    fn definition(&self) -> &'static Definition {
        &MENU_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: super::defs::Nothing) -> Result<MenuLinks> {
        Ok(MenuLinks {
            links: site.menus().await?.iter().flat_map(rows_of).collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, links: MenuLinks) -> Result<MenuLinks> {
        Ok(links)
    }

    fn text(&self, output: &MenuLinks) -> Vec<String> {
        if output.links.is_empty() {
            return vec!["No links.".to_owned()];
        }
        output
            .links
            .iter()
            .map(|row| {
                format!(
                    "{}: {}{} {} ({} {}){}",
                    row.menu,
                    "  ".repeat(row.depth.saturating_sub(1)),
                    row.id,
                    row.title,
                    row.kind,
                    row.target,
                    if row.enabled { "" } else { " [disabled]" }
                )
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// menu.create, menu.rename
// ---------------------------------------------------------------------------------------

const MENU_CREATE_TOOL: Definition = Definition {
    name: "menu.create",
    summary: "Make an empty menu. It is shown where a placement of the site puts it. Refused when the name is in use.",
    audit: Some(actions::MENU_CREATE.name()),
    cli: CliShape {
        positional: &["menu", "label"],
        ..CliShape::words(&["menu", "create"])
    },
    ..MENU_ADD_TOOL
};

const MENU_RENAME_TOOL: Definition = Definition {
    name: "menu.rename",
    summary: "Change what people call a menu. Its key and its links stay.",
    idempotent: true,
    cli: CliShape {
        positional: &["menu", "label"],
        ..CliShape::words(&["menu", "rename"])
    },
    ..MENU_ADD_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct MenuInput {
    /// The menu's key, e.g. `service`: lower-case letters, digits and `_`, beginning with a
    /// letter. It cannot be changed later.
    menu: String,
    /// What people call it, e.g. `Service`.
    label: String,
}

/// What was done to a menu, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct MenuNamed {
    menu: String,
    label: String,
    /// `created` or `renamed`.
    outcome: String,
    /// The label it had.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

/// The menu as it would be, and as it is if there is one.
pub(super) struct MenuNaming {
    base: Option<Menu>,
    after: Menu,
}

/// `menu.create` or `menu.rename`, as its definition says.
struct MenuMade(&'static Definition);

fn named(after: &Menu, before: Option<String>, dry_run: bool) -> MenuNamed {
    MenuNamed {
        menu: after.name.to_string(),
        label: after.label.clone(),
        outcome: if before.is_some() {
            "renamed"
        } else {
            "created"
        }
        .to_owned(),
        before,
        dry_run,
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for MenuMade {
    type Input = MenuInput;
    type Output = MenuNamed;
    type Plan = MenuNaming;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, input: MenuInput) -> Result<MenuNaming> {
        if self.0.name == MENU_CREATE_TOOL.name {
            return Ok(MenuNaming {
                base: None,
                after: site.new_menu(&input.menu, &input.label).await?,
            });
        }
        let base = site.menu(input.menu.trim()).await?;
        let after = Menu {
            label: input.label,
            ..base.clone()
        }
        .normalised()
        .map_err(Error::Validation)?;
        Ok(MenuNaming {
            base: Some(base),
            after,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: MenuNaming) -> Result<MenuNamed> {
        let MenuNaming { base, after } = plan;
        let before = base.as_ref().map(|menu| menu.label.clone());
        let stored = match base {
            None => site.create_menu(after.name.as_str(), &after.label).await?,
            Some(base) => site.relabel_menu(base, &after.label).await?,
        };
        Ok(named(&stored, before, false))
    }

    fn text(&self, output: &MenuNamed) -> Vec<String> {
        let line = match &output.before {
            None => format!(
                "Menu {} ({}) made, without links",
                output.menu, output.label
            ),
            Some(before) => format!("Menu {}: {before} is now {}", output.menu, output.label),
        };
        super::defs::said(vec![line], output.dry_run)
    }
}

impl Preview<AppContext, Invoker> for MenuMade {
    fn preview(&self, plan: &MenuNaming) -> MenuNamed {
        let before = plan.base.as_ref().map(|menu| menu.label.clone());
        named(&plan.after, before, true)
    }

    fn footing(&self, plan: &MenuNaming) -> String {
        plan.base.as_ref().map(stands_on).unwrap_or_default()
    }
}

/// What a change of `menu` stands on: the whole of it.
fn stands_on(menu: &Menu) -> String {
    format!(
        "menu {}",
        super::digest(&serde_json::json!(menu).to_string())
    )
}

// ---------------------------------------------------------------------------------------
// menu.add, menu.update, menu.remove
// ---------------------------------------------------------------------------------------

const MENU_ADD_TOOL: Definition = Definition {
    name: "menu.add",
    summary: "Add one link to a menu: to an item or a term (by id), a path of this site or another site's URL.",
    permissions: &[MENUS_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::MENU_UPDATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["menu", "id"],
        ..CliShape::words(&["menu", "add"])
    },
    not_on: &[],
};

const MENU_UPDATE_TOOL: Definition = Definition {
    name: "menu.update",
    summary: "Change one link of a menu: its title, where it points, its position, whether it is shown, and the link it is below (`parent`, or `top` for none; the links below it move with it).",
    idempotent: true,
    cli: CliShape {
        positional: &["menu", "id"],
        ..CliShape::words(&["menu", "update"])
    },
    ..MENU_ADD_TOOL
};

const MENU_REMOVE_TOOL: Definition = Definition {
    name: "menu.remove",
    summary: "Remove one link (without links below it) from a menu. Destructive: confirmed, never run for an API token on any front and not offered to agents; both may ask a person for it through the approval inbox (`approval.ask`), where the site takes requests.",
    effect: Effect::Destructive,
    idempotent: false,
    cli: CliShape {
        positional: &["menu", "id"],
        ..CliShape::words(&["menu", "remove"])
    },
    ..MENU_ADD_TOOL
};

/// What a menu tool asks: the menu, the link's key, and what to set (each tool reads what it
/// needs: `menu.remove` only the first two).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkInput {
    /// The menu, e.g. `main`.
    menu: String,
    /// The link's key within the menu: lower-case letters, digits, `-` and `_`.
    id: String,
    /// The text shown (an item's or a term's title when empty).
    #[serde(default)]
    title: Option<String>,
    /// Point at this content item: its id, or `key:<type>/<key>`.
    #[serde(default)]
    item: Option<String>,
    /// Point at this term: its id, or `key:<term set>/<key>`.
    #[serde(default)]
    term: Option<String>,
    /// Point at this path of the site, e.g. `/about`.
    #[serde(default)]
    path: Option<String>,
    /// Point at this URL of another site (`https:`, `mailto:`, `tel:`).
    #[serde(default)]
    url: Option<String>,
    /// Put it below the link with this key (`menu.add`, `menu.update`).
    #[serde(default)]
    parent: Option<String>,
    /// Move it to the top level (`menu.update`).
    #[serde(default)]
    top: bool,
    /// Its position among its siblings (lower first).
    #[serde(default)]
    position: Option<i64>,
    /// Hide it.
    #[serde(default)]
    disable: bool,
    /// Show it again (`menu.update`).
    #[serde(default)]
    enable: bool,
}

/// `text` — an id, or `key:<type>/<key>` — as the id of the item or term it names, of
/// `entity_type`, which the caller may view: one answer (`not_found`) for a key or an id that
/// names nothing, an item of another kind, and one the caller may not view — so neither the plan
/// nor a dry run tells a hidden item from none, and the plan refuses what the gate's check at the
/// commit would (forty-third review AJ6).
async fn resolved(
    site: &Reads<'_>,
    entity_type: &str,
    text: Option<String>,
    field: &'static str,
) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let id = match text.trim().strip_prefix(crate::keys::KEY_PREFIX) {
        Some(named) => {
            let (type_name, key) = named
                .split_once('/')
                .ok_or_else(|| Error::invalid(field, "an id, or `key:<type>/<key>`"))?;
            let subtype = site.item_type(entity_type, type_name).await?;
            site.item_id(&subtype, &format!("{}{key}", crate::keys::KEY_PREFIX))
                .await?
        }
        None => Uuid::try_parse(text.trim()).map_err(|_| Error::invalid(field, "an id"))?,
    };
    site.viewable_of_type(entity_type, id).await?;
    Ok(Some(id.to_string()))
}

/// One change of one link.
#[derive(Debug, Clone)]
pub(super) enum LinkChange {
    Add {
        parent: Option<String>,
        link: MenuLink,
    },
    Update {
        id: String,
        title: Option<String>,
        target: Option<LinkTarget>,
        position: Option<i32>,
        enabled: Option<bool>,
        /// The link to be below, or none for the top level (`None`: where it is).
        parent: Option<Option<String>>,
    },
    Remove {
        id: String,
    },
}

/// Where `input` points, if it names a target: exactly one of `item`, `term`, `path`, `url`.
fn target_of(input: &LinkInput) -> Result<Option<LinkTarget>> {
    let id = |text: &str, field: &'static str| {
        Uuid::try_parse(text.trim()).map_err(|_| Error::invalid(field, "an id"))
    };
    let mut targets = Vec::new();
    if let Some(item) = &input.item {
        targets.push(LinkTarget::Item {
            id: id(item, "item")?,
        });
    }
    if let Some(term) = &input.term {
        targets.push(LinkTarget::Term {
            id: id(term, "term")?,
        });
    }
    if let Some(path) = &input.path {
        targets.push(LinkTarget::Path { path: path.clone() });
    }
    if let Some(url) = &input.url {
        targets.push(LinkTarget::Url { url: url.clone() });
    }
    match targets.len() {
        0 => Ok(None),
        1 => Ok(targets.pop()),
        _ => Err(Error::invalid(
            "target",
            "name one of `item`, `term`, `path` and `url`",
        )),
    }
}

fn position_of(position: Option<i64>) -> Result<Option<i32>> {
    position
        .map(|position| {
            i32::try_from(position).map_err(|_| Error::invalid("position", "out of range"))
        })
        .transpose()
}

/// The link with key `id` among `links`, at any depth.
fn find_mut<'a>(links: &'a mut [MenuLink], id: &str) -> Option<&'a mut MenuLink> {
    for link in links {
        if link.id == id {
            return Some(link);
        }
        if let Some(found) = find_mut(&mut link.children, id) {
            return Some(found);
        }
    }
    None
}

/// `links` without the link with key `id`, if it is there and has no links below it.
fn removed(links: &mut Vec<MenuLink>, id: &str) -> Result<bool> {
    if let Some(at) = links.iter().position(|link| link.id == id) {
        if !links[at].children.is_empty() {
            return Err(Error::invalid(
                "id",
                "it has links below it: remove those first",
            ));
        }
        links.remove(at);
        return Ok(true);
    }
    for link in links.iter_mut() {
        if removed(&mut link.children, id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The link with key `id` taken out of `links`, with the links below it, and the key of the link it
/// was below.
fn taken(links: &mut Vec<MenuLink>, id: &str) -> Option<(Option<String>, MenuLink)> {
    if let Some(at) = links.iter().position(|link| link.id == id) {
        return Some((None, links.remove(at)));
    }
    links.iter_mut().find_map(|link| {
        let (at, found) = taken(&mut link.children, id)?;
        Some((at.or_else(|| Some(link.id.clone())), found))
    })
}

/// The link with key `id`, and the links below it, moved below `parent` (none: to the top level);
/// one that is there already keeps its place. Never below itself: taken out with everything below
/// it, it leaves no such parent.
fn moved(links: &mut Vec<MenuLink>, id: &str, parent: Option<&str>) -> Result<()> {
    let mut left = links.clone();
    let (at, link) = taken(&mut left, id).ok_or_else(|| unknown_link(id))?;
    if at.as_deref() == parent {
        return Ok(());
    }
    match parent {
        None => left.push(link),
        Some(parent) if find_mut(links, parent).is_none() => return Err(unknown_link(parent)),
        Some(parent) => find_mut(&mut left, parent)
            .ok_or_else(|| Error::invalid("parent", "a link cannot be below itself"))?
            .children
            .push(link),
    }
    *links = left;
    Ok(())
}

fn unknown_link(id: &str) -> Error {
    Error::not_found(format!("link `{id}`"))
}

/// `menu`'s links with `change` made, checked as the menu would be saved (titles, targets,
/// depth, the number of links). A pure function of the menu as stored: the plan makes it to
/// decide, the commit again on the menu as it is then.
pub(super) fn apply(menu: &Menu, change: &LinkChange) -> Result<Vec<MenuLink>> {
    let mut links = menu.links.clone();
    match change {
        LinkChange::Add { parent, link } => {
            if find_mut(&mut links, &link.id).is_some() {
                return Err(Error::invalid(
                    "id",
                    "the menu already has a link with this key",
                ));
            }
            match parent {
                None => links.push(link.clone()),
                Some(parent) => find_mut(&mut links, parent)
                    .ok_or_else(|| unknown_link(parent))?
                    .children
                    .push(link.clone()),
            }
        }
        LinkChange::Update {
            id,
            title,
            target,
            position,
            enabled,
            parent,
        } => {
            if let Some(parent) = parent {
                moved(&mut links, id, parent.as_deref())?;
            }
            let link = find_mut(&mut links, id).ok_or_else(|| unknown_link(id))?;
            if let Some(title) = title {
                link.title.clone_from(title);
            }
            if let Some(target) = target {
                link.target = target.clone();
            }
            if let Some(position) = position {
                link.position = *position;
            }
            if let Some(enabled) = enabled {
                link.enabled = *enabled;
            }
        }
        LinkChange::Remove { id } => {
            if !removed(&mut links, id)? {
                return Err(unknown_link(id));
            }
        }
    }
    Menu {
        links,
        ..menu.clone()
    }
    .normalised()
    .map(|menu| menu.links)
    .map_err(Error::Validation)
}

/// A link change planned: the menu, the change, and what the menu holds after it.
pub(super) struct MenuPlan {
    menu: String,
    change: LinkChange,
    links: usize,
    /// The menu the change was planned on.
    base: Menu,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LinkChanged {
    menu: String,
    /// The link's key.
    id: String,
    /// `added`, `updated` or `removed`.
    outcome: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    /// How many links the menu holds after it.
    links: usize,
}

/// `menu.add`, `menu.update` or `menu.remove`, as its definition says.
struct MenuChange(&'static Definition);

impl MenuChange {
    fn outcome(&self) -> &'static str {
        if self.0.name == MENU_ADD_TOOL.name {
            "added"
        } else if self.0.name == MENU_UPDATE_TOOL.name {
            "updated"
        } else {
            "removed"
        }
    }

    /// The change `input` asks of this tool.
    fn change_of(&self, input: &LinkInput) -> Result<LinkChange> {
        let target = target_of(input)?;
        let position = position_of(input.position)?;
        if input.enable && input.disable {
            return Err(Error::invalid("enable", "not both `enable` and `disable`"));
        }
        match self.outcome() {
            "added" => {
                let target = target.ok_or_else(|| {
                    Error::invalid("target", "name one of `item`, `term`, `path` and `url`")
                })?;
                if input.enable {
                    return Err(Error::invalid(
                        "enable",
                        "a new link is shown unless `disable`",
                    ));
                }
                if input.top {
                    return Err(Error::invalid(
                        "top",
                        "a new link is at the top level unless `parent`",
                    ));
                }
                Ok(LinkChange::Add {
                    parent: input.parent.clone(),
                    link: MenuLink {
                        id: input.id.clone(),
                        title: input.title.clone().unwrap_or_default(),
                        target,
                        position: position.unwrap_or_default(),
                        enabled: !input.disable,
                        children: Vec::new(),
                    },
                })
            }
            "updated" => {
                if input.parent.is_some() && input.top {
                    return Err(Error::invalid("parent", "not both `parent` and `top`"));
                }
                Ok(LinkChange::Update {
                    id: input.id.clone(),
                    title: input.title.clone(),
                    target,
                    position,
                    enabled: if input.enable {
                        Some(true)
                    } else if input.disable {
                        Some(false)
                    } else {
                        None
                    },
                    parent: match &input.parent {
                        Some(parent) => Some(Some(parent.trim().to_owned())),
                        None => input.top.then_some(None),
                    },
                })
            }
            _ => {
                let given = input.title.is_some()
                    || target.is_some()
                    || input.parent.is_some()
                    || input.top
                    || position.is_some()
                    || input.enable
                    || input.disable;
                if given {
                    return Err(Error::invalid(
                        "id",
                        "a removal takes the menu and the key only",
                    ));
                }
                Ok(LinkChange::Remove {
                    id: input.id.clone(),
                })
            }
        }
    }

    fn changed(&self, plan: &MenuPlan, dry_run: bool, links: usize) -> LinkChanged {
        let id = match &plan.change {
            LinkChange::Add { link, .. } => link.id.clone(),
            LinkChange::Update { id, .. } | LinkChange::Remove { id } => id.clone(),
        };
        LinkChanged {
            menu: plan.menu.clone(),
            id,
            outcome: self.outcome().to_owned(),
            dry_run,
            links,
        }
    }
}

fn count(links: &[MenuLink]) -> usize {
    links.iter().map(|link| 1 + count(&link.children)).sum()
}

#[async_trait]
impl Tool<AppContext, Invoker> for MenuChange {
    type Input = LinkInput;
    type Output = LinkChanged;
    type Plan = MenuPlan;

    fn definition(&self) -> &'static Definition {
        self.0
    }

    async fn plan(&self, site: &Reads<'_>, mut input: LinkInput) -> Result<MenuPlan> {
        // A link names an item or a term by its key as by its id: resolved here, once, to the
        // id the menu stores (the gate checks the caller may view it).
        input.item = resolved(site, crate::CONTENT, input.item.take(), "item").await?;
        input.term = resolved(site, crate::terms::TERM, input.term.take(), "term").await?;
        let change = self.change_of(&input)?;
        let menu = site.menu(input.menu.trim()).await?;
        let links = apply(&menu, &change)?;
        Ok(MenuPlan {
            menu: menu.name.to_string(),
            change,
            links: count(&links),
            base: menu,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: MenuPlan) -> Result<LinkChanged> {
        let (change, base) = (plan.change.clone(), plan.base.clone());
        let menu = site
            .change_menu(&plan.menu, &move |stored: &Menu| {
                // What is removed is what was shown: the menu as it was planned on.
                if matches!(change, LinkChange::Remove { .. }) && *stored != base {
                    return Err(Error::conflict(
                        corlith_core::Text::from(corlith_core::msg!("kernel-paths-menu-changed"))
                            .current(),
                    ));
                }
                apply(stored, &change)
            })
            .await?;
        Ok(self.changed(&plan, false, count(&menu.links)))
    }

    fn text(&self, output: &LinkChanged) -> Vec<String> {
        let line = format!(
            "{}: link {} {} ({} links)",
            output.menu, output.id, output.outcome, output.links
        );
        if output.dry_run {
            vec![format!("Dry run: {line}; nothing was changed.")]
        } else {
            vec![line]
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for MenuChange {
    fn preview(&self, plan: &MenuPlan) -> LinkChanged {
        self.changed(plan, true, plan.links)
    }

    /// Only a removal can be asked for; it stands on the whole menu.
    fn basis(&self, plan: &MenuPlan) -> Option<String> {
        matches!(plan.change, LinkChange::Remove { .. })
            .then(|| serde_json::to_string(&plan.base).ok())
            .flatten()
            .map(|menu| format!("menu {}", super::digest(&menu)))
    }

    /// Any change of a link stands on the whole menu.
    fn footing(&self, plan: &MenuPlan) -> String {
        stands_on(&plan.base)
    }

    async fn describe(&self, site: &Reads<'_>, plan: &MenuPlan) -> Result<Description> {
        match &plan.change {
            LinkChange::Remove { id } => site.describe_unlinking(&plan.base, id).await,
            LinkChange::Add { .. } | LinkChange::Update { .. } => Err(Error::access_denied(
                "only the removal of a link can be asked for",
            )),
        }
    }
}
