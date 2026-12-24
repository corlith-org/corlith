//! **What the site says of a call to the person who decides it** (ARCHITECTURE "The approval inbox
//! and undo"; seventy-fifth review BP1, BP3): what an item is, what goes with it, what a menu link
//! points at — in the site's words and the reader's language, never the asker's. Everything is
//! told as one principal may see it: a title only of what it may view, the rest by number and
//! kind. Titles and names were written by people, so each is cleaned like a reason is
//! ([`crate::events::plain`]).

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::Principal;
use corlith_core::{Error, Message, Result, Text, msg};
use corlith_entity::{DeletionEffects, Entity};
use corlith_paths::{LinkTarget, Menu, MenuLink};
use corlith_tools::{Description, Fact};
use uuid::Uuid;

use crate::access::{Operation, Target};
use crate::context::AppContext;
use crate::events::plain;

/// The most characters shown of one title or name.
const MAX_SHOWN: usize = 300;

fn say(message: Message) -> String {
    Text::from(message).current()
}

fn fact(name: Message, value: impl Into<String>) -> Fact {
    Fact {
        name: say(name),
        value: value.into(),
    }
}

/// Text somebody wrote, as one line with nothing in it that is not seen.
fn cleaned(text: &str) -> String {
    let text = plain(text);
    if text.chars().count() <= MAX_SHOWN {
        return text;
    }
    text.chars().take(MAX_SHOWN).chain(['…']).collect()
}

fn state(published: bool) -> &'static str {
    if published { "yes" } else { "no" }
}

/// The label of `item`'s type, or its name where the type is gone.
async fn kind(ctx: &AppContext, item: &Entity) -> Result<String> {
    let found = ctx.subtypes.get(&item.entity_type, &item.subtype).await;
    match found {
        Ok(subtype) => Ok(cleaned(&subtype.label)),
        Err(Error::NotFound(_)) => Ok(item.subtype.to_string()),
        Err(error) => Err(error),
    }
}

async fn may(
    ctx: &AppContext,
    principal: &Principal,
    operation: Operation,
    item: &Entity,
) -> Result<bool> {
    ctx.entity_access
        .allows(principal, operation, &Target::entity(item))
        .await
}

/// What `item` is: its type, title, whether it is published, its address, its languages and who
/// owns it.
pub(crate) async fn item(
    ctx: &AppContext,
    principal: &Principal,
    item: &Entity,
) -> Result<Vec<Fact>> {
    let mut facts = vec![
        fact(msg!("kernel-told-type"), kind(ctx, item).await?),
        fact(msg!("kernel-told-title"), cleaned(&item.title)),
        fact(
            msg!("kernel-told-published"),
            say(msg!(
                "kernel-told-published-value",
                published = state(item.status)
            )),
        ),
    ];
    if item.pending.is_some() {
        facts.push(fact(
            msg!("kernel-told-review"),
            say(msg!("kernel-told-review-value")),
        ));
    }
    let settings = ctx.languages.settings().await?;
    let own = crate::language::translation::original_language(item, &settings);
    let address = match crate::language::translation::path_for(
        ctx,
        principal,
        item.entity_type.as_str(),
        item.id,
        &own,
    )
    .await
    {
        Ok(path) => corlith_paths::encode(&path),
        Err(Error::NotFound(_)) => say(msg!("kernel-told-no-address")),
        Err(error) => return Err(error),
    };
    facts.push(fact(msg!("kernel-told-address"), address));
    let mut languages = vec![own];
    let mut unseen = 0_usize;
    for translation in crate::language::translation::translations_of(ctx, item).await? {
        if may(ctx, principal, Operation::View, &translation).await? {
            languages.push(translation.language);
        } else {
            unseen += 1;
        }
    }
    let mut languages = languages.join(", ");
    if unseen > 0 {
        languages = say(msg!(
            "kernel-told-languages-more",
            languages = languages,
            count = unseen
        ));
    }
    facts.push(fact(msg!("kernel-told-languages"), languages));
    let owner = match item.owner_id {
        None => say(msg!("kernel-told-no-owner")),
        Some(owner) => crate::items::owner_names(ctx, principal, &[owner])
            .await?
            .remove(&owner)
            .map_or_else(
                || say(msg!("kernel-told-owner-unseen")),
                |name| cleaned(&name),
            ),
    };
    facts.push(fact(msg!("kernel-told-owner"), owner));
    Ok(facts)
}

/// In which menus a link points at `item`, when one does.
async fn menus(ctx: &AppContext, item: &Entity) -> Result<Option<Fact>> {
    let mut named = Vec::new();
    for menu in ctx.paths.menus().await? {
        let links = menu
            .flatten()
            .into_iter()
            .filter(|(_, _, link)| match &link.target {
                LinkTarget::Item { id } | LinkTarget::Term { id } => *id == item.id,
                LinkTarget::Path { .. } | LinkTarget::Url { .. } => false,
            })
            .count();
        if links > 0 {
            named.push(format!("{} ({links})", cleaned(&menu.label)));
        }
    }
    Ok((!named.is_empty()).then(|| {
        fact(
            msg!("kernel-told-menus"),
            say(msg!("kernel-told-menus-value", menus = named.join(", "))),
        )
    }))
}

/// Taking `stored` down: the item, and what goes out of sight with it.
pub(crate) async fn unpublished(
    ctx: &AppContext,
    principal: &Principal,
    stored: &Entity,
) -> Result<Description> {
    let mut facts = item(ctx, principal, stored).await?;
    facts.extend(menus(ctx, stored).await?);
    facts.push(fact(
        msg!("kernel-told-then"),
        say(msg!("kernel-told-unpublished")),
    ));
    Ok(Description {
        target: stored.id.to_string(),
        facts,
        touches: 1,
        ..Description::default()
    })
}

/// Giving `stored` the key `new` in the place of `old`.
pub(crate) async fn rekeyed(
    ctx: &AppContext,
    principal: &Principal,
    stored: &Entity,
    old: Option<&str>,
    new: &str,
) -> Result<Description> {
    let mut facts = item(ctx, principal, stored).await?;
    facts.push(fact(
        msg!("kernel-told-key"),
        match old {
            None => say(msg!("kernel-told-key-none")),
            Some(old) if old == new => old.to_owned(),
            Some(old) => say(msg!("kernel-told-key-retired", key = old)),
        },
    ));
    facts.push(fact(msg!("kernel-told-key-new"), new));
    Ok(Description {
        target: stored.id.to_string(),
        facts,
        touches: 1,
        ..Description::default()
    })
}

/// Deleting the first of `effects.removes`: the item, everything that goes with it and everything
/// a reference is taken out of. Refused unless the principal may delete every one that goes.
pub(crate) async fn deleted(
    ctx: &AppContext,
    principal: &Principal,
    effects: &DeletionEffects,
) -> Result<Description> {
    let Some((root, others)) = effects.removes.split_first() else {
        return Err(Error::internal("a deletion of nothing"));
    };
    for other in others {
        if !may(ctx, principal, Operation::Delete, other).await? {
            return Err(Error::access_denied(say(msg!("kernel-told-not-all"))));
        }
    }
    let mut facts = item(ctx, principal, root).await?;
    facts.extend(menus(ctx, root).await?);
    if let Some(key) = crate::keys::keys_of(&ctx.db, &[root.id])
        .await?
        .remove(&root.id)
    {
        facts.push(fact(
            msg!("kernel-told-key"),
            say(msg!("kernel-told-key-retired", key = key)),
        ));
    }
    facts.push(fact(
        msg!("kernel-told-then"),
        say(msg!("kernel-told-deleted")),
    ));
    let mut told = Description {
        target: root.id.to_string(),
        facts,
        touches: effects.removes.len() + effects.rewrites.len(),
        ..Description::default()
    };
    let gone: BTreeSet<String> = effects
        .removes
        .iter()
        .map(|item| item.id.to_string())
        .collect();
    let mut unseen: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let removed = others.iter().map(|item| (true, item));
    for (removes, item) in removed.chain(effects.rewrites.iter().map(|item| (false, item))) {
        let kind = kind(ctx, item).await?;
        if !may(ctx, principal, Operation::View, item).await? {
            *unseen.entry((removes, kind)).or_default() += 1;
            continue;
        }
        let title = cleaned(&item.title);
        if removes {
            told.removes.push(say(msg!(
                "kernel-told-removes",
                title = title,
                kind = kind,
                language = item.language.as_str(),
                published = state(item.status)
            )));
        } else if item.entity_type.as_str() == crate::terms::TERM
            && item
                .fields
                .get(crate::terms::PARENT_FIELD)
                .and_then(serde_json::Value::as_str)
                .is_some_and(|parent| gone.contains(parent))
        {
            told.changes.push(say(msg!(
                "kernel-told-moves-up",
                title = title,
                kind = kind
            )));
        } else {
            told.changes
                .push(say(msg!("kernel-told-changes", title = title, kind = kind)));
        }
    }
    for ((removes, kind), count) in unseen {
        told.unseen.push(say(if removes {
            msg!("kernel-told-unseen-removes", count = count, kind = kind)
        } else {
            msg!("kernel-told-unseen-changes", count = count, kind = kind)
        }));
    }
    Ok(told)
}

/// Where `target` leads, as the principal may see it.
async fn leads_to(ctx: &AppContext, principal: &Principal, target: &LinkTarget) -> Result<String> {
    let id = match target {
        LinkTarget::Path { path } => return Ok(cleaned(path)),
        LinkTarget::Url { url } => return Ok(cleaned(url)),
        LinkTarget::Item { id } | LinkTarget::Term { id } => *id,
    };
    match ctx.entities.get_raw(id).await {
        Ok(item) if may(ctx, principal, Operation::View, &item).await? => Ok(say(msg!(
            "kernel-told-link-item",
            title = cleaned(&item.title),
            kind = kind(ctx, &item).await?
        ))),
        Ok(_) => Ok(say(msg!("kernel-told-link-unseen"))),
        Err(Error::NotFound(_)) => Ok(say(msg!("kernel-told-link-gone"))),
        Err(error) => Err(error),
    }
}

/// Taking the link with key `id` out of `menu`.
pub(crate) async fn unlinked(
    ctx: &AppContext,
    principal: &Principal,
    menu: &Menu,
    id: &str,
) -> Result<Description> {
    let links = menu.flatten();
    let Some((_, parent, link)) = links.iter().find(|(_, _, link)| link.id == id) else {
        return Err(Error::not_found("link"));
    };
    let title = |link: &MenuLink| {
        let title = cleaned(&link.title);
        if title.is_empty() {
            say(msg!("kernel-told-link-untitled"))
        } else {
            title
        }
    };
    let below = links
        .iter()
        .filter(|(_, above, _)| *above == Some(id))
        .map(|(_, _, link)| title(link))
        .collect::<Vec<_>>();
    let facts = vec![
        fact(msg!("kernel-told-menu"), cleaned(&menu.label)),
        fact(msg!("kernel-told-link-title"), title(link)),
        fact(
            msg!("kernel-told-link-target"),
            leads_to(ctx, principal, &link.target).await?,
        ),
        fact(
            msg!("kernel-told-link-shown"),
            say(msg!(
                "kernel-told-link-shown-value",
                shown = state(link.enabled)
            )),
        ),
        fact(
            msg!("kernel-told-link-above"),
            parent
                .and_then(|above| links.iter().find(|(_, _, link)| link.id == above))
                .map_or_else(
                    || say(msg!("kernel-told-link-top")),
                    |(_, _, link)| title(link),
                ),
        ),
        fact(
            msg!("kernel-told-link-below"),
            if below.is_empty() {
                say(msg!("kernel-told-link-nothing-below"))
            } else {
                below.join(", ")
            },
        ),
    ];
    Ok(Description {
        target: format!("{}/{id}", menu.name),
        facts,
        touches: 1,
        ..Description::default()
    })
}

/// What a deletion of what `effects` lists is held to, as one digest: every id and revision.
pub(crate) fn basis(effects: &DeletionEffects) -> String {
    let id = |id: Uuid| id.to_string();
    let mut lines: Vec<String> = effects
        .removes
        .iter()
        .map(|item| {
            format!(
                "removes {} {} {}",
                id(item.id),
                id(item.revision_id),
                id(item.latest_revision_id())
            )
        })
        .chain(
            effects
                .rewrites
                .iter()
                .map(|item| format!("rewrites {} {}", id(item.id), id(item.revision_id))),
        )
        .collect();
    lines.sort();
    format!("set {}", crate::tools::digest(&lines.join("\n")))
}
