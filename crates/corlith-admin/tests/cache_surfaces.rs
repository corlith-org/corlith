//! The cache harness: every cached surface, each of its inputs, on two instances sharing one
//! database (ROADMAP Phase 2, "Cache with tag invalidation").
//!
//! * **The surfaces** ([`SURFACES`]): every value cached through the `corlith-cache` API — each
//!   names the cache calls it covers (the file and the key as written there) and the bins they
//!   use. [`every_cache_call_and_bin_is_a_surface_of_the_harness`] scans the source of every
//!   crate and fails when a cache call or bin is added, moved or removed without the table
//!   following: a new cached surface cannot be added unchecked.
//! * **The inputs**: for each surface, each thing its value is made of, with a real change of
//!   that thing made through the normal write path on the *second* instance. The surface is read
//!   on the first instance twice (the second read is served from the cache: pages count their
//!   hits), the change is made, and the first instance must no longer serve what it served
//!   before — whatever the key or tag that carries the input, the change has to reach it.
//!   Changes that hide something (an item unpublished, a view permission revoked, an account
//!   blocked, a card turned off) are among the inputs: a stale value there is a disclosure.
//! * One test per surface ([`surfaces!`]); a surface without one fails
//!   [`every_surface_has_its_test`].

mod common;

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use axum::body::Body;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::{User, UserStatus};
use corlith_db::Db;
use corlith_entity::{Entity, RevisionMeta};
use corlith_http::testing::TestClient;
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::language::{Direction, Language};
use corlith_kernel::{App, AppContext, EntityEdit, SiteConfig, listings, paths};
use corlith_paths::menu::{LinkTarget, MenuLink};
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;
type Read = for<'a> fn(&'a Env) -> Fut<'a, String>;
type Change = for<'a> fn(&'a Env, usize) -> Fut<'a, ()>;

/// One cached surface.
struct Surface {
    name: &'static str,
    /// The cache calls it covers: the file, and the first argument (the key) as written.
    calls: &'static [(&'static str, &'static str)],
    /// The bins it is cached in (as named by their constants).
    bins: &'static [&'static str],
    /// What the first instance serves (its cached value, or what a visitor is shown).
    read: Read,
    /// Each input, and a change of it made on the second instance.
    inputs: &'static [(&'static str, Change)],
    /// A page (the `pages` bin): its second read must be a hit of the page cache.
    page: bool,
    /// What the surface needs beyond the shared fixtures, made on the first instance.
    setup: Option<Change>,
}

const KERNEL: &str = "crates/corlith-kernel/src/";

/// Every cached surface. Keep in step with the source: see the tripwire below.
const SURFACES: &[Surface] = &[
    Surface {
        name: "site settings",
        calls: &[("context.rs", "\"site\"")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(env.one().site().await) }),
        inputs: &[("the site's name saved", |env, round| {
            Box::pin(async move {
                env.two()
                    .save_site(SiteConfig {
                        name: format!("Site {round}"),
                        front_page_subtype: String::new(),
                    })
                    .await
                    .expect("saved");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "display documents",
        calls: &[("display.rs", "&format!(\"display:{name}\")")],
        bins: &["KERNEL_BIN"],
        read: |env| {
            Box::pin(async move {
                let subtype = env
                    .one()
                    .subtypes
                    .get(&name("content"), &name("article"))
                    .await
                    .expect("subtype");
                debug(env.one().display.presentation(&subtype, "full").await)
            })
        },
        inputs: &[("a presentation saved", |env, round| {
            Box::pin(async move {
                let ctx = env.two();
                let subtype = ctx
                    .subtypes
                    .get(&name("content"), &name("article"))
                    .await
                    .expect("subtype");
                let mut presentation = ctx
                    .display
                    .presentation(&subtype, "full")
                    .await
                    .expect("presentation");
                presentation.label = format!("Full {round}");
                corlith_kernel::display::save_presentation(ctx, &Actor::operator(), presentation)
                    .await
                    .expect("saved");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "configuration translations",
        calls: &[(
            "language/configuration.rs",
            "&format!(\"config_translation:{document}\")",
        )],
        bins: &["KERNEL_BIN"],
        read: |env| {
            Box::pin(async move {
                debug(
                    env.one()
                        .config_translations
                        .overlay("fr", "menu.main")
                        .await
                        .map(|overlay| overlay.texts),
                )
            })
        },
        inputs: &[
            ("a translation saved", |env, round| {
                Box::pin(async move {
                    let mut texts = std::collections::BTreeMap::new();
                    texts.insert("label".to_owned(), format!("Principal {round}"));
                    corlith_kernel::language::configuration::save(
                        env.two(),
                        &Actor::operator(),
                        "fr",
                        "menu.main",
                        texts,
                    )
                    .await
                    .expect("translated");
                })
            }),
            ("the language removed", |env, _| {
                Box::pin(async move {
                    let ctx = env.two();
                    let mut settings = ctx.languages.settings().await.expect("languages");
                    settings.languages.retain(|language| language.code != "fr");
                    corlith_kernel::language::save_settings(ctx, &Actor::operator(), settings)
                        .await
                        .expect("languages");
                })
            }),
        ],
        page: false,
        setup: Some(|env, _| {
            Box::pin(async move {
                let mut texts = std::collections::BTreeMap::new();
                texts.insert("label".to_owned(), "Principal".to_owned());
                corlith_kernel::language::configuration::save(
                    env.one(),
                    &Actor::operator(),
                    "fr",
                    "menu.main",
                    texts,
                )
                .await
                .expect("translated");
            })
        }),
    },
    Surface {
        name: "interface overrides",
        calls: &[("language/interface.rs", "&document")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(env.one().interface.overrides("fr").await) }),
        inputs: &[("an override changed", |env, round| {
            Box::pin(async move {
                corlith_kernel::language::interface::change_override(
                    env.two(),
                    &Actor::operator(),
                    "fr",
                    "admin-audit-hidden",
                    Some(format!("Caché {round}")),
                )
                .await
                .expect("overridden");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "language settings",
        calls: &[("language/mod.rs", "\"language.settings\"")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(env.one().languages.settings().await) }),
        inputs: &[("the languages saved", |env, round| {
            Box::pin(async move {
                let ctx = env.two();
                let mut settings = ctx.languages.settings().await.expect("languages");
                for language in &mut settings.languages {
                    if language.code == "fr" {
                        language.name = format!("Français {round}");
                    }
                }
                corlith_kernel::language::save_settings(ctx, &Actor::operator(), settings)
                    .await
                    .expect("languages");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "listing definitions",
        calls: &[("listings.rs", "\"listings\"")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(listings::stored(env.one()).await) }),
        inputs: &[
            ("a listing saved", |env, round| {
                Box::pin(async move {
                    listings::save(
                        env.two(),
                        &Actor::operator(),
                        news(&format!("News {round}")),
                        false,
                    )
                    .await
                    .expect("saved");
                })
            }),
            ("a listing deleted", |env, _| {
                Box::pin(async move {
                    listings::delete(env.two(), &Actor::operator(), "news")
                        .await
                        .expect("deleted");
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "listing feeds",
        calls: &[("listings.rs", "&format!(\"feed:e{epoch}:{name}:{code}\")")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(listings::feed(env.one(), "news").await) }),
        inputs: &[
            ("an item published", |env, round| {
                Box::pin(async move {
                    article(env.two(), &format!("Fresh {round}"), true, None).await;
                })
            }),
            ("an item retitled", retitle),
            ("an item unpublished", unpublish),
            ("the anonymous view revoked", revoke_anonymous_views),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "card settings",
        calls: &[("cards.rs", "SETTINGS_DOCUMENT")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(cards::settings(env.one()).await) }),
        inputs: &[("the card settings saved", |env, round| {
            Box::pin(async move {
                card_settings(env.two(), round % 2 == 0).await;
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "search settings",
        calls: &[("search.rs", "\"search.settings\"")],
        bins: &["KERNEL_BIN"],
        read: |env| {
            Box::pin(async move { debug(corlith_kernel::search::settings(env.one()).await) })
        },
        inputs: &[("the search settings saved", |env, _| {
            Box::pin(async move {
                let ctx = env.two();
                let mut settings = corlith_kernel::search::settings(ctx)
                    .await
                    .expect("settings");
                settings.page_size += 1;
                corlith_kernel::search::save_settings(ctx, &Actor::operator(), settings)
                    .await
                    .expect("saved");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "stage sets",
        calls: &[("stages/mod.rs", "\"stage_sets\"")],
        bins: &["KERNEL_BIN"],
        read: |env| Box::pin(async move { debug(env.one().stages.sets().await) }),
        inputs: &[
            ("a stage set saved", |env, round| {
                Box::pin(async move {
                    stage_set(env.two(), &format!("Editorial {round}"), false).await;
                })
            }),
            ("a stage set deleted", |env, _| {
                Box::pin(async move {
                    corlith_kernel::stages::config::delete(
                        env.two(),
                        &Actor::operator(),
                        "editorial",
                    )
                    .await
                    .expect("deleted");
                })
            }),
        ],
        page: false,
        setup: Some(|env, _| {
            Box::pin(async move {
                stage_set(env.one(), "Editorial", true).await;
            })
        }),
    },
    Surface {
        name: "text formats",
        calls: &[("text.rs", "FORMATS_KEY")],
        bins: &["KERNEL_BIN"],
        read: |env| {
            Box::pin(async move {
                let root = root_principal(env.one()).await;
                debug(env.one().text.choices(&root).await)
            })
        },
        inputs: &[("a format saved", |env, round| {
            Box::pin(async move {
                let mut format = corlith_text::TextFormat::basic().expect("built in");
                format.label = format!("Basic {round}");
                corlith_kernel::text::save_format(env.two(), &Actor::operator(), format)
                    .await
                    .expect("saved");
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "rendered text",
        calls: &[("text.rs", "&key")],
        bins: &["RENDER_BIN"],
        read: |env| {
            Box::pin(async move {
                let text = corlith_entity::FormattedText {
                    value: "<p><strong>Bold</strong> and <em>leaning</em></p>".to_owned(),
                    format: name("basic"),
                };
                env.one().text.render(&text).await.as_str().to_owned()
            })
        },
        inputs: &[
            ("the format narrowed", |env, _| {
                Box::pin(async move {
                    let mut format = corlith_text::TextFormat::basic().expect("built in");
                    format.policy.elements.remove("strong");
                    corlith_kernel::text::save_format(env.two(), &Actor::operator(), format)
                        .await
                        .expect("narrowed");
                })
            }),
            ("the format narrowed again", |env, _| {
                Box::pin(async move {
                    let mut format = corlith_text::TextFormat::basic().expect("built in");
                    format.policy.elements.remove("strong");
                    format.policy.elements.remove("em");
                    corlith_kernel::text::save_format(env.two(), &Actor::operator(), format)
                        .await
                        .expect("narrowed");
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "theme documents",
        calls: &[("themes/mod.rs", "&format!(\"doc:{name}\")")],
        bins: &["KERNEL_BIN"],
        read: |env| {
            Box::pin(async move {
                let ctx = env.one();
                let harbour = name("harbour");
                format!(
                    "{} {}",
                    debug(ctx.themes.site_theme().await),
                    debug(ctx.themes.settings(&harbour).await)
                )
            })
        },
        inputs: &[
            ("the theme's settings saved", |env, round| {
                Box::pin(async move {
                    let ctx = env.two();
                    let harbour = name("harbour");
                    let mut settings = ctx.themes.settings(&harbour).await.expect("settings");
                    settings
                        .options
                        .insert(name("banded_header"), json!(round % 2 == 0));
                    corlith_kernel::themes::changes::save_settings(
                        ctx,
                        &Actor::operator(),
                        &harbour,
                        settings,
                    )
                    .await
                    .expect("saved");
                })
            }),
            ("the site's theme changed", |env, _| {
                Box::pin(async move {
                    corlith_kernel::themes::changes::use_theme(env.two(), &Actor::operator(), None)
                        .await
                        .expect("built-in look");
                })
            }),
        ],
        page: false,
        setup: Some(|env, _| {
            Box::pin(async move {
                env.install_harbour().await;
                // Another instance learns of a package installed elsewhere when it reloads
                // the plugin state (the plugin manager's business, not the cache's).
                env.two().plugins.refresh().await.expect("refreshed");
            })
        }),
    },
    Surface {
        name: "paths documents",
        calls: &[("paths/mod.rs", "&format!(\"doc:{name}\")")],
        bins: &["BIN"],
        read: |env| {
            Box::pin(async move {
                let ctx = env.one();
                format!(
                    "{} {}",
                    debug(ctx.paths.settings().await),
                    debug(ctx.paths.patterns("content", "article").await)
                )
            })
        },
        inputs: &[
            ("the paths settings saved", |env, round| {
                Box::pin(async move {
                    let ctx = env.two();
                    let mut settings = ctx.paths.settings().await.expect("settings");
                    settings.robots = format!("User-agent: *\nDisallow: /private-{round}\n");
                    paths::save_settings(ctx, &Actor::operator(), settings)
                        .await
                        .expect("saved");
                })
            }),
            ("a pattern saved", |env, round| {
                Box::pin(async move {
                    paths::save_pattern(
                        env.two(),
                        &Actor::operator(),
                        "content",
                        "article",
                        &format!("articles-{round}/{{title}}"),
                        "",
                        "",
                    )
                    .await
                    .expect("pattern");
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "menus",
        calls: &[("paths/mod.rs", "\"menus\"")],
        bins: &["BIN"],
        read: |env| Box::pin(async move { debug(env.one().paths.menus().await) }),
        inputs: &[("a menu saved", |env, round| {
            Box::pin(async move {
                main_menu(env.two(), env.item, &format!("Notes {round}")).await;
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "path lookups",
        calls: &[("paths/mod.rs", "key")],
        bins: &["BIN"],
        read: |env| {
            Box::pin(async move {
                let ctx = env.one();
                format!(
                    "{} {}",
                    debug(ctx.paths.redirect_at("/old-notes").await),
                    debug(ctx.paths.alias_at("/notes").await)
                )
            })
        },
        inputs: &[
            ("a redirect changed", |env, round| {
                Box::pin(async move {
                    paths::save_redirect(
                        env.two(),
                        &Actor::operator(),
                        Some(env.redirect),
                        "/old-notes",
                        &format!("/elsewhere-{round}"),
                        301,
                    )
                    .await
                    .expect("redirect");
                })
            }),
            ("an alias changed", |env, round| {
                Box::pin(async move {
                    paths::set_alias(
                        env.two(),
                        &Actor::operator(),
                        env.alias().await,
                        &format!("/notes-{round}"),
                    )
                    .await
                    .expect("alias");
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "alias records",
        calls: &[(
            "paths/mod.rs",
            "&format!(\"{LOOKUP}:record:{entity_type}:{id}:{code}\")",
        )],
        bins: &["BIN"],
        read: |env| {
            Box::pin(async move { debug(env.one().paths.alias_of("content", env.item).await) })
        },
        inputs: &[
            ("an alias set", |env, round| {
                Box::pin(async move {
                    paths::set_alias(
                        env.two(),
                        &Actor::operator(),
                        env.alias().await,
                        &format!("/notes-set-{round}"),
                    )
                    .await
                    .expect("alias");
                })
            }),
            ("an alias deleted", |env, _| {
                Box::pin(async move {
                    paths::delete_alias(env.two(), &Actor::operator(), env.alias().await)
                        .await
                        .expect("deleted");
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "item metadata",
        calls: &[("paths/mod.rs", "&format!(\"meta:{id}\")")],
        bins: &["BIN"],
        read: |env| Box::pin(async move { debug(env.one().paths.item_meta(env.item).await) }),
        inputs: &[("the item's metadata saved", |env, round| {
            Box::pin(async move {
                env.edit_on_two(json!({
                    "meta": { "title": format!("Meta {round}"), "description": "", "noindex": round % 2 == 1 }
                }))
                .await;
            })
        })],
        page: false,
        setup: None,
    },
    Surface {
        name: "anonymous menus",
        calls: &[(
            "paths/layout.rs",
            "&format!(\"menus:anonymous:e{epoch}:{}\", language_now(ctx).await?.0)",
        )],
        bins: &["BIN"],
        read: |env| Box::pin(env.shown("/", "/layout/menus")),
        inputs: &[
            ("a menu saved", |env, round| {
                Box::pin(async move {
                    main_menu(env.two(), env.item, &format!("Notes {round}")).await;
                })
            }),
            ("the linked item retitled", retitle),
            ("the linked item unpublished", unpublish),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "anonymous layouts",
        calls: &[(
            "paths/layout.rs",
            "&format!(\"layout:anonymous:e{epoch}:{code}:{name}\")",
        )],
        bins: &["BIN"],
        read: |env| Box::pin(env.shown("/", "/layout/meta")),
        inputs: &[("the site's name saved", |env, round| {
            Box::pin(async move {
                env.two()
                    .save_site(SiteConfig {
                        name: format!("Layout {round}"),
                        front_page_subtype: String::new(),
                    })
                    .await
                    .expect("saved");
            })
        })],
        page: true,
        setup: None,
    },
    Surface {
        name: "sitemap",
        calls: &[("paths/resolve.rs", "&format!(\"sitemap:e{epoch}:{name}\")")],
        bins: &["BIN"],
        read: |env| {
            Box::pin(async move {
                let mut visitor = env.visitor.lock().await;
                let response = visitor.get("/sitemap/1.xml").await;
                format!("{} {}", response.status, response.text())
            })
        },
        inputs: &[
            ("an item published", |env, round| {
                Box::pin(async move {
                    article(env.two(), &format!("Mapped {round}"), true, None).await;
                })
            }),
            ("an item retitled", retitle),
            ("an item unpublished", unpublish),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "address sources",
        calls: &[("paths/sources.rs", "&key")],
        bins: &["BIN"],
        read: |env| {
            Box::pin(async move {
                let mut visitor = env.visitor.lock().await;
                visitor
                    .inertia_get("/topics/languages/rust")
                    .await
                    .status
                    .to_string()
            })
        },
        inputs: &[
            ("the named parent unpublished", |env, _| {
                Box::pin(async move {
                    set_published(env.two(), env.parent, false).await;
                })
            }),
            ("the named parent published again", |env, _| {
                Box::pin(async move {
                    set_published(env.two(), env.parent, true).await;
                })
            }),
        ],
        page: false,
        setup: None,
    },
    Surface {
        name: "pieces",
        calls: &[("themes/placements.rs", "&key")],
        bins: &["BIN"],
        read: |env| Box::pin(env.shown("/", "/layout/zones")),
        inputs: &[
            ("the placements saved", |env, round| {
                Box::pin(async move {
                    placements(env.two(), &format!("Hello {round}")).await;
                })
            }),
            ("an item of a listing piece unpublished", unpublish),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "home page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN", "KERNEL_BIN"],
        read: |env| Box::pin(env.shown("/", "/items")),
        inputs: &[
            ("an item published", |env, round| {
                Box::pin(async move {
                    article(env.two(), &format!("Front {round}"), true, None).await;
                })
            }),
            ("an item retitled", retitle),
            ("an item unpublished", unpublish),
            ("the anonymous view revoked", revoke_anonymous_views),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "item page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| Box::pin(env.shown_item()),
        inputs: &[
            ("the item retitled", retitle),
            ("the bylines turned off", |env, _| {
                Box::pin(async move {
                    card_settings(env.two(), false).await;
                })
            }),
            ("the item unpublished", unpublish),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "item page access",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| Box::pin(env.shown_item()),
        inputs: &[("the anonymous view revoked", revoke_anonymous_views)],
        page: true,
        setup: None,
    },
    Surface {
        name: "term page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| Box::pin(env.shown("/topics/languages", "/term")),
        inputs: &[
            ("the term retitled", |env, round| {
                Box::pin(async move {
                    let ctx = env.two();
                    let stored = ctx.entities.get_raw(env.parent).await.expect("stored");
                    ctx.entities
                        .edit(
                            env.parent,
                            stored.revision_id,
                            RevisionMeta::default(),
                            |data| {
                                data.title = format!("Languages {round}");
                                Ok(())
                            },
                        )
                        .await
                        .expect("retitled");
                })
            }),
            ("the term unpublished", |env, _| {
                Box::pin(async move {
                    set_published(env.two(), env.parent, false).await;
                })
            }),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "listing page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| Box::pin(env.shown("/news", "/results")),
        inputs: &[
            ("an item published", |env, round| {
                Box::pin(async move {
                    article(env.two(), &format!("Listed {round}"), true, None).await;
                })
            }),
            ("an item retitled", retitle),
            ("an item unpublished", unpublish),
            ("the listing saved", |env, round| {
                Box::pin(async move {
                    let mut listing = news("News");
                    listing.page_size = 1 + u32::try_from(round).expect("small");
                    listings::save(env.two(), &Actor::operator(), listing, false)
                        .await
                        .expect("saved");
                })
            }),
        ],
        page: true,
        setup: None,
    },
    Surface {
        name: "search page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| Box::pin(env.shown("/search?q=notes", "/found")),
        inputs: &[
            ("the search settings saved", |env, _| {
                Box::pin(async move {
                    let ctx = env.two();
                    let mut settings = corlith_kernel::search::settings(ctx)
                        .await
                        .expect("settings");
                    settings.page_size += 1;
                    corlith_kernel::search::save_settings(ctx, &Actor::operator(), settings)
                        .await
                        .expect("saved");
                })
            }),
            ("the item unpublished", unpublish),
        ],
        page: true,
        setup: Some(|env, _| Box::pin(env.searchable())),
    },
    Surface {
        name: "card page",
        calls: &[("pages.rs", "&base")],
        bins: &["PAGES_BIN"],
        read: |env| {
            Box::pin(async move {
                let path = cards::page_path(env.card);
                env.shown(&path, "/card").await
            })
        },
        inputs: &[
            ("the card retitled", |env, round| {
                Box::pin(async move {
                    card(env.two(), &env.ada, true, &format!("Ada {round}")).await;
                })
            }),
            ("the card turned off", |env, _| {
                Box::pin(async move {
                    card(env.two(), &env.ada, false, "Ada Lovelace").await;
                })
            }),
            ("the card turned on", |env, _| {
                Box::pin(async move {
                    card(env.two(), &env.ada, true, "Ada Lovelace").await;
                })
            }),
            ("the account blocked", |env, _| {
                Box::pin(async move {
                    governance::set_user_status(
                        env.two(),
                        &Actor::operator(),
                        env.ada.id,
                        UserStatus::Blocked,
                    )
                    .await
                    .expect("blocked");
                })
            }),
        ],
        page: true,
        setup: None,
    },
];

/// One test per surface, and the list of surfaces tested.
macro_rules! surfaces {
    ($($test:ident => $name:literal,)*) => {
        $(
            #[corlith_db::test]
            async fn $test(db: Db) {
                check(db, $name).await;
            }
        )*
        const TESTED: &[&str] = &[$($name),*];
    };
}

surfaces! {
    site_settings_follow_their_inputs => "site settings",
    display_documents_follow_their_inputs => "display documents",
    configuration_translations_follow_their_inputs => "configuration translations",
    interface_overrides_follow_their_inputs => "interface overrides",
    language_settings_follow_their_inputs => "language settings",
    listing_definitions_follow_their_inputs => "listing definitions",
    listing_feeds_follow_their_inputs => "listing feeds",
    card_settings_follow_their_inputs => "card settings",
    search_settings_follow_their_inputs => "search settings",
    stage_sets_follow_their_inputs => "stage sets",
    text_formats_follow_their_inputs => "text formats",
    rendered_text_follows_its_inputs => "rendered text",
    theme_documents_follow_their_inputs => "theme documents",
    paths_documents_follow_their_inputs => "paths documents",
    menus_follow_their_inputs => "menus",
    path_lookups_follow_their_inputs => "path lookups",
    alias_records_follow_their_inputs => "alias records",
    item_metadata_follows_its_inputs => "item metadata",
    anonymous_menus_follow_their_inputs => "anonymous menus",
    anonymous_layouts_follow_their_inputs => "anonymous layouts",
    the_sitemap_follows_its_inputs => "sitemap",
    address_sources_follow_their_inputs => "address sources",
    pieces_follow_their_inputs => "pieces",
    the_home_page_follows_its_inputs => "home page",
    an_item_page_follows_its_inputs => "item page",
    an_item_page_follows_its_access => "item page access",
    a_term_page_follows_its_inputs => "term page",
    a_listing_page_follows_its_inputs => "listing page",
    the_search_page_follows_its_inputs => "search page",
    a_card_page_follows_its_inputs => "card page",
}

/// Read `surface` on the first instance (twice: the second is served from the cache), change
/// each input on the second, and require the first to serve something else afterwards.
async fn check(db: Db, surface: &str) {
    let surface = SURFACES
        .iter()
        .find(|candidate| candidate.name == surface)
        .unwrap_or_else(|| panic!("{surface} is a surface"));
    let env = Env::new(db).await;
    if let Some(setup) = surface.setup {
        setup(&env, 0).await;
    }
    for (round, (input, change)) in surface.inputs.iter().enumerate() {
        let round = round + 1;
        env.one().pages.settle().await;
        let before = (surface.read)(&env).await;
        // Read again until the page cache answers (a job of the setup that commits between two
        // reads moves the change counter, and the next read renders anew).
        for attempt in 0.. {
            let hits = env.one().pages.stats().hits;
            let again = (surface.read)(&env).await;
            assert_eq!(
                again, before,
                "{}: two reads without a change differ",
                surface.name
            );
            // A page that is not shown (a 404) is not cached: nothing to wait for.
            if !surface.page || !before.contains("Site/") || env.one().pages.stats().hits > hits {
                break;
            }
            assert!(
                attempt < 20,
                "{}: a read is never served from the page cache",
                surface.name
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        change(&env, round).await;
        let after = (surface.read)(&env).await;
        assert_ne!(
            after, before,
            "{}: after \"{input}\" on the other instance, this one still serves what it served \
             before",
            surface.name
        );
    }
}

/// The two instances and what every surface reads.
struct Env {
    one: App,
    two: App,
    _plugins: tempfile::TempDir,
    key: SigningKey,
    /// An anonymous visitor of the first instance.
    visitor: Mutex<TestClient>,
    ada: User,
    /// "Notes", by Ada, published, at `/notes`, linked from the main menu.
    item: Uuid,
    /// Ada's card (on; bylines on).
    card: Uuid,
    /// The term "Languages" (`/topics/languages`) and its child "Rust".
    parent: Uuid,
    /// The redirect from `/old-notes`.
    redirect: Uuid,
}

impl Env {
    async fn new(db: Db) -> Self {
        let plugins = tempfile::tempdir().expect("dir");
        let (key, public) = generate_keypair();
        let build = |db: Db| {
            let dir = plugins.path().to_owned();
            let public = public.clone();
            async move {
                app_with(db, move |builder| {
                    builder
                        .plugins_dir(dir)
                        .jobs_workers(true)
                        .worker_config(|config| {
                            config.poll_interval = std::time::Duration::from_millis(50);
                        })
                        .settings(move |settings| settings.plugins.trusted_keys = vec![public])
                })
                .await
            }
        };
        let one = build(db.clone()).await;
        let two = build(db).await;
        let ctx = one.context();
        admin(ctx).await;
        governance::grant(
            ctx,
            &Actor::operator(),
            corlith_auth::AUTHENTICATED_ROLE,
            cards::CARDS_PUBLISH_OWN,
            false,
        )
        .await
        .expect("grants");
        let mut languages = ctx.languages.settings().await.expect("languages");
        languages.languages.push(Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
        corlith_kernel::language::save_settings(ctx, &Actor::operator(), languages)
            .await
            .expect("languages");
        paths::save_pattern(
            ctx,
            &Actor::operator(),
            "content",
            "article",
            "{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        corlith_kernel::terms::create_set(ctx, &Actor::operator(), name("topics"), "Topics", "")
            .await
            .expect("set");
        paths::save_pattern(
            ctx,
            &Actor::operator(),
            "term",
            "topics",
            "topics/{parents}/{title}",
            "",
            "",
        )
        .await
        .expect("pattern");
        let parent = term(ctx, "Languages", None).await;
        term(ctx, "Rust", Some(parent)).await;
        let ada = user(ctx, "ada", &[]).await;
        let item = article(ctx, "Notes", true, Some(&ada)).await.id;
        listings::save(ctx, &Actor::operator(), news("News"), true)
            .await
            .expect("listing");
        main_menu(ctx, item, "Notes").await;
        card_settings(ctx, true).await;
        let card = card(ctx, &ada, true, "Ada Lovelace").await;
        let redirect = paths::save_redirect(ctx, &Actor::operator(), None, "/old-notes", "/", 301)
            .await
            .expect("redirect")
            .id;
        placements(ctx, "Hello").await;
        let visitor = Mutex::new(visitor(&one).await);
        let env = Self {
            one,
            two,
            _plugins: plugins,
            key,
            visitor,
            ada,
            item,
            card,
            parent,
            redirect,
        };
        // What the setup queued (the term set's follow-up, aliases) is done before reading.
        for _ in 0..200 {
            if env
                .one()
                .paths
                .alias_of("term", parent)
                .await
                .expect("alias")
                .as_deref()
                == Some("/topics/languages")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        env
    }

    /// The id of the item's alias.
    async fn alias(&self) -> Uuid {
        self.two()
            .paths
            .store()
            .alias_of("content", self.item, corlith_paths::schema::NO_LANGUAGE)
            .await
            .expect("read")
            .expect("an alias")
            .id
    }

    fn one(&self) -> &AppContext {
        self.one.context()
    }

    fn two(&self) -> &AppContext {
        self.two.context()
    }

    /// The status and component of `path` for the first instance's visitor, and its props at
    /// `pointer`.
    async fn shown(&self, path: &str, pointer: &str) -> String {
        let mut visitor = self.visitor.lock().await;
        let mut response = visitor.inertia_get(path).await;
        let mut moved = String::new();
        if response.status.is_redirection() {
            let location = response.location().unwrap_or_default().to_owned();
            moved = format!("{} {location} ", response.status);
            response = visitor.inertia_get(&location).await;
        }
        if response.status != StatusCode::OK {
            return format!("{moved}{}", response.status);
        }
        let page = response.page();
        format!(
            "{moved}{} {}",
            page.component,
            Value::Object(page.props.clone())
                .pointer(pointer)
                .cloned()
                .unwrap_or(Value::Null)
        )
    }

    /// The item's page: the item, and its page metadata.
    async fn shown_item(&self) -> String {
        format!(
            "{} {}",
            self.shown(&format!("/content/{}", self.item), "/entity")
                .await,
            self.shown(&format!("/content/{}", self.item), "/layout/meta")
                .await
        )
    }

    /// Save the item through the admin's item form on the second instance, with `extra`.
    async fn edit_on_two(&self, extra: Value) {
        let ctx = self.two();
        let entity = ctx.entities.get_raw(self.item).await.expect("stored");
        let mut body = json!({
            "title": entity.title, "published": entity.status, "fields": entity.fields,
            "revision_id": entity.revision_id,
        });
        if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
            body.extend(extra);
        }
        let mut root = login(&self.two, "root").await;
        let path = format!("/admin/content/content/{}", self.item);
        let response = send(&mut root, Method::PUT, &path, body, &format!("{path}/edit")).await;
        assert!(response.status.is_redirection(), "{}", response.text());
    }

    /// Wait until the item is found by the search (the index is updated by a job).
    async fn searchable(&self) {
        for _ in 0..200 {
            let mut visitor = self.visitor.lock().await;
            let response = visitor.inertia_get("/search?q=notes").await;
            if response.status == StatusCode::OK
                && response.page().props["found"].to_string().contains("Notes")
            {
                return;
            }
            drop(visitor);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the item was never indexed");
    }

    /// Install the default theme on the first instance (through the admin) and use it.
    async fn install_harbour(&self) {
        let source =
            Package::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour"))
                .expect("the default theme reads");
        let mut package =
            Package::new(source.manifest_bytes().to_vec(), Vec::new()).expect("valid theme");
        for (path, bytes) in source.assets() {
            package.insert_asset(path, bytes.clone()).expect("asset");
        }
        package.sign(&self.key);
        let archive = package.to_archive().expect("archive");
        let mut root = login(&self.one, "root").await;
        const BOUNDARY: &str = "corlith-theme-boundary";
        let mut body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"package\"; filename=\"theme.tar.gz\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(&archive);
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let request =
            corlith_http::testing::inertia(Method::POST, "/admin/plugins", root.version())
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={BOUNDARY}"),
                )
                .header("referer", "http://localhost:8080/admin/themes")
                .body(Body::from(body))
                .expect("request");
        let response = root.send(request).await;
        assert_redirect(&response, 302, "/admin/themes");
        let listed = page(&mut root, "/admin/themes", "Admin/Themes/Index").await;
        let consent = listed.props["themes"]
            .as_array()
            .expect("themes")
            .iter()
            .find(|theme| theme["package"]["id"] == json!("harbour"))
            .expect("listed")["package"]["consent_sha256"]
            .clone();
        let response = send(
            &mut root,
            Method::POST,
            "/admin/plugins/harbour/enable",
            json!({ "capabilities": [], "consent_sha256": consent, "password": PASSWORD }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 302, "/admin/themes");
        let response = send(
            &mut root,
            Method::PUT,
            "/admin/themes/site",
            json!({ "theme": "harbour" }),
            "/admin/themes",
        )
        .await;
        assert_redirect(&response, 303, "/admin/themes");
    }
}

/// `value` as text: what is compared.
fn debug(value: impl std::fmt::Debug) -> String {
    format!("{value:?}")
}

async fn root_principal(ctx: &AppContext) -> corlith_auth::Principal {
    let root = ctx
        .users
        .find_by_username("root")
        .await
        .expect("read")
        .expect("root");
    ctx.access
        .principal_for(Some(root.id))
        .await
        .expect("principal")
}

async fn term(ctx: &AppContext, title: &str, parent: Option<Uuid>) -> Uuid {
    let mut data = corlith_entity::EntityData::new(title).published(true);
    if let Some(parent) = parent {
        data.fields.insert(
            corlith_kernel::terms::PARENT_FIELD.to_owned(),
            json!(parent.to_string()),
        );
    }
    ctx.entities
        .create(
            corlith_entity::NewEntity::new(name("term"), name("topics"), data),
            RevisionMeta::default(),
        )
        .await
        .expect("term")
        .id
}

/// The `news` listing of articles at `/news` (with a feed), labelled `label`.
fn news(label: &str) -> corlith_listing::Listing {
    serde_json::from_value(json!({
        "name": "news", "label": label, "entity_type": "content", "subtypes": ["article"],
        "page_size": 10, "sort": [{ "by": "title" }],
        "page": { "path": "/news", "title": "News", "feed": "atom" },
    }))
    .expect("a listing")
}

async fn main_menu(ctx: &AppContext, item: Uuid, title: &str) {
    paths::save_menu(
        ctx,
        &Actor::operator(),
        "main",
        "Main",
        vec![MenuLink {
            id: "notes".into(),
            title: title.into(),
            target: LinkTarget::Item { id: item },
            position: 0,
            enabled: true,
            children: vec![],
        }],
    )
    .await
    .expect("menu");
}

async fn card_settings(ctx: &AppContext, bylines: bool) {
    cards::save_settings(
        ctx,
        &Actor::operator(),
        CardSettings {
            pages: Pages::Chosen,
            bylines,
            fields: [("biography".to_owned(), Audience::Public)].into(),
        },
    )
    .await
    .expect("card settings");
}

/// The account's own card, saved as the account under the terms its form shows now.
async fn card(ctx: &AppContext, account: &User, published: bool, title: &str) -> Uuid {
    let principal = ctx
        .access
        .principal_for(Some(account.id))
        .await
        .expect("principal");
    let revision = cards::card_of(ctx, account.id)
        .await
        .expect("reads")
        .map(|card| card.revision_id);
    let Value::Object(fields) = json!({
        "biography": { "value": "Writes compilers.", "format": "plain" },
    }) else {
        unreachable!()
    };
    let agreed = cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    );
    cards::save(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        revision,
        EntityEdit {
            title: title.to_owned(),
            published,
            fields,
        },
        Some(agreed),
    )
    .await
    .expect("card saved")
    .id
}

async fn stage_set(ctx: &AppContext, label: &str, create: bool) {
    let set = serde_json::from_value(json!({
        "name": "editorial", "label": label,
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true },
        ],
        "start": "draft",
        "moves": [{ "name": "publish", "label": "Publish", "from": ["draft"], "to": "published" }],
        "subtypes": [],
    }))
    .expect("a stage set");
    corlith_kernel::stages::config::save(ctx, &Actor::operator(), set, create)
        .await
        .expect("stage set");
}

async fn placements(ctx: &AppContext, text: &str) {
    let placements = serde_json::from_value(json!({ "placements": [
        { "id": "hello", "zone": "footer", "title": "", "piece": { "kind": "text", "text": text } },
        { "id": "latest", "zone": "after_content", "title": "Latest",
          "piece": { "kind": "listing", "listing": "news", "limit": 5 } },
    ]}))
    .expect("placements");
    corlith_kernel::themes::placements::save(ctx, &Actor::operator(), placements)
        .await
        .expect("placements");
}

async fn set_published(ctx: &AppContext, id: Uuid, published: bool) {
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    ctx.entities
        .edit(id, stored.revision_id, RevisionMeta::default(), |data| {
            data.status = published;
            Ok(())
        })
        .await
        .expect("saved");
}

fn retitle(env: &Env, round: usize) -> Fut<'_, ()> {
    Box::pin(async move {
        let ctx = env.two();
        let stored: Entity = ctx.entities.get_raw(env.item).await.expect("stored");
        ctx.entities
            .edit(
                env.item,
                stored.revision_id,
                RevisionMeta::default(),
                |data| {
                    data.title = format!("Notes, revised {round}");
                    Ok(())
                },
            )
            .await
            .expect("retitled");
    })
}

fn unpublish(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(async move { set_published(env.two(), env.item, false).await })
}

fn revoke_anonymous_views(env: &Env, _: usize) -> Fut<'_, ()> {
    Box::pin(async move {
        governance::save_grants(
            env.two(),
            &Actor::operator(),
            [("anonymous".to_owned(), Vec::new())].into(),
            false,
            &[],
        )
        .await
        .expect("revoked through the gate");
    })
}

// ---------------------------------------------------------------------------------------
// The tripwire
// ---------------------------------------------------------------------------------------

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace root")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "target" | "tests" | "node_modules" | "fuzz" | ".git" | "benches"
            ) {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// The source compiled into a running application: everything before the file's test module.
fn without_tests(source: &str) -> &str {
    let mut at = 0;
    while let Some(found) = source[at..].find("#[cfg(test)]") {
        let start = at + found;
        if source[start + "#[cfg(test)]".len()..]
            .trim_start()
            .starts_with("mod ")
        {
            return &source[..start];
        }
        at = start + 1;
    }
    source
}

/// The first argument of the call whose `(` ends at `open`, as written (whitespace collapsed).
fn first_argument(source: &str, open: usize) -> String {
    let mut depth = 0_usize;
    let mut end = source.len();
    for (index, c) in source[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => {
                end = open + index;
                break;
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                end = open + index;
                break;
            }
            _ => {}
        }
    }
    source[open..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every cache call (`get_or_compute`, `get_or_compute_json`, `get_or_render`) and every bin
/// (`bin(CONSTANT)`) in `source`: `(call, key or bin)`.
fn cache_uses(source: &str) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for call in ["get_or_compute_json", "get_or_compute", "get_or_render"] {
        let needle = format!(".{call}");
        let mut at = 0;
        while let Some(index) = source[at..].find(&needle) {
            let after = at + index + needle.len();
            at = after;
            let rest = &source[after..];
            // Not a longer name (`get_or_compute` inside `get_or_compute_json`).
            let rest = rest.strip_prefix("::").map_or(rest, |turbo| {
                turbo.find('(').map_or(turbo, |open| &turbo[open..])
            });
            if let Some(stripped) = rest.strip_prefix('(') {
                let open = source.len() - stripped.len();
                found.push((
                    match call {
                        "get_or_compute_json" => "get_or_compute_json",
                        "get_or_compute" => "get_or_compute",
                        _ => "get_or_render",
                    },
                    first_argument(source, open),
                ));
            }
        }
    }
    let mut at = 0;
    while let Some(index) = source[at..].find("bin(") {
        let start = at + index;
        at = start + 4;
        let before = source[..start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let argument = first_argument(source, start + 4);
        let argument = argument
            .strip_prefix("Identifier::new(")
            .and_then(|inner| inner.trim_end_matches('?').strip_suffix(')'))
            .unwrap_or(&argument)
            .to_owned();
        if !argument.is_empty() && argument.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
            found.push(("bin", argument));
        }
    }
    found
}

/// Every cache call and bin of the workspace's running code is covered by a surface of the
/// harness, and every surface names calls and bins that exist: a cache added, moved or removed
/// fails here until [`SURFACES`] follows.
#[test]
fn every_cache_call_and_bin_is_a_surface_of_the_harness() {
    let root = workspace();
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    assert!(files.len() > 50, "the scan must see the workspace");
    let mut calls = BTreeSet::new();
    let mut bins = BTreeSet::new();
    for path in &files {
        let name = path
            .strip_prefix(&root)
            .expect("inside")
            .to_string_lossy()
            .replace('\\', "/");
        // The cache crate defines the API; its own uses are its tests'.
        if name.starts_with("crates/corlith-cache/") {
            continue;
        }
        let source = std::fs::read_to_string(path).expect("readable");
        for (call, argument) in cache_uses(without_tests(&source)) {
            let file = name.strip_prefix(KERNEL).unwrap_or(&name).to_owned();
            if call == "bin" {
                bins.insert(argument);
            } else {
                calls.insert((file, argument));
            }
        }
    }
    let covered: BTreeSet<(String, String)> = SURFACES
        .iter()
        .flat_map(|surface| surface.calls.iter())
        .map(|(file, key)| ((*file).to_owned(), (*key).to_owned()))
        .collect();
    let missing: Vec<_> = calls.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "cache calls no surface of the harness covers (add each, with its inputs, to SURFACES): \
         {missing:?}"
    );
    let stale: Vec<_> = covered.difference(&calls).collect();
    assert!(
        stale.is_empty(),
        "surfaces name cache calls that no longer exist: {stale:?}"
    );
    let named: BTreeSet<String> = SURFACES
        .iter()
        .flat_map(|surface| surface.bins.iter())
        .map(|bin| (*bin).to_owned())
        .collect();
    assert_eq!(
        bins, named,
        "the bins the code makes and the bins the surfaces are cached in differ"
    );
}

/// Every surface has its test, and every input its change.
#[test]
fn every_surface_has_its_test() {
    let names: BTreeSet<&str> = SURFACES.iter().map(|surface| surface.name).collect();
    assert_eq!(names.len(), SURFACES.len(), "a surface is listed twice");
    let tested: BTreeSet<&str> = TESTED.iter().copied().collect();
    assert_eq!(
        names, tested,
        "surfaces without a test, or tests without a surface"
    );
    for surface in SURFACES {
        assert!(!surface.inputs.is_empty(), "{} has no input", surface.name);
        assert!(
            !surface.calls.is_empty(),
            "{} covers no cache call",
            surface.name
        );
    }
}

/// The scanner sees each shape of call the source uses.
#[test]
fn the_cache_scanner_sees_every_call_shape() {
    let source = r#"
        fn a() {
            bin.get_or_compute_json("site", || async {});
            bin.get_or_compute_json::<u64, _, _>(&format!("x:{a}", b), || c);
            self.bin().get_or_compute(&key, || d);
            pages.get_or_render(&base, request, || e);
            let bin = |name: &str| Identifier::new(name).map(|name| cache.bin(name));
            bin(PAGES_BIN)?;
            wiring.cache.bin(Identifier::new(BIN)?);
            self.get_or_compute_jsonish(1);
        }
        #[cfg(test)]
        mod tests { fn b() { bin.get_or_compute_json(PROBE, || f); } }
    "#;
    let found = cache_uses(without_tests(source));
    assert_eq!(
        found,
        vec![
            ("get_or_compute_json", "\"site\"".to_owned()),
            ("get_or_compute_json", "&format!(\"x:{a}\", b)".to_owned()),
            ("get_or_compute", "&key".to_owned()),
            ("get_or_render", "&base".to_owned()),
            ("bin", "PAGES_BIN".to_owned()),
            ("bin", "BIN".to_owned()),
        ]
    );
}
