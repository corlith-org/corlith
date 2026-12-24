//! The links of a menu: what a run adds to the menu here, what it brings up to date and what it
//! leaves. Decided against the menu as it stands, by the same function for a dry run and a run;
//! made on the menu as it is stored when it is saved.

use std::collections::{BTreeMap, BTreeSet};

use corlith_import::{LinkTo, foreign_key, plain_line};
use corlith_paths::menu::{
    LinkTarget, MAX_DEPTH, MAX_POSITION, MAX_TITLE_CHARS, Menu, MenuLink, clean_text,
};
use corlith_paths::target::{LinkUrl, Target, parse_link};
use serde_json::json;

use super::entry::Known;
use super::places::shown;
use super::plan::Plan;
use crate::imports::{self, Record};

/// A link as the file wants it here, below another or at the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    pub parent: Option<String>,
    /// Without the links below it.
    pub link: MenuLink,
}

impl Wanted {
    /// Whether `link`, below `parent`, says the same already.
    fn is(&self, link: &MenuLink, parent: Option<&str>) -> bool {
        let own = &self.link;
        self.parent.as_deref() == parent
            && (&own.title, &own.target, own.position, own.enabled)
                == (&link.title, &link.target, link.position, link.enabled)
    }
}

/// What becomes of a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    New(Wanted),
    /// It was brought, nobody changed it since, and the file says something else now.
    Update(Wanted, Record),
    /// It is as the file says, and the record of it is not.
    Known(Wanted, Record),
    Unchanged,
    /// Left as it is here.
    Kept(&'static str),
    Refused(String),
}

impl What {
    pub(super) fn wanted(&self) -> Option<&Wanted> {
        match self {
            Self::New(wanted) | Self::Update(wanted, _) | Self::Known(wanted, _) => Some(wanted),
            Self::Unchanged | Self::Kept(_) | Self::Refused(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Decision<'a> {
    pub of: &'a corlith_import::MenuLink,
    pub what: What,
    /// What comes otherwise than it was.
    pub note: Option<&'static str>,
}

pub(super) const CHANGED_HERE: &str =
    "it was changed here since the import, and in the file: it is left as it is";
const AT_THE_TOP: &str =
    "the link it was below is not here, or as deep as links go: it stands at the top";

/// What becomes of each link of `menu`, in the menu that has `here` now.
pub(super) fn decide<'a>(
    plan: &'a Plan,
    known: &Known,
    menu: &corlith_import::Menu,
    here: &[MenuLink],
    records: &BTreeMap<String, Record>,
) -> Vec<Decision<'a>> {
    let numbered: BTreeMap<(&str, &str), String> = plan
        .survey
        .terms
        .values()
        .filter_map(|term| Some(((term.set.as_str(), term.number.as_deref()?), term.id())))
        .collect();
    let mut tree = here.to_vec();
    let mut left: Vec<&corlith_import::MenuLink> = plan
        .survey
        .menu_links
        .iter()
        .filter(|link| link.menu.as_ref() == Some(&menu.id))
        .collect();
    let of_menu: BTreeSet<&str> = left.iter().map(|link| link.id.as_str()).collect();
    let mut settled: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        // Those whose parent is settled; when there are none, they are below one another.
        let (mut ready, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|link| {
            link.parent
                .as_deref()
                .is_none_or(|parent| !of_menu.contains(parent) || settled.contains(parent))
        });
        left = rest;
        if ready.is_empty() {
            ready = std::mem::take(&mut left);
        }
        for link in ready {
            settled.insert(&link.id);
            let id = link_id(&plan.of_site, &link.id);
            let above = link
                .parent
                .as_ref()
                .map(|parent| link_id(&plan.of_site, parent));
            let parent = above
                .as_deref()
                .filter(|above| at(&tree, above).is_some_and(|found| found.depth < MAX_DEPTH));
            let note = (above.is_some() && parent.is_none()).then_some(AT_THE_TOP);
            let wanted = target(plan, known, &numbered, &link.to)
                .map(|target| wanted(link, id, target, parent.map(str::to_owned)));
            let record = records.get(&foreign_key(&link.id));
            let what = one(&tree, wanted, record);
            if let Some(wanted) = what.wanted() {
                put(&mut tree, wanted);
            }
            let note = note.filter(|_| matches!(what, What::New(_) | What::Update(..)));
            out.push(Decision {
                of: link,
                what,
                note,
            });
        }
    }
    out
}

fn one(tree: &[MenuLink], wanted: Result<Wanted, String>, record: Option<&Record>) -> What {
    let Some(record) = record else {
        return match wanted {
            Ok(wanted) => What::New(wanted),
            Err(why) => What::Refused(why),
        };
    };
    let Some(found) = at(tree, &record.target) else {
        return What::Kept("it was deleted here since: it is not made again");
    };
    // What it leads to is not here any more: the link stays as it was made.
    let Ok(wanted) = wanted else {
        return What::Kept("what it leads to in the file is not here: it is left as it is");
    };
    let as_left = imports::link_as_left(found.link, found.parent, &record.digest);
    if wanted.is(found.link, found.parent) {
        return if imports::link_digest(found.link, found.parent) == record.digest {
            What::Unchanged
        } else {
            What::Known(wanted, record.clone())
        };
    }
    if !as_left {
        return if imports::link_as_left(&wanted.link, wanted.parent.as_deref(), &record.digest) {
            // The file says what it said then.
            What::Unchanged
        } else {
            What::Kept(CHANGED_HERE)
        };
    }
    let below_itself = wanted.parent.as_deref().is_some_and(|parent| {
        parent == found.link.id || at(&found.link.children, parent).is_some()
    });
    if below_itself {
        return What::Kept("the file has it below itself: it is left as it is");
    }
    What::Update(wanted, record.clone())
}

fn wanted(
    link: &corlith_import::MenuLink,
    id: String,
    target: LinkTarget,
    parent: Option<String>,
) -> Wanted {
    // As a menu keeps it, so that the same link is known as the same.
    let mut title = clean_text(&plain_line(&link.title, MAX_TITLE_CHARS), MAX_TITLE_CHARS);
    if title.is_empty()
        && let LinkTarget::Path { path: text } | LinkTarget::Url { url: text } = &target
    {
        title = clean_text(&plain_line(text, MAX_TITLE_CHARS), MAX_TITLE_CHARS);
    }
    let position = link
        .position
        .clamp(-i64::from(MAX_POSITION), i64::from(MAX_POSITION));
    Wanted {
        parent,
        link: MenuLink {
            id,
            title,
            target,
            position: i32::try_from(position).unwrap_or_default(),
            enabled: true,
            children: Vec::new(),
        },
    }
}

/// The links of `menu` with what `changes` say: a new one is added unless it is there, one to
/// bring up to date is changed only while it is as the import left it.
pub(super) fn with(menu: &Menu, changes: &[&What]) -> Vec<MenuLink> {
    let mut links = menu.links.clone();
    for what in changes {
        match what {
            What::New(wanted) if at(&links, &wanted.link.id).is_none() => put(&mut links, wanted),
            What::Update(wanted, record)
                if at(&links, &wanted.link.id).is_some_and(|found| {
                    imports::link_as_left(found.link, found.parent, &record.digest)
                }) =>
            {
                put(&mut links, wanted);
            }
            _ => {}
        }
    }
    links
}

/// The digest `menu` gives for the link `what` is about, if it is there as `what` wants it; a new
/// one, however it is there.
pub(super) fn digest_of(menu: &Menu, what: &What) -> Option<String> {
    let wanted = what.wanted()?;
    let found = at(&menu.links, &wanted.link.id)?;
    (matches!(what, What::New(_)) || wanted.is(found.link, found.parent))
        .then(|| imports::link_digest(found.link, found.parent))
}

struct Found<'a> {
    link: &'a MenuLink,
    parent: Option<&'a str>,
    depth: usize,
}

fn at<'a>(links: &'a [MenuLink], id: &str) -> Option<Found<'a>> {
    fn below<'a>(
        links: &'a [MenuLink],
        id: &str,
        parent: Option<&'a str>,
        depth: usize,
    ) -> Option<Found<'a>> {
        links.iter().find_map(|link| {
            if link.id == id {
                return Some(Found {
                    link,
                    parent,
                    depth,
                });
            }
            below(&link.children, id, Some(&link.id), depth + 1)
        })
    }
    below(links, id, None, 1)
}

fn find<'a>(links: &'a mut [MenuLink], id: &str) -> Option<&'a mut MenuLink> {
    for link in links {
        if link.id == id {
            return Some(link);
        }
        if let Some(found) = find(&mut link.children, id) {
            return Some(found);
        }
    }
    None
}

fn take(links: &mut Vec<MenuLink>, id: &str) -> Option<MenuLink> {
    if let Some(at) = links.iter().position(|link| link.id == id) {
        return Some(links.remove(at));
    }
    links
        .iter_mut()
        .find_map(|link| take(&mut link.children, id))
}

/// Put `wanted` where it belongs, with the links that are below it here.
fn put(links: &mut Vec<MenuLink>, wanted: &Wanted) {
    let children = take(links, &wanted.link.id).map(|link| link.children);
    let link = MenuLink {
        children: children.unwrap_or_default(),
        ..wanted.link.clone()
    };
    match wanted.parent.as_ref().and_then(|id| find(links, id)) {
        Some(parent) => parent.children.push(link),
        None => links.push(link),
    }
}

/// The id of a link here: the same for the same link of the same site.
fn link_id(of_site: &str, id: &str) -> String {
    let of_site = imports::digest(&json!(of_site));
    let of_link = imports::digest(&json!(id));
    let short = |digest: &str, len: usize| digest.chars().take(len).collect::<String>();
    format!(
        "{}{}-{}",
        imports::LINK_PREFIX,
        short(&of_site, 6),
        short(&of_link, 16)
    )
}

/// Where a link leads here, or why it leads nowhere.
fn target(
    plan: &Plan,
    known: &Known,
    numbered: &BTreeMap<(&str, &str), String>,
    to: &LinkTo,
) -> Result<LinkTarget, String> {
    match to {
        LinkTo::Entry(id) => known
            .entries
            .get(&foreign_key(id))
            .map(|(_, id)| LinkTarget::Item { id: *id })
            .ok_or_else(|| "the entry it leads to was not brought".to_owned()),
        LinkTo::Term(set, number) => numbered
            .get(&(set.as_str(), number.as_str()))
            .and_then(|term| known.terms.get(&foreign_key(term)))
            .map(|id| LinkTarget::Term { id: *id })
            .ok_or_else(|| "the term it leads to was not brought".to_owned()),
        LinkTo::Address(address) => address_target(plan.survey.site.host(), address),
        LinkTo::Unknown(what) => Err(format!(
            "it leads to `{}`, which nothing here is like",
            shown(what)
        )),
    }
}

fn address_target(host: &str, address: &str) -> Result<LinkTarget, String> {
    // An address of the old site itself is one of this site.
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"));
    let own = rest.and_then(|rest| {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (found, path) = rest.split_at(end);
        found.eq_ignore_ascii_case(host).then(|| {
            if path.starts_with('/') {
                path.to_owned()
            } else {
                format!("/{path}")
            }
        })
    });
    match parse_link(own.as_deref().unwrap_or(address)) {
        Ok(LinkUrl::Target(Target::Internal(path))) => Ok(LinkTarget::Path { path }),
        Ok(checked) => Ok(LinkTarget::Url {
            url: checked.as_str().to_owned(),
        }),
        Err(_) => Err(format!(
            "`{}` is no address a link may have",
            shown(address)
        )),
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn link(id: &str, title: &str, children: Vec<MenuLink>) -> MenuLink {
        MenuLink {
            id: id.to_owned(),
            title: title.to_owned(),
            target: LinkTarget::Path {
                path: "/a".to_owned(),
            },
            position: 0,
            enabled: true,
            children,
        }
    }

    fn wants(id: &str, title: &str, parent: Option<&str>) -> Wanted {
        Wanted {
            parent: parent.map(str::to_owned),
            link: link(id, title, Vec::new()),
        }
    }

    fn record(id: &str, digest: String) -> Record {
        Record {
            id: Uuid::now_v7(),
            kind: "menu_link".to_owned(),
            foreign_id: id.to_owned(),
            target_kind: imports::MENU_LINK.to_owned(),
            target_type: "main".to_owned(),
            target: id.to_owned(),
            digest,
            revision: None,
            run: Uuid::now_v7(),
            made: true,
        }
    }

    #[test]
    fn a_link_follows_the_file_only_while_nobody_changed_it() {
        let ours = link("a", "Old", Vec::new());
        let made = record("a", imports::link_digest(&ours, None));
        let decide = |tree: &[MenuLink], title: &str, parent| {
            one(tree, Ok(wants("a", title, parent)), Some(&made))
        };
        let tree = [ours.clone(), link("top", "Top", Vec::new())];
        assert_eq!(decide(&tree, "Old", None), What::Unchanged);
        assert!(matches!(decide(&tree, "New", None), What::Update(..)));
        assert!(matches!(
            decide(&tree, "Old", Some("top")),
            What::Update(..)
        ));
        // Changed here: left, and told only when the file changed too.
        let edited = [link("a", "Theirs", Vec::new())];
        assert_eq!(decide(&edited, "Old", None), What::Unchanged);
        assert!(matches!(decide(&edited, "New", None), What::Kept(_)));
        // Put elsewhere here is changed here.
        let moved = [link("top", "Top", vec![ours.clone()])];
        assert!(matches!(decide(&moved, "New", None), What::Kept(_)));
        assert!(matches!(decide(&[], "New", None), What::Kept(_)));
        // A run that was killed before it recorded what it changed.
        let renewed = [link("a", "New", Vec::new())];
        assert!(matches!(decide(&renewed, "New", None), What::Known(..)));
        // Below what is below it.
        let above = [link("a", "Old", vec![link("b", "B", Vec::new())])];
        assert!(matches!(decide(&above, "Old", Some("b")), What::Kept(_)));
    }

    #[test]
    fn a_link_moves_with_what_is_below_it_and_not_over_a_change() {
        let menu = |links| Menu {
            name: corlith_core::Identifier::new("main").expect("a name"),
            label: "Main".to_owned(),
            links,
        };
        let ours = link("a", "Old", vec![link("theirs", "T", Vec::new())]);
        let made = record("a", imports::link_digest(&ours, None));
        let change = What::Update(wants("a", "New", Some("top")), made);
        let before = menu(vec![ours.clone(), link("top", "Top", Vec::new())]);
        let after = with(&before, &[&change]);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].children[0].title, "New");
        assert_eq!(after[0].children[0].children[0].id, "theirs");
        assert!(digest_of(&menu(after), &change).is_some());
        // Somebody changed it between the decision and the save.
        let edited = menu(vec![link("a", "Theirs", Vec::new())]);
        assert_eq!(with(&edited, &[&change]), edited.links);
        assert_eq!(digest_of(&edited, &change), None);
    }
}
