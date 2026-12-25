//! The pieces of packages on designed pages.
//!
//! A design says which piece of which package stands somewhere, and with what settings
//! ([`Placed`]). What it shows is what the package answers with, asked for through
//! [`PieceSource`]: [`Packages`] asks as the zones of a theme do ([`crate::plugin_public::pieces`]).
//!
//! What holds whatever the source is ([`draw`]):
//!
//! * at most [`MAX_PIECES`] on a page;
//! * a package that fails, or answers with another number of pieces than it was asked for, loses
//!   its own pieces and nobody else's, and the page is not kept;
//! * a piece that is not to be shared between visitors keeps the page out of the cache;
//! * settings never reach the page: only what the piece shows does.

use std::collections::BTreeMap;

use async_trait::async_trait;
use corlith_auth::Principal;
use corlith_cache::Tag;
use corlith_core::{Error, Identifier, Result};
use corlith_theme::placements::Shows;
use corlith_theme::{PageContext, PageKind};
use serde_json::{Map, Value};

use super::live::Viewed;
use crate::context::AppContext;
use crate::media::PageMedia;
use crate::plugin_public;
pub(crate) use crate::plugin_public::pieces::Placed;

/// Most pieces of packages one page shows, as in ordinary content; those after them are left out
/// (logged).
pub const MAX_PIECES: usize = plugin_public::pieces::MAX_IN_CONTENT;

/// What a piece shows, already checked, ready for the page.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawn {
    /// `document` or `items`, and the `plugin`.
    pub content: Map<String, Value>,
    /// What the page is forgotten with.
    pub tags: Vec<Tag>,
    /// Whether every visitor who is not signed in is shown the same.
    pub shared: bool,
}

/// Whoever can ask packages for their pieces.
#[async_trait]
pub(crate) trait PieceSource: Send + Sync {
    /// What each of `placed`, all of `package`, shows `principal` on `page`, in their order;
    /// `None` for one that has nothing to show.
    async fn draw(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        page: &PageContext<'_>,
        package: &Identifier,
        placed: &[&Placed],
    ) -> Result<Vec<Option<Drawn>>>;
}

/// The running packages. A document is made ready for whoever looks (its forms and actions carry a
/// ticket), so a page that shows one is not kept; what the package answered is, where it may be
/// ([`plugin_public::pieces`]).
struct Packages;

#[async_trait]
impl PieceSource for Packages {
    async fn draw(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        page: &PageContext<'_>,
        _: &Identifier,
        placed: &[&Placed],
    ) -> Result<Vec<Option<Drawn>>> {
        let mut out = Vec::with_capacity(placed.len());
        for placed in placed {
            let content = plugin_public::pieces::draw(ctx, principal, page, placed).await;
            out.push(content.map(|content| Drawn {
                content,
                tags: Vec::new(),
                shared: false,
            }));
        }
        Ok(out)
    }
}

/// Whom this version asks for pieces.
pub(crate) fn source() -> &'static dyn PieceSource {
    &Packages
}

/// Whether one of `placed` is told the headings of its page.
pub(crate) async fn ask_of_headings(ctx: &AppContext, placed: &[Option<Placed>]) -> bool {
    if placed.iter().all(Option::is_none) {
        return false;
    }
    let Ok(in_use) = plugin_public::addresses::current(ctx).await else {
        return false;
    };
    placed.iter().flatten().any(|placed| {
        let pieces = in_use.pieces.get(&placed.plugin).into_iter().flatten();
        pieces
            .filter(|piece| piece.name == placed.name.as_str())
            .any(|piece| piece.outline)
    })
}

/// What each of `placed` (in the places of the page's live parts) shows on the item's page.
pub(crate) async fn draw(
    viewed: Viewed<'_>,
    source: &dyn PieceSource,
    placed: &[Option<Placed>],
    media: &mut PageMedia,
) -> Vec<Option<Map<String, Value>>> {
    let (ctx, principal) = (viewed.ctx, viewed.principal);
    let mut out = vec![None; placed.len()];
    let mut packages: BTreeMap<&Identifier, Vec<(usize, &Placed)>> = BTreeMap::new();
    let mut count = 0;
    for (at, placed) in placed.iter().enumerate() {
        if let Some(placed) = placed {
            count += 1;
            if count <= MAX_PIECES {
                packages
                    .entry(&placed.plugin)
                    .or_default()
                    .push((at, placed));
            }
        }
    }
    if count > MAX_PIECES {
        tracing::warn!(item = %viewed.entity.id, count, "a designed page has more pieces of packages than are shown");
    }
    let (code, path) = match address(viewed).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, item = %viewed.entity.id, "the address of a page with pieces could not be read; they are left out this time");
            media.passing = true;
            return out;
        }
    };
    let entity = viewed.entity;
    let id = entity.id.to_string();
    let page = PageContext {
        path: &path,
        kind: if entity.entity_type.as_str() == crate::terms::TERM {
            PageKind::Term
        } else {
            PageKind::Item
        },
        subtype: (entity.entity_type.as_str() == crate::CONTENT).then_some(entity.subtype.as_str()),
        language: &code,
        shows: Some(Shows {
            entity_type: entity.entity_type.as_str(),
            id: &id,
            subtype: entity.subtype.as_str(),
            outline: viewed.outline,
        }),
    };
    for (package, pieces) in packages {
        let asked: Vec<&Placed> = pieces.iter().map(|(_, placed)| *placed).collect();
        let answer = source.draw(ctx, principal, &page, package, &asked).await;
        let answer = answer.and_then(|drawn| {
            if drawn.len() == asked.len() {
                Ok(drawn)
            } else {
                Err(Error::plugin("not as many pieces as were asked for"))
            }
        });
        match answer {
            Ok(drawn) => {
                for ((at, _), drawn) in pieces.into_iter().zip(drawn) {
                    let Some(drawn) = drawn else { continue };
                    media.take(&drawn.tags, false, !drawn.shared);
                    out[at] = Some(drawn.content);
                }
            }
            Err(error) => {
                tracing::warn!(%error, %package, item = %entity.id, "the pieces of a package are left out this time");
                media.passing = true;
            }
        }
    }
    out
}

/// The language of the page and its address in it, lower case, as conditions of zones have it.
async fn address(viewed: Viewed<'_>) -> Result<(String, String)> {
    let (code, _) = crate::language::translation::now(viewed.ctx).await?;
    let path = crate::language::translation::path_for(
        viewed.ctx,
        viewed.principal,
        viewed.entity.entity_type.as_str(),
        viewed.decided_on.item_id(),
        &code,
    )
    .await?;
    Ok((code, path.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use corlith_db::Db;
    use corlith_entity::{EntityData, NewEntity, RevisionMeta, Subtype};
    use serde_json::json;

    use super::*;

    /// Stands in for the plugin interface: what each package is asked for is written down.
    #[derive(Default)]
    struct StandIn {
        asked: Mutex<Vec<(String, usize, String)>>,
    }

    #[async_trait]
    impl PieceSource for StandIn {
        async fn draw(
            &self,
            _: &AppContext,
            _: &Principal,
            page: &PageContext<'_>,
            package: &Identifier,
            placed: &[&Placed],
        ) -> Result<Vec<Option<Drawn>>> {
            self.asked.lock().expect("lock").push((
                package.to_string(),
                placed.len(),
                page.path.to_owned(),
            ));
            match package.as_str() {
                "broken" => Err(Error::plugin("it fell over")),
                "short" => Ok(Vec::new()),
                _ => Ok(placed
                    .iter()
                    .map(|placed| {
                        (placed.name.as_str() != "nothing").then(|| Drawn {
                            content: Map::from_iter([(
                                "document".to_owned(),
                                json!({ "piece": placed.name }),
                            )]),
                            tags: vec![Tag::new(format!("piece-{package}")).expect("a tag")],
                            shared: package.as_str() != "personal",
                        })
                    })
                    .collect()),
            }
        }
    }

    fn placed(package: &str, piece: &str) -> Option<Placed> {
        serde_json::from_value(
            json!({ "plugin": package, "name": piece, "settings": { "key": "secret" } }),
        )
        .expect("a piece")
    }

    #[corlith_db::test]
    async fn packages_are_asked_once_each_and_fail_alone(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let (content, page) = (
            Identifier::new("content").expect("name"),
            Identifier::new("sample").expect("name"),
        );
        let subtype = Subtype::new(content.clone(), page.clone(), "Sample");
        ctx.entity_access
            .create_subtype(&crate::governance::Actor::system(), subtype.clone())
            .await
            .expect("subtype");
        let entity = ctx
            .entities
            .create(
                NewEntity::new(content, page, EntityData::new("Page").published(true)),
                RevisionMeta::default(),
            )
            .await
            .expect("item");
        let visitor = crate::paths::anonymous(ctx).await.expect("visitor");
        let visible = BTreeSet::new();
        let viewed = Viewed {
            ctx,
            principal: &visitor,
            entity: &entity,
            decided_on: &entity,
            subtype: &subtype,
            visible: &visible,
            outline: &[],
        };
        let source = StandIn::default();
        let on_page = [
            placed("events", "calendar"),
            None,
            placed("broken", "one"),
            placed("events", "nothing"),
            placed("events", "next"),
            placed("short", "one"),
        ];
        let mut media = PageMedia::default();
        let shown = draw(viewed, &source, &on_page, &mut media).await;
        let documents: Vec<Option<&str>> = shown
            .iter()
            .map(|one| {
                one.as_ref()
                    .and_then(|one| one["document"]["piece"].as_str())
            })
            .collect();
        assert_eq!(
            documents,
            [Some("calendar"), None, None, None, Some("next"), None]
        );
        assert!(!json!(shown).to_string().contains("secret"));
        let path = format!("/content/{}", entity.id);
        assert_eq!(
            *source.asked.lock().expect("lock"),
            [
                ("broken".to_owned(), 1, path.clone()),
                ("events".to_owned(), 3, path.clone()),
                ("short".to_owned(), 1, path),
            ]
        );
        assert!(
            media
                .tags
                .contains(&Tag::new("piece-events").expect("a tag"))
        );
        assert!(!media.shareable(), "a package failed: the page is not kept");

        let mut kept = PageMedia::default();
        draw(viewed, &source, &[placed("events", "next")], &mut kept).await;
        assert!(kept.shareable());
        let mut own = PageMedia::default();
        draw(viewed, &source, &[placed("personal", "basket")], &mut own).await;
        assert!(!own.shareable(), "not the same for every visitor");

        // Too many: the first are shown, as many as in ordinary content.
        assert_eq!(MAX_PIECES, 20);
        let many = vec![placed("events", "next"); MAX_PIECES + 1];
        let shown = draw(viewed, &source, &many, &mut PageMedia::default()).await;
        assert!(shown[MAX_PIECES - 1].is_some() && shown[MAX_PIECES].is_none());
        // And no such package runs here.
        let none = draw(viewed, super::source(), &many, &mut PageMedia::default()).await;
        assert!(none.iter().all(Option::is_none));
    }
}
