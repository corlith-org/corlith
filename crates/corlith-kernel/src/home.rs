//! The home page a site chose (`system.site`'s `home_page`): a published content item or a
//! listing's page in place of the list of items.
//!
//! The setting is `item:<id>`, `key:<type>/<key>` (a content item by its stable key, which a
//! configuration moved between sites can name) or `listing:<name>`; empty for the list. An
//! item is shown only to whoever may view it and while it is published; anything the setting
//! can no longer be met by (an item deleted or unpublished, a listing without a page) leaves
//! the list.
//!
//! **One page, one address.** While an item stands at `/`, that is its address ([`item`], asked
//! through `crate::paths::is_home` wherever an address of an item is made: every link, canonical
//! address, redirect and the sitemap), and its other addresses redirect there; the same for the
//! listing's own page path. What a plugin closes at any of them it closes at `/`
//! (`crate::plugin_visitors::gate`).

use corlith_core::boxed::Boxed;
use corlith_core::{Error, Identifier, Message, Result, msg};
use corlith_listing::{AddressParameter, Listing};
use uuid::Uuid;

use crate::{AppContext, CONTENT};

const ITEM_PREFIX: &str = "item:";
const LISTING_PREFIX: &str = "listing:";
/// Longest `home_page` setting.
pub const MAX_CHARS: usize = 160;

/// What `home_page` names, as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// The list of published items (empty).
    List,
    Item(Uuid),
    /// A content item by its type and stable key.
    Key(Identifier, Identifier),
    Listing(Identifier),
}

impl Named {
    /// `text` read as a `home_page` setting; `None` when it is none.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return Some(Self::List);
        }
        if text.len() > MAX_CHARS {
            return None;
        }
        if let Some(id) = text.strip_prefix(ITEM_PREFIX) {
            return Uuid::try_parse(id).ok().map(Self::Item);
        }
        if let Some(named) = text.strip_prefix(crate::keys::KEY_PREFIX) {
            return crate::content_files::split_named(named)
                .map(|(type_name, key)| Self::Key(type_name, key));
        }
        let name = text.strip_prefix(LISTING_PREFIX)?;
        Identifier::new(name).ok().map(Self::Listing)
    }
}

/// The item the setting `named` names now, whoever may view it.
async fn item_named(ctx: &AppContext, named: &Named) -> Result<Option<Uuid>> {
    Ok(match named {
        Named::Item(id) => Some(*id),
        Named::Key(type_name, key) => {
            match crate::keys::held(&ctx.db, CONTENT, type_name.as_str(), key.as_str()).await? {
                crate::keys::Held::By(id) => Some(id),
                _ => None,
            }
        }
        Named::List | Named::Listing(_) => None,
    })
}

/// The id `home_page` names, if it names an item (for the settings form).
pub async fn chosen_item(ctx: &AppContext) -> Result<Option<Uuid>> {
    let site = ctx.site().await?;
    match Named::parse(&site.home_page) {
        Some(named) => item_named(ctx, &named).await,
        None => Ok(None),
    }
}

/// Whether item `id` can stand at `/`: a published original of the content type.
///
/// Boxed ([`corlith_core::boxed`]): every address made of an item asks this, deep inside the work
/// around it.
fn is_published(ctx: &AppContext, id: Uuid) -> Boxed<'_, Result<bool>> {
    Box::pin(async move {
        match ctx.entities.get_raw(id).await {
            Ok(stored) => Ok(stored.entity_type.as_str() == CONTENT
                && !stored.is_translation()
                && stored.status),
            Err(Error::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    })
}

/// The item whose one address `/` is now, if there is one: the item chosen, while it is there and
/// published. Whether a visitor may see it is not asked here: whoever may not gets the list, and is
/// named no address of it.
pub async fn item(ctx: &AppContext) -> Result<Option<Uuid>> {
    Ok(match chosen_item(ctx).await? {
        Some(id) if is_published(ctx, id).await? => Some(id),
        _ => None,
    })
}

/// Whether `listing` can be the home page: it has a page that needs nothing from its address.
fn can_be_home(listing: &Listing) -> bool {
    listing.page.is_some()
        && !listing
            .parameter
            .as_ref()
            .is_some_and(AddressParameter::required)
}

/// The listings that can be chosen as the home page.
pub async fn choices(ctx: &AppContext) -> Result<Vec<Listing>> {
    Ok(crate::listings::stored(ctx)
        .await?
        .into_iter()
        .filter(can_be_home)
        .collect())
}

/// The listing `/` shows, if it shows one.
pub async fn listing(ctx: &AppContext) -> Result<Option<Listing>> {
    let site = ctx.site().await?;
    let Some(Named::Listing(name)) = Named::parse(&site.home_page) else {
        return Ok(None);
    };
    match crate::listings::get(ctx, name.as_str()).await {
        Ok(listing) => Ok(Some(listing).filter(can_be_home)),
        Err(Error::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Why `text` cannot be saved as the home page now, if it cannot.
pub async fn problem(ctx: &AppContext, text: &str) -> Result<Option<Message>> {
    let Some(named) = Named::parse(text) else {
        return Ok(Some(msg!("kernel-site-home-page-form")));
    };
    Ok(match &named {
        Named::List => None,
        Named::Item(_) | Named::Key(..) => {
            let published = match item_named(ctx, &named).await? {
                Some(id) => is_published(ctx, id).await?,
                None => false,
            };
            (!published).then(|| msg!("kernel-site-home-page-item"))
        }
        Named::Listing(name) => {
            let usable = match crate::listings::get(ctx, name.as_str()).await {
                Ok(listing) => can_be_home(&listing),
                Err(Error::NotFound(_)) => false,
                Err(error) => return Err(error),
            };
            (!usable).then(|| msg!("kernel-site-home-page-listing"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_reads_one_of_four_forms() {
        let id = Uuid::now_v7();
        assert_eq!(Named::parse(""), Some(Named::List));
        assert_eq!(Named::parse(&format!("item:{id}")), Some(Named::Item(id)));
        assert!(matches!(
            Named::parse("key:page/about"),
            Some(Named::Key(..))
        ));
        assert!(matches!(
            Named::parse("listing:blog"),
            Some(Named::Listing(_))
        ));
        for bad in ["blog", "item:about", "listing:", "key:about", "/about"] {
            assert_eq!(Named::parse(bad), None, "{bad}");
        }
    }
}
