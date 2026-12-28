//! Every cached surface, with its inputs and what each must lead to.

use super::*;

/// Every cached surface. Keep in step with the source: see the tripwire.
pub(crate) const SURFACES: &[Surface] = &[
    Surface {
        name: "site settings",
        calls: &[("context.rs", "\"site\"")],
        read: |env| Box::pin(async move { debug(env.one().site().await) }),
        inputs: &[Input {
            name: "the site's name saved",
            change: |env, round| Box::pin(site_name(env.two(), format!("Site {round}"))),
            expect: Expect::Changed {
                new: |round| q(&format!("Site {round}")),
                old: |_| q("Harness"),
            },
        }],
        cached: Cached::In("kernel", "site"),
        setup: None,
    },
    Surface {
        name: "the site's clock",
        calls: &[("editorial/mod.rs", "SETTINGS_DOCUMENT")],
        read: |env| {
            Box::pin(async move { debug(corlith_kernel::editorial::chosen_zone(env.one()).await) })
        },
        inputs: &[Input {
            name: "the time zone saved",
            change: |env, _| Box::pin(time_zone(env.two(), "America/Denver")),
            expect: Expect::Changed {
                new: |_| q("America/Denver"),
                old: |_| "None".to_owned(),
            },
        }],
        cached: Cached::In("kernel", "editorial.settings"),
        setup: None,
    },
    Surface {
        name: "display documents",
        calls: &[
            ("display.rs", "&format!(\"display:{name}\")"),
            ("display.rs", "stored(&document)"),
            ("display.rs", "stored(&document)"),
        ],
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
        inputs: &[Input {
            name: "a presentation saved",
            change: |env, round| {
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
                    corlith_kernel::display::save_presentation(
                        ctx,
                        &Actor::testing_operator(),
                        presentation,
                    )
                    .await
                    .expect("saved");
                })
            },
            expect: Expect::Changed {
                new: |round| q(&format!("Full {round}")),
                old: |_| q("Full page"),
            },
        }],
        cached: Cached::In("kernel", "display:"),
        setup: None,
    },
    Surface {
        name: "configuration translations",
        calls: &[
            (
                "language/configuration.rs",
                "&format!(\"config_translation:{document}\")",
            ),
            ("language/configuration.rs", "overlay(code, name)"),
            ("language/configuration.rs", "overlay(code, name)"),
            (
                "crates/corlith-admin/src/config_translation.rs",
                "overlay(&language.code, &document)",
            ),
            (
                "crates/corlith-admin/src/config_translation.rs",
                "overlay(&language.code, &name)",
            ),
        ],
        read: |env| {
            Box::pin(async move {
                debug(
                    env.one()
                        .config_translations
                        .overlay("de", "menu.main")
                        .await
                        .map(|overlay| overlay.texts),
                )
            })
        },
        inputs: &[
            Input {
                name: "a translation saved",
                change: |env, round| {
                    Box::pin(menu_label_in(env.two(), "de", format!("Principal {round}")))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Principal {round}")),
                    old: |_| q("Principal"),
                },
            },
            Input {
                name: "a translation changed by a configuration import",
                change: |env, round| {
                    Box::pin(async move {
                        let ctx = env.two();
                        let document = "config_translation.de.menu.main";
                        let mut overlay = ctx
                            .config
                            .get(document)
                            .await
                            .expect("read")
                            .expect("there");
                        overlay["texts"]["label"] = json!(format!("Importé {round}"));
                        import(ctx, &[(document, overlay)]).await;
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Importé {round}")),
                    old: |round| q(&format!("Principal {}", round - 1)),
                },
            },
            Input {
                name: "the language removed",
                change: |env, _| {
                    Box::pin(async move {
                        let ctx = env.two();
                        let mut settings = ctx.languages.settings().await.expect("languages");
                        settings.languages.retain(|language| language.code != "de");
                        corlith_kernel::language::save_settings(
                            ctx,
                            &Actor::testing_operator(),
                            settings,
                        )
                        .await
                        .expect("languages");
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Importé {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "config_translation:"),
        setup: Some(|env, _| {
            Box::pin(async move {
                // A language no content is written in, so it can be removed.
                let ctx = env.one();
                let mut languages = ctx.languages.settings().await.expect("languages");
                languages.languages.push(Language {
                    code: "de".into(),
                    name: "Deutsch".into(),
                    direction: Direction::Ltr,
                    enabled: true,
                    prefix: None,
                    domain: None,
                });
                corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), languages)
                    .await
                    .expect("languages");
                menu_label_in(ctx, "de", "Principal".to_owned()).await;
            })
        }),
    },
    Surface {
        name: "interface overrides",
        calls: &[
            ("language/interface.rs", "&document"),
            ("language/exchange.rs", "overrides(code)"),
            ("language/interface.rs", "overrides(code)"),
            ("language/interface.rs", "overrides(corlith_i18n::ENGLISH)"),
            (
                "crates/corlith-admin/src/interface.rs",
                "overrides(&language.code)",
            ),
        ],
        read: |env| Box::pin(async move { debug(env.one().interface.overrides("fr").await) }),
        inputs: &[
            Input {
                name: "an override added",
                change: |env, round| Box::pin(override_in_french(env.two(), round)),
                expect: Expect::Added {
                    new: |round| q(&format!("Caché {round}")),
                },
            },
            Input {
                name: "an override changed",
                change: |env, round| Box::pin(override_in_french(env.two(), round)),
                expect: Expect::Changed {
                    new: |round| q(&format!("Caché {round}")),
                    old: |round| q(&format!("Caché {}", round - 1)),
                },
            },
        ],
        cached: Cached::In("kernel", "interface."),
        setup: None,
    },
    Surface {
        name: "language settings",
        calls: &[("language/mod.rs", "\"language.settings\"")],
        read: |env| Box::pin(async move { debug(env.one().languages.settings().await) }),
        inputs: &[Input {
            name: "the languages saved",
            change: |env, round| {
                Box::pin(async move {
                    let ctx = env.two();
                    let mut settings = ctx.languages.settings().await.expect("languages");
                    for language in &mut settings.languages {
                        if language.code == "fr" {
                            language.name = format!("Français {round}");
                        }
                    }
                    corlith_kernel::language::save_settings(
                        ctx,
                        &Actor::testing_operator(),
                        settings,
                    )
                    .await
                    .expect("languages");
                })
            },
            expect: Expect::Changed {
                new: |round| q(&format!("Français {round}")),
                old: |_| q("Français"),
            },
        }],
        cached: Cached::In("kernel", "language.settings"),
        setup: None,
    },
    Surface {
        name: "listing definitions",
        calls: &[("listings.rs", "\"listings\"")],
        read: |env| Box::pin(async move { debug(listings::stored(env.one()).await) }),
        inputs: &[
            Input {
                name: "a listing saved",
                change: |env, round| Box::pin(save_news(env.two(), format!("News {round}"), 10)),
                expect: Expect::Changed {
                    new: |round| q(&format!("News {round}")),
                    old: |_| q("News"),
                },
            },
            Input {
                name: "a listing changed by a configuration import",
                change: |env, round| {
                    Box::pin(async move {
                        let ctx = env.two();
                        let mut listing = ctx
                            .config
                            .get("listing.news")
                            .await
                            .expect("read")
                            .expect("there");
                        listing["label"] = json!(format!("Imported {round}"));
                        listing["page"]["title"] = json!(format!("Imported {round}"));
                        import(ctx, &[("listing.news", listing)]).await;
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Imported {round}")),
                    old: |round| q(&format!("News {}", round - 1)),
                },
            },
            Input {
                name: "a listing deleted",
                change: |env, _| {
                    Box::pin(async move {
                        listings::delete(env.two(), &Actor::testing_operator(), "news")
                            .await
                            .expect("deleted");
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Imported {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "listings"),
        setup: None,
    },
    Surface {
        name: "listing feeds",
        calls: &[
            ("listings.rs", "&format!(\"feed:e{epoch}:{name}:{code}\")"),
            (
                "crates/corlith-admin/src/listings.rs",
                "feed(&ctx, listing.name.as_str())",
            ),
        ],
        read: |env| Box::pin(async move { debug(listings::feed(env.one(), "news").await) }),
        inputs: &[
            Input {
                name: "an item published",
                change: |env, round| Box::pin(published(env, "Fresh", round)),
                expect: Expect::Added {
                    new: |round| format!("Fresh {round}"),
                },
            },
            Input {
                name: "an item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| format!("Notes, revised {round}"),
                    old: |_| ">Notes<".to_owned(),
                },
            },
            Input {
                name: "an item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![format!("Notes, revised {}", round - 1)],
                    status: None,
                },
            },
            Input {
                name: "the anonymous view revoked",
                change: revoke_anonymous_views,
                expect: Expect::Hidden {
                    gone: |_| vec!["Fresh 1".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "feed:e"),
        setup: None,
    },
    Surface {
        name: "card settings",
        calls: &[("cards.rs", "SETTINGS_DOCUMENT")],
        read: |env| Box::pin(async move { debug(cards::settings(env.one()).await) }),
        inputs: &[
            Input {
                name: "the bylines turned off",
                change: |env, _| Box::pin(card_settings(env.two(), false, Audience::Public)),
                expect: Expect::Changed {
                    new: |_| "bylines: false".to_owned(),
                    old: |_| "bylines: true".to_owned(),
                },
            },
            Input {
                name: "a field made private",
                change: |env, _| Box::pin(card_settings(env.two(), false, Audience::Own)),
                expect: Expect::Changed {
                    new: |_| "Own".to_owned(),
                    old: |_| "Public".to_owned(),
                },
            },
        ],
        cached: Cached::In("kernel", "card.settings"),
        setup: None,
    },
    Surface {
        name: "image renditions",
        calls: &[("renditions.rs", "DOCUMENT")],
        read: |env| Box::pin(async move { debug(env.one().media.renditions().await) }),
        inputs: &[
            Input {
                name: "a rendition added",
                change: card_added,
                expect: Expect::Added {
                    new: |round| format!("width: Some({})", 100 + round),
                },
            },
            Input {
                name: "a rendition changed",
                change: card_changed,
                expect: Expect::Changed {
                    new: |round| format!("width: Some({})", 100 + round),
                    old: |round| format!("width: Some({})", 99 + round),
                },
            },
            Input {
                name: "a rendition changed by a configuration import",
                change: card_imported,
                expect: Expect::Changed {
                    new: |round| format!("width: Some({})", 100 + round),
                    old: |round| format!("width: Some({})", 99 + round),
                },
            },
            Input {
                name: "a rendition removed",
                change: card_removed,
                expect: Expect::Hidden {
                    gone: |_| vec![q("card")],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "media.renditions"),
        setup: None,
    },
    Surface {
        name: "item page with a picture",
        calls: &[],
        // The addresses and sizes of the picture in every rendition.
        read: |env| {
            Box::pin(async move {
                let id = env.pictured.get().expect("made by the setup");
                env.shown(&format!("/content/{id}"), "").await
            })
        },
        inputs: &[
            Input {
                name: "a rendition added",
                change: card_added,
                expect: Expect::Added {
                    new: |round| format!("\"card\":[{0},{0}]", 100 + round),
                },
            },
            Input {
                name: "a rendition changed",
                change: card_changed,
                expect: Expect::Changed {
                    new: |round| format!("\"card\":[{0},{0}]", 100 + round),
                    old: |round| format!("\"card\":[{0},{0}]", 99 + round),
                },
            },
            Input {
                name: "a rendition changed by a configuration import",
                change: card_imported,
                expect: Expect::Changed {
                    new: |round| format!("\"card\":[{0},{0}]", 100 + round),
                    old: |round| format!("\"card\":[{0},{0}]", 99 + round),
                },
            },
            Input {
                name: "a rendition removed",
                change: card_removed,
                expect: Expect::Hidden {
                    gone: |_| vec!["/files/renditions/card/".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Entity),
        setup: Some(|env, _| Box::pin(env.with_pictured())),
    },
    Surface {
        name: "search settings",
        calls: &[("search.rs", "\"search.settings\"")],
        read: |env| {
            Box::pin(async move { debug(corlith_kernel::search::settings(env.one()).await) })
        },
        inputs: &[Input {
            name: "the search settings saved",
            change: |env, _| Box::pin(search_page_size(env.two(), 11)),
            expect: Expect::Changed {
                new: |_| "page_size: 11".to_owned(),
                old: |_| "page_size: 10".to_owned(),
            },
        }],
        cached: Cached::In("kernel", "search.settings"),
        setup: None,
    },
    Surface {
        name: "stage sets",
        calls: &[("stages/mod.rs", "\"stage_sets\"")],
        read: |env| Box::pin(async move { debug(env.one().stages.sets().await) }),
        inputs: &[
            Input {
                name: "a stage set saved",
                change: |env, round| {
                    Box::pin(stage_set(env.two(), format!("Editorial {round}"), false))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Editorial {round}")),
                    old: |_| q("Editorial"),
                },
            },
            Input {
                name: "a stage set deleted",
                change: |env, _| {
                    Box::pin(async move {
                        corlith_kernel::stages::config::delete(
                            env.two(),
                            &Actor::testing_operator(),
                            "editorial",
                        )
                        .await
                        .expect("deleted");
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Editorial {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "stage_sets"),
        setup: Some(|env, _| Box::pin(stage_set(env.one(), "Editorial".to_owned(), true))),
    },
    Surface {
        name: "text formats",
        calls: &[("text.rs", "FORMATS_KEY")],
        read: |env| {
            Box::pin(async move {
                let root = root_principal(env.one()).await;
                debug(env.one().text.choices(&root).await)
            })
        },
        inputs: &[Input {
            name: "a format saved",
            change: |env, round| {
                Box::pin(async move {
                    let mut format = corlith_text::TextFormat::basic().expect("built in");
                    format.label = format!("Basic {round}");
                    corlith_kernel::text::save_format(
                        env.two(),
                        &Actor::testing_operator(),
                        format,
                    )
                    .await
                    .expect("saved");
                })
            },
            expect: Expect::Changed {
                new: |round| q(&format!("Basic {round}")),
                old: |_| q("Basic HTML"),
            },
        }],
        cached: Cached::In("kernel", "text.formats"),
        setup: None,
    },
    Surface {
        name: "rendered text",
        calls: &[("text.rs", "&key"), ("text.rs", "try_render(text)")],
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
            Input {
                name: "the format narrowed",
                change: |env, _| Box::pin(narrow_basic(env.two(), &["strong"])),
                expect: Expect::Hidden {
                    gone: |_| vec!["<strong>".to_owned()],
                    status: None,
                },
            },
            Input {
                name: "the format narrowed again",
                change: |env, _| Box::pin(narrow_basic(env.two(), &["strong", "em"])),
                expect: Expect::Hidden {
                    gone: |_| vec!["<em>".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::TextMemory,
        setup: None,
    },
    Surface {
        name: "theme documents",
        calls: &[
            ("themes/mod.rs", "&format!(\"doc:{name}\")"),
            ("themes/mod.rs", "document(&settings_document(id))"),
            ("themes/mod.rs", "document(SITE_DOCUMENT)"),
        ],
        read: |env| {
            Box::pin(async move {
                let ctx = env.one();
                let banded = ctx
                    .themes
                    .settings(&name("harbour"))
                    .await
                    .expect("settings")
                    .options
                    .get(&name("banded_header"))
                    .cloned();
                format!(
                    "site theme: {} banded_header: {banded:?}",
                    debug(ctx.themes.site_theme().await)
                )
            })
        },
        inputs: &[
            Input {
                name: "the theme's settings saved",
                change: |env, _| Box::pin(banded_header(env.two(), true)),
                expect: Expect::Changed {
                    new: |_| "banded_header: Some(Bool(true))".to_owned(),
                    old: |_| "banded_header: Some(Bool(false))".to_owned(),
                },
            },
            Input {
                name: "the site's theme changed",
                change: |env, _| Box::pin(built_in_look(env.two())),
                expect: Expect::Hidden {
                    gone: |_| vec!["harbour".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "doc:"),
        setup: Some(|env, _| Box::pin(env.with_harbour())),
    },
    Surface {
        name: "the theme pages show",
        calls: &[
            ("themes/mod.rs", "&format!(\"logo:{id}\")"),
            ("themes/mod.rs", "public_picture(id)"),
        ],
        read: |env| Box::pin(env.shown("/", "/theme")),
        inputs: &[
            Input {
                name: "the theme's settings saved",
                change: |env, _| Box::pin(banded_header(env.two(), true)),
                expect: Expect::Added {
                    new: |_| "banded".to_owned(),
                },
            },
            // Thirty-second review: the logo's file can be removed again — erased by an
            // administrator, whatever names it — so the page follows it.
            Input {
                name: "the logo's file erased",
                change: |env, _| Box::pin(env.purge_logo()),
                expect: Expect::Hidden {
                    gone: |_| vec![format!("{}/", corlith_kernel::media::FILES_PATH)],
                    status: None,
                },
            },
            Input {
                name: "the site's theme changed",
                change: |env, _| Box::pin(built_in_look(env.two())),
                expect: Expect::Hidden {
                    gone: |_| vec!["banded".to_owned(), "/theme-tokens".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "logo:"),
        setup: Some(|env, _| {
            Box::pin(async move {
                env.with_harbour().await;
                env.with_logo().await;
            })
        }),
    },
    Surface {
        name: "the site's icon",
        calls: &[
            ("shared.rs", "public_picture(&icon.to_string())"),
            ("context.rs", "public_picture(&icon.to_string())"),
        ],
        read: |env| Box::pin(env.shown("/", "/site")),
        inputs: &[Input {
            name: "the icon's file erased",
            change: |env, _| Box::pin(env.purge_icon()),
            expect: Expect::Hidden {
                gone: |_| vec![format!("{}/", corlith_kernel::media::FILES_PATH)],
                status: None,
            },
        }],
        cached: Cached::In("kernel", "logo:"),
        setup: Some(|env, _| Box::pin(env.with_icon())),
    },
    // Asked for by an old name, so that the answer is the current sheet and access to the item
    // counts. The sheet of a preview (`design:draft:`) is made of nothing that changes: its
    // name is random and what is under it is never written again.
    Surface {
        name: "designs' sheets",
        calls: &[
            ("design/serve.rs", "&format!(\"design:{name}\")"),
            ("design/serve.rs", "compiled(design, &site.devices)"),
            ("design/serve.rs", "compiled(&design, &devices)"),
            ("design/serve.rs", "&format!(\"design:draft:{name}\")"),
            ("design/serve.rs", "&format!(\"design:draft:{name}\")"),
            ("design/serve.rs", "draft(name)"),
        ],
        read: |env| Box::pin(env.design_sheet()),
        inputs: &[
            Input {
                name: "the site's screen sizes saved",
                change: |env, round| Box::pin(phone_width(env.two(), 500 + round)),
                expect: Expect::Changed {
                    new: |round| format!("max-width:{}px", 500 + round),
                    old: |_| "max-width:767px".to_owned(),
                },
            },
            Input {
                name: "the item unpublished",
                change: |env, _| Box::pin(env.unpublish_designed()),
                expect: Expect::Hidden {
                    gone: |_| vec!["max-width".to_owned()],
                    status: Some("404"),
                },
            },
        ],
        cached: Cached::In("kernel", "design:"),
        setup: Some(|env, _| Box::pin(env.with_designed())),
    },
    Surface {
        name: "paths documents",
        calls: &[
            ("paths/mod.rs", "&format!(\"doc:{name}\")"),
            (
                "paths/mod.rs",
                "document(&pattern_document(entity_type, subtype))",
            ),
            ("paths/mod.rs", "document(SETTINGS_DOCUMENT)"),
        ],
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
            Input {
                name: "the paths settings saved",
                change: |env, round| {
                    Box::pin(async move {
                        let ctx = env.two();
                        let mut settings = ctx.paths.settings().await.expect("settings");
                        settings.robots = format!("User-agent: *\nDisallow: /private-{round}\n");
                        paths::save_settings(ctx, &Actor::testing_operator(), settings)
                            .await
                            .expect("saved");
                    })
                },
                expect: Expect::Added {
                    new: |round| format!("/private-{round}"),
                },
            },
            Input {
                name: "a pattern saved",
                change: |env, round| {
                    Box::pin(async move {
                        paths::save_pattern(
                            env.two(),
                            &Actor::testing_operator(),
                            "content",
                            "article",
                            &format!("articles-{round}/{{title}}"),
                            "",
                            "",
                        )
                        .await
                        .expect("pattern");
                    })
                },
                expect: Expect::Changed {
                    new: |round| format!("articles-{round}/{{title}}"),
                    old: |_| q("{title}"),
                },
            },
        ],
        cached: Cached::In("paths", "doc:"),
        setup: None,
    },
    Surface {
        name: "menus",
        calls: &[("paths/mod.rs", "\"menus\"")],
        read: |env| Box::pin(async move { debug(env.one().paths.menus().await) }),
        inputs: &[
            Input {
                name: "a menu saved",
                change: |env, round| {
                    Box::pin(main_menu(env.two(), env.item, format!("Notes {round}")))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "a menu changed by a configuration import",
                change: |env, round| {
                    Box::pin(async move {
                        let ctx = env.two();
                        let mut menu = ctx
                            .config
                            .get("menu.main")
                            .await
                            .expect("read")
                            .expect("a menu");
                        menu["links"][0]["title"] = json!(format!("Imported {round}"));
                        import(ctx, &[("menu.main", menu)]).await;
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Imported {round}")),
                    old: |round| q(&format!("Notes {}", round - 1)),
                },
            },
        ],
        cached: Cached::In("paths", "menus"),
        setup: None,
    },
    Surface {
        name: "path lookups",
        // Read first, then computed (`PathService::found`).
        calls: &[
            ("paths/mod.rs", "key"),
            ("paths/mod.rs", "key"),
            (
                "paths/mod.rs",
                "found(&format!(\"{LOOKUP}:alias:{code}:{path}\"))",
            ),
            ("paths/mod.rs", "found(&format!(\"{LOOKUP}:alias:{path}\"))"),
            (
                "paths/mod.rs",
                "found(&format!(\"{LOOKUP}:redirect:{code}:{source}\"))",
            ),
            (
                "paths/mod.rs",
                "found(&format!(\"{LOOKUP}:redirect:{source}\"))",
            ),
        ],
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
            Input {
                name: "a redirect changed",
                change: |env, round| {
                    Box::pin(async move {
                        paths::save_redirect(
                            env.two(),
                            &Actor::testing_operator(),
                            Some(env.redirect),
                            "/old-notes",
                            &format!("/elsewhere-{round}"),
                            301,
                        )
                        .await
                        .expect("redirect");
                    })
                },
                expect: Expect::Added {
                    new: |round| q(&format!("/elsewhere-{round}")),
                },
            },
            Input {
                name: "a redirect deleted",
                change: |env, _| {
                    Box::pin(async move {
                        paths::delete_redirect(env.two(), &Actor::testing_operator(), env.redirect)
                            .await
                            .expect("deleted");
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("/elsewhere-{}", round - 1)), q("/old-notes")],
                    status: None,
                },
            },
            Input {
                name: "an alias changed",
                change: |env, round| {
                    Box::pin(async move {
                        paths::set_alias(
                            env.two(),
                            &Actor::testing_operator(),
                            env.alias().await,
                            &format!("/notes-{round}"),
                        )
                        .await
                        .expect("alias");
                    })
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("/notes")],
                    status: None,
                },
            },
        ],
        cached: Cached::In("paths", "s1:"),
        setup: None,
    },
    Surface {
        name: "evicted addresses",
        calls: &[],
        read: |env| Box::pin(async move { debug(env.one().paths.redirect_at("/notes").await) }),
        inputs: &[Input {
            name: "the alias moved again, the cap evicting the oldest address",
            change: |env, _| {
                Box::pin(async move {
                    paths::set_alias(
                        env.two(),
                        &Actor::testing_operator(),
                        env.alias().await,
                        "/notes-again",
                    )
                    .await
                    .expect("alias");
                })
            },
            expect: Expect::Hidden {
                gone: |_| vec![q("/notes")],
                status: None,
            },
        }],
        cached: Cached::In("paths", "s1:redirect:"),
        setup: Some(|env, _| {
            Box::pin(async move {
                // One old address kept per item: the next move evicts `/notes`.
                let ctx = env.one();
                let mut settings = ctx.paths.settings().await.expect("settings");
                settings.redirects_per_item = 1;
                paths::save_settings(ctx, &Actor::testing_operator(), settings)
                    .await
                    .expect("saved");
                paths::set_alias(
                    ctx,
                    &Actor::testing_operator(),
                    env.alias().await,
                    "/notes-moved",
                )
                .await
                .expect("alias");
            })
        }),
    },
    Surface {
        name: "alias records",
        calls: &[
            (
                "paths/mod.rs",
                "&format!(\"{LOOKUP}:record:{entity_type}:{id}:{code}\")",
            ),
            ("paths/mod.rs", "alias_record(entity_type, id, NO_LANGUAGE)"),
            ("paths/mod.rs", "alias_record(entity_type, id, code)"),
            (
                "language/translation.rs",
                "alias_record(entity_type, id, code)",
            ),
            (
                "language/translation.rs",
                "alias_record(entity_type, id, none)",
            ),
        ],
        read: |env| {
            Box::pin(async move { debug(env.one().paths.alias_of("content", env.item).await) })
        },
        inputs: &[
            Input {
                name: "an alias set",
                change: |env, round| {
                    Box::pin(async move {
                        paths::set_alias(
                            env.two(),
                            &Actor::testing_operator(),
                            env.alias().await,
                            &format!("/notes-set-{round}"),
                        )
                        .await
                        .expect("alias");
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("/notes-set-{round}")),
                    old: |_| q("/notes"),
                },
            },
            Input {
                name: "an alias deleted",
                change: |env, _| {
                    Box::pin(async move {
                        paths::delete_alias(
                            env.two(),
                            &Actor::testing_operator(),
                            env.alias().await,
                        )
                        .await
                        .expect("deleted");
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("/notes-set-{}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::In("paths", "s1:record:"),
        setup: None,
    },
    Surface {
        name: "package cards",
        calls: &[
            ("plugin_admin.rs", "&key"),
            (
                "crates/corlith-admin/src/plugin_parts.rs",
                "draw_card(&ctx, &id, &name, &language.code)",
            ),
        ],
        read: |env| {
            Box::pin(async move {
                let (ctx, root) = (env.one(), root_principal(env.one()).await);
                let id = name("scribe");
                debug(
                    corlith_kernel::plugin_admin::draw_card(ctx, &root, &id, "scores", "en").await,
                )
            })
        },
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the work done on a schedule, with nothing to do",
                change: |env, _| Box::pin(env.nothing_due()),
                expect: Expect::Kept,
            },
            Input {
                name: "a setting of the package saved",
                change: |env, round| Box::pin(scribe_unit(env.two(), format!("units {round}"))),
                expect: Expect::Changed {
                    new: |round| format!("units {round}"),
                    old: |_| "points".to_owned(),
                },
            },
        ],
        cached: Cached::In("kernel", "plugin_card:scribe:"),
        setup: Some(|env, _| Box::pin(env.with_scribe())),
    },
    Surface {
        name: "item metadata",
        calls: &[
            ("paths/mod.rs", "&format!(\"meta:{id}\")"),
            ("paths/layout.rs", "item_meta(id)"),
            ("crates/corlith-admin/src/content_paths.rs", "item_meta(id)"),
            ("plugin_meta.rs", "item_meta(item)"),
            ("plugin_meta.rs", "item_meta(item)"),
        ],
        read: |env| Box::pin(async move { debug(env.one().paths.item_meta(env.item).await) }),
        inputs: &[Input {
            name: "the item's metadata saved",
            change: |env, round| {
                Box::pin(env.edit_on_two(json!({
                    "meta": { "title": format!("Meta {round}"), "description": "", "noindex": true }
                })))
            },
            expect: Expect::Added {
                new: |round| q(&format!("Meta {round}")),
            },
        }],
        cached: Cached::In("paths", "meta:"),
        setup: None,
    },
    Surface {
        name: "anonymous menus",
        calls: &[
            (
                "paths/layout.rs",
                "&format!(\"menus:anonymous:e{epoch}:{}\", language_now(ctx).await?.0)",
            ),
            ("paths/layout.rs", "resolved_menus(ctx)"),
            ("themes/placements.rs", "resolved_menus(ctx)"),
            ("api/handlers.rs", "resolved_menus(call.ctx())"),
        ],
        read: |env| Box::pin(env.shown("/", "/layout/menus")),
        inputs: &[
            Input {
                name: "a menu saved",
                change: |env, round| {
                    Box::pin(main_menu(env.two(), env.item, format!("Notes {round}")))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "the linked item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "anonymous menus in French",
        calls: &[],
        read: |env| Box::pin(env.shown("/fr/", "/layout/menus")),
        inputs: &[
            Input {
                name: "the menu's French link title saved",
                change: |env, round| {
                    Box::pin(link_title_in_french(env.two(), format!("Notes FR {round}")))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes FR {round}")),
                    old: |_| q("Notes FR"),
                },
            },
            Input {
                name: "the linked item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes FR {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Home, "fr"),
        setup: Some(|env, _| Box::pin(link_title_in_french(env.one(), "Notes FR".to_owned()))),
    },
    Surface {
        name: "anonymous layouts",
        calls: &[
            (
                "paths/layout.rs",
                "&format!(\"layout:anonymous:e{epoch}:{code}:{name}\")",
            ),
            (
                "paths/layout.rs",
                "layout_without_zones(ctx, principal, page)",
            ),
        ],
        read: |env| Box::pin(env.shown("/", "/layout/meta")),
        inputs: &[Input {
            name: "the site's name saved",
            change: |env, round| Box::pin(site_name(env.two(), format!("Layout {round}"))),
            expect: Expect::Changed {
                new: |round| format!("Layout {round}"),
                old: |_| "Harness".to_owned(),
            },
        }],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "sitemap",
        calls: &[
            ("paths/resolve.rs", "&format!(\"sitemap:e{epoch}:{name}\")"),
            (
                "paths/resolve.rs",
                "cached_sitemap(&ctx, &format!(\"{code}:{number}\"))",
            ),
            (
                "paths/resolve.rs",
                "cached_sitemap(ctx, &format!(\"total:{entity_type}:{code}\"))",
            ),
            (
                "paths/resolve.rs",
                "cached_sitemap(ctx, &format!(\"total:packages:{code}\"))",
            ),
        ],
        read: |env| {
            Box::pin(async move {
                let mut visitor = env.visitor.lock().await;
                let response = visitor.get("/sitemap/1.xml").await;
                format!("{} {}", response.status, response.text())
            })
        },
        inputs: &[
            Input {
                name: "an item published",
                change: |env, round| Box::pin(published(env, "Mapped", round)),
                expect: Expect::Added {
                    new: |round| format!("/mapped-{round}<"),
                },
            },
            Input {
                name: "an item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |_| vec!["/notes<".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("paths", "sitemap:e"),
        setup: None,
    },
    Surface {
        name: "address sources",
        calls: &[
            ("paths/sources.rs", "&key"),
            (
                "paths/sources.rs",
                "sources_public(ctx, entity_type, item, language, sources)",
            ),
        ],
        read: |env| {
            Box::pin(async move {
                let mut visitor = env.visitor.lock().await;
                let response = visitor.inertia_get("/topics/languages/rust").await;
                format!("{} {}", response.status, response.text())
            })
        },
        inputs: &[
            Input {
                name: "the named parent unpublished",
                change: |env, _| Box::pin(set_published(env.two(), env.parent, false)),
                expect: Expect::Hidden {
                    gone: |_| vec![q("Rust")],
                    status: Some("404"),
                },
            },
            Input {
                name: "the named parent published again, its child's address made again",
                change: |env, _| {
                    Box::pin(async move {
                        set_published(env.two(), env.parent, true).await;
                        env.child_at("/topics/languages/rust").await;
                    })
                },
                expect: Expect::Added { new: |_| q("Rust") },
            },
        ],
        cached: Cached::In("paths", "sources:e"),
        setup: None,
    },
    Surface {
        name: "pieces",
        calls: &[
            ("themes/placements.rs", "&key"),
            ("themes/placements.rs", "document(PLACEMENTS_DOCUMENT)"),
            ("shared.rs", "pieces(&self.ctx, &principal, &page)"),
            ("themes/placements.rs", "pieces(ctx, principal, &context)"),
        ],
        read: |env| Box::pin(env.shown("/", "/layout/zones")),
        inputs: &[
            Input {
                name: "the placements saved",
                change: |env, round| Box::pin(placements(env.two(), format!("Hello {round}"), &[])),
                expect: Expect::Changed {
                    new: |round| q(&format!("Hello {round}")),
                    old: |_| q("Hello"),
                },
            },
            Input {
                name: "an item of a listing piece unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |_| vec![q("Notes")],
                    status: None,
                },
            },
            Input {
                name: "a piece's role condition narrowed",
                change: |env, _| {
                    Box::pin(placements(
                        env.two(),
                        "Hello 1".to_owned(),
                        &["authenticated"],
                    ))
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("Hello 1")],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "a plugin's pieces",
        calls: &[
            ("plugin_public/pieces.rs", "&key"),
            (
                "plugin_public/pieces.rs",
                "drawn(ctx, principal, page, placed)",
            ),
        ],
        read: |env| Box::pin(env.shown("/", "/layout/zones")),
        inputs: &[
            Input {
                name: "what the plugin stores",
                change: |env, round| Box::pin(env.fairs_news(format!("Sold out {round}"))),
                expect: Expect::Changed {
                    new: |round| q(&format!("Sold out {round}")),
                    old: |_| q("No news."),
                },
            },
            Input {
                name: "a record of the plugin",
                change: |env, round| Box::pin(env.fairs_news(format!("sold: Seats {round}"))),
                expect: Expect::Added {
                    new: |round| q(&format!("Seats {round}")),
                },
            },
            Input {
                name: "the piece taken away",
                change: |env, _| Box::pin(placements(env.two(), "Hello".to_owned(), &[])),
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Seats {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "piece:e"),
        setup: Some(|env, _| Box::pin(env.with_fairs())),
    },
    Surface {
        name: "what plugins say about a page",
        calls: &[
            (
                "plugin_public/head.rs",
                "&format!(\"head:e{epoch}:{digest}\")",
            ),
            ("plugin_public/head.rs", "heads(ctx, page, path, layout)"),
        ],
        read: |env| Box::pin(env.shown("/", "/layout/meta")),
        inputs: &[Input {
            name: "what the plugin stores",
            change: |env, round| Box::pin(env.fairs_news(format!("Sold out {round}"))),
            expect: Expect::Added {
                new: |round| format!("Sold out {round}"),
            },
        }],
        cached: Cached::In("kernel", "head:e"),
        setup: Some(|env, _| Box::pin(env.with_fairs())),
    },
    Surface {
        name: "home page",
        calls: &[("crates/corlith-admin/src/site.rs", "render(&request)")],
        read: |env| Box::pin(env.shown("/", "/items")),
        inputs: &[
            Input {
                name: "an item published",
                change: |env, round| Box::pin(published(env, "Front", round)),
                expect: Expect::Added {
                    new: |round| q(&format!("Front {round}")),
                },
            },
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "an item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes, revised {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "an item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes, revised {}", round - 1))],
                    status: None,
                },
            },
            Input {
                name: "the anonymous view revoked",
                change: revoke_anonymous_views,
                expect: Expect::Hidden {
                    gone: |_| vec![q("Front 1")],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "home page in French",
        calls: &[],
        read: |env| Box::pin(env.shown("/fr/", "/items")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the French translation retitled",
                change: |env, round| Box::pin(env.french_retitled(round)),
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes FR {round}")),
                    old: |_| q("Notes en français"),
                },
            },
            Input {
                name: "the French translation unpublished",
                change: |env, _| Box::pin(env.french_unpublished()),
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes FR {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Home, "fr"),
        setup: None,
    },
    Surface {
        name: "home page choice",
        calls: &[],
        read: |env| Box::pin(env.shown("/", "/entity")),
        inputs: &[
            Input {
                name: "an item chosen as the home page",
                change: |env, _| Box::pin(home_is(env.two(), format!("item:{}", env.item))),
                expect: Expect::Added {
                    new: |_| q("Notes"),
                },
            },
            Input {
                name: "the list chosen again",
                change: |env, _| Box::pin(home_is(env.two(), String::new())),
                expect: Expect::Hidden {
                    gone: |_| vec![q("Notes")],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "home page showing an item",
        calls: &[],
        read: |env| Box::pin(env.shown("/", "/entity")),
        inputs: &[
            Input {
                name: "the item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes, revised {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "the item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes, revised {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: Some(|env, _| Box::pin(home_is(env.one(), format!("item:{}", env.item)))),
    },
    Surface {
        name: "home page showing a listing",
        calls: &[],
        read: |env| Box::pin(env.shown("/", "/results")),
        inputs: &[
            Input {
                name: "the item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes, revised {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "the item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes, revised {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Home),
        setup: Some(|env, _| {
            Box::pin(async move {
                save_news(env.one(), "News".to_owned(), 50).await;
                home_is(env.one(), "listing:news".to_owned()).await;
            })
        }),
    },
    Surface {
        name: "item page",
        calls: &[("crates/corlith-admin/src/site.rs", "render(&request)")],
        read: |env| Box::pin(env.shown_item("")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes, revised {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "the bylines turned off",
                change: |env, _| Box::pin(card_settings(env.two(), false, Audience::Public)),
                // The rule itself — no owner at all — not only the name's absence: a fallback
                // to the account's username would pass the latter (thirtieth review W4(d)); and
                // on the main item's own object, not anywhere on the page (thirty-first review).
                expect: Expect::Cleared {
                    gone: |_| vec![q("Ada Lovelace")],
                    pointer: "/entity/owner",
                },
            },
            Input {
                name: "the item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |_| vec![q("Notes, revised 2")],
                    status: Some("404"),
                },
            },
        ],
        cached: Cached::Page(CachedPage::Entity),
        setup: None,
    },
    Surface {
        name: "item page access",
        calls: &[],
        read: |env| Box::pin(env.shown_item("")),
        inputs: &[Input {
            name: "the anonymous view revoked",
            change: revoke_anonymous_views,
            expect: Expect::Hidden {
                gone: |_| vec![q("Notes"), q("Ada Lovelace")],
                status: Some("404"),
            },
        }],
        cached: Cached::Page(CachedPage::Entity),
        setup: None,
    },
    Surface {
        name: "item page of a referencing item",
        calls: &[],
        read: |env| {
            Box::pin(async move {
                let brief = env.brief().await;
                env.shown(&format!("/content/{brief}"), "").await
            })
        },
        inputs: &[
            Input {
                name: "the referenced item retitled",
                change: |env, round| {
                    Box::pin(async move {
                        let annex = env.annex().await;
                        retitle_as(env.two(), annex, format!("Annex {round}")).await;
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Annex {round}")),
                    old: |_| q("Annex"),
                },
            },
            Input {
                name: "the referenced item unpublished",
                change: |env, _| {
                    Box::pin(async move {
                        let annex = env.annex().await;
                        set_published(env.two(), annex, false).await;
                    })
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("Annex 1")],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Entity),
        setup: Some(|env, _| Box::pin(env.with_brief())),
    },
    Surface {
        name: "item page in French",
        calls: &[],
        read: |env| Box::pin(env.shown_item("/fr")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the French translation retitled",
                change: |env, round| Box::pin(env.french_retitled(round)),
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes FR {round}")),
                    old: |_| q("Notes en français"),
                },
            },
            Input {
                name: "the French translation unpublished",
                change: |env, _| Box::pin(env.french_unpublished()),
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes FR {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Entity, "fr"),
        setup: None,
    },
    Surface {
        name: "term page",
        calls: &[("crates/corlith-admin/src/terms.rs", "render(&request)")],
        read: |env| Box::pin(env.shown("/topics/languages", "/term")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the term retitled",
                change: |env, round| {
                    Box::pin(retitle_as(
                        env.two(),
                        env.parent,
                        format!("Languages {round}"),
                    ))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Languages {round}")),
                    old: |_| q("Languages"),
                },
            },
            Input {
                name: "the term unpublished",
                change: |env, _| Box::pin(set_published(env.two(), env.parent, false)),
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Languages {}", round - 1))],
                    status: Some("404"),
                },
            },
        ],
        cached: Cached::Page(CachedPage::Term),
        setup: None,
    },
    Surface {
        name: "term page in French",
        calls: &[],
        read: |env| {
            Box::pin(async move {
                env.shown(&format!("/fr/term/{}", env.parent), "/term")
                    .await
            })
        },
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the term's French translation retitled",
                change: |env, round| {
                    Box::pin(async move {
                        let french = env.french_term().await;
                        retitle_as(env.two(), french, format!("Langages {round}")).await;
                    })
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Langages {round}")),
                    old: |_| q("Langages"),
                },
            },
            Input {
                name: "the term's French translation unpublished",
                change: |env, _| {
                    Box::pin(async move {
                        let french = env.french_term().await;
                        set_published(env.two(), french, false).await;
                    })
                },
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Langages {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Term, "fr"),
        setup: None,
    },
    Surface {
        name: "listing page",
        calls: &[("crates/corlith-admin/src/listings.rs", "render(&request)")],
        read: |env| {
            Box::pin(async move {
                format!(
                    "{} {}",
                    env.shown("/news", "/results").await,
                    env.shown("/news", "/layout/meta").await
                )
            })
        },
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "an item published",
                change: |env, round| Box::pin(published(env, "Listed", round)),
                expect: Expect::Added {
                    new: |round| q(&format!("Listed {round}")),
                },
            },
            Input {
                name: "an item retitled",
                change: retitle,
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes, revised {round}")),
                    old: |_| q("Notes"),
                },
            },
            Input {
                name: "an item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes, revised {}", round - 1))],
                    status: None,
                },
            },
            Input {
                name: "the listing saved",
                change: |env, round| Box::pin(save_news(env.two(), format!("News {round}"), 5)),
                expect: Expect::Changed {
                    new: |round| q(&format!("News {round}")),
                    old: |_| q("News"),
                },
            },
        ],
        cached: Cached::Page(CachedPage::Listing),
        setup: None,
    },
    Surface {
        name: "listing page in French",
        calls: &[],
        read: |env| Box::pin(env.shown("/fr/news", "/results")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the French translation retitled",
                change: |env, round| Box::pin(env.french_retitled(round)),
                expect: Expect::Changed {
                    new: |round| q(&format!("Notes FR {round}")),
                    old: |_| q("Notes en français"),
                },
            },
            Input {
                name: "the French translation unpublished",
                change: |env, _| Box::pin(env.french_unpublished()),
                expect: Expect::Hidden {
                    gone: |round| vec![q(&format!("Notes FR {}", round - 1))],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Listing, "fr"),
        setup: None,
    },
    Surface {
        name: "search page",
        calls: &[("crates/corlith-admin/src/search.rs", "render(&request)")],
        read: |env| Box::pin(env.shown("/search?q=notes", "/found")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the search settings saved",
                change: |env, _| Box::pin(search_page_size(env.two(), 11)),
                expect: Expect::Changed {
                    new: |_| "\"page_size\":11".to_owned(),
                    old: |_| "\"page_size\":10".to_owned(),
                },
            },
            Input {
                name: "the item retitled, found by its new words once the index job ran",
                change: |env, round| {
                    Box::pin(async move {
                        retitle(env, round).await;
                        env.indexed_on_two(&format!("Notes, revised {round}")).await;
                    })
                },
                expect: Expect::Added {
                    new: |round| format!("revised {round}"),
                },
            },
            Input {
                name: "the item unpublished",
                change: unpublish,
                expect: Expect::Hidden {
                    gone: |round| vec![format!("revised {}", round - 1)],
                    status: None,
                },
            },
        ],
        cached: Cached::Page(CachedPage::Search),
        setup: Some(|env, _| Box::pin(env.searchable("/search?q=notes", "Notes"))),
    },
    Surface {
        name: "search page in French",
        calls: &[],
        read: |env| Box::pin(env.shown("/fr/search?q=notes", "/found")),
        inputs: &[Input {
            name: "the French translation unpublished",
            change: |env, _| Box::pin(env.french_unpublished()),
            expect: Expect::Hidden {
                gone: |_| vec!["français".to_owned()],
                status: None,
            },
        }],
        cached: Cached::PageIn(CachedPage::Search, "fr"),
        setup: Some(|env, _| Box::pin(env.searchable("/fr/search?q=notes", "français"))),
    },
    Surface {
        name: "card page",
        calls: &[("crates/corlith-admin/src/cards.rs", "render(&request)")],
        read: |env| Box::pin(async move { env.shown(&cards::page_path(env.card), "").await }),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the card retitled",
                change: |env, round| {
                    Box::pin(recard(env.two(), &env.ada, true, format!("Ada {round}")))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Ada {round}")),
                    old: |_| q("Ada Lovelace"),
                },
            },
            Input {
                name: "a field made private",
                change: |env, _| Box::pin(card_settings(env.two(), true, Audience::Own)),
                expect: Expect::Hidden {
                    gone: |_| vec!["Writes compilers.".to_owned()],
                    status: None,
                },
            },
            Input {
                name: "the card turned off",
                change: |env, _| {
                    Box::pin(recard(
                        env.two(),
                        &env.ada,
                        false,
                        "Ada Lovelace".to_owned(),
                    ))
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("Ada 2")],
                    status: Some("404"),
                },
            },
            Input {
                name: "the card turned on",
                change: |env, _| {
                    Box::pin(recard(env.two(), &env.ada, true, "Ada Lovelace".to_owned()))
                },
                expect: Expect::Added {
                    new: |_| q("Ada Lovelace"),
                },
            },
            Input {
                name: "the account blocked",
                change: |env, _| {
                    Box::pin(async move {
                        governance::set_user_status(
                            env.two(),
                            &Actor::testing_operator(),
                            env.ada.id,
                            UserStatus::Blocked,
                        )
                        .await
                        .expect("blocked");
                    })
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("Ada Lovelace")],
                    status: Some("404"),
                },
            },
        ],
        cached: Cached::Page(CachedPage::Card),
        setup: None,
    },
    Surface {
        name: "card page of a deleted account",
        calls: &[],
        read: |env| {
            Box::pin(async move {
                let grace = env.grace().await;
                env.shown(&cards::page_path(grace.1), "").await
            })
        },
        inputs: &[Input {
            name: "the account deleted",
            change: |env, _| {
                Box::pin(async move {
                    let grace = env.grace().await;
                    governance::delete_user(env.two(), &Actor::testing_operator(), grace.0)
                        .await
                        .expect("deleted");
                })
            },
            expect: Expect::Hidden {
                gone: |_| vec![q("Grace Hopper"), "Wrote the first compiler.".to_owned()],
                status: Some("404"),
            },
        }],
        cached: Cached::Page(CachedPage::Card),
        setup: Some(|env, _| Box::pin(env.with_grace())),
    },
    Surface {
        name: "card page in French",
        calls: &[],
        read: |env| {
            Box::pin(async move {
                env.shown(&format!("/fr{}", cards::page_path(env.card)), "")
                    .await
            })
        },
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the card's French translation retitled",
                change: |env, round| {
                    Box::pin(card_in_french(
                        env.two(),
                        &env.ada,
                        format!("Ada FR {round}"),
                    ))
                },
                expect: Expect::Changed {
                    new: |round| q(&format!("Ada FR {round}")),
                    old: |_| q("Ada en français"),
                },
            },
            Input {
                name: "a field made private",
                change: |env, _| Box::pin(card_settings(env.two(), true, Audience::Own)),
                expect: Expect::Hidden {
                    gone: |_| vec!["Writes compilers.".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::PageIn(CachedPage::Card, "fr"),
        setup: Some(|env, _| {
            Box::pin(card_in_french(
                env.one(),
                &env.ada,
                "Ada en français".to_owned(),
            ))
        }),
    },
    Surface {
        name: "item page through its presentation",
        calls: &[],
        // What the page sends of the item: its values, its tree and its rendered text (the
        // zones' pieces show other items, through their own presentations).
        read: |env| {
            Box::pin(async move {
                let path = format!("/content/{}", env.item);
                format!(
                    "{} {} {}",
                    env.shown(&path, "/entity").await,
                    env.shown(&path, "/display").await,
                    env.shown(&path, "/markup").await
                )
            })
        },
        inputs: &[Input {
            name: "a field hidden in the full presentation",
            change: body_hidden_in_full,
            expect: Expect::Hidden {
                gone: |_| vec!["Body text".to_owned()],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Entity),
        setup: None,
    },
    Surface {
        name: "summaries on the home page",
        calls: &[],
        read: |env| Box::pin(env.shown("/", "")),
        inputs: &[Input {
            name: "a field hidden in the summary",
            change: body_hidden_in_summary,
            expect: Expect::Hidden {
                gone: |_| vec!["Body text".to_owned()],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Home),
        setup: None,
    },
    Surface {
        name: "summaries on a listing page",
        calls: &[],
        read: |env| Box::pin(env.shown("/news", "")),
        inputs: &[Input {
            name: "a field hidden in the summary",
            change: body_hidden_in_summary,
            expect: Expect::Hidden {
                gone: |_| vec!["Body text".to_owned()],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Listing),
        setup: None,
    },
    Surface {
        name: "summaries on a term page",
        calls: &[],
        read: |env| Box::pin(env.shown("/topics/languages", "")),
        inputs: &[Input {
            name: "a field hidden in the summary",
            change: |env, _| {
                Box::pin(hidden_in_presentation(
                    env.two(),
                    "tagged",
                    "summary",
                    "body",
                ))
            },
            expect: Expect::Hidden {
                gone: |_| vec!["Tagged body".to_owned()],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Term),
        setup: Some(|env, _| Box::pin(with_tagged(env))),
    },
    Surface {
        name: "item page on its schedules",
        calls: &[],
        read: |env| Box::pin(env.shown_item("")),
        inputs: &[
            Input {
                name: "a scheduled unpublish reached its time",
                change: |env, _| {
                    Box::pin(schedule_reached(
                        env,
                        corlith_kernel::editorial::schedule::Action::Unpublish,
                    ))
                },
                expect: Expect::Hidden {
                    gone: |_| vec![q("Notes")],
                    status: Some("404"),
                },
            },
            Input {
                name: "a scheduled publish reached its time (an embargo ended)",
                change: |env, _| {
                    Box::pin(schedule_reached(
                        env,
                        corlith_kernel::editorial::schedule::Action::Publish,
                    ))
                },
                expect: Expect::Added {
                    new: |_| q("Notes"),
                },
            },
        ],
        cached: Cached::Page(CachedPage::Entity),
        setup: None,
    },
    Surface {
        name: "listing page access",
        calls: &[],
        read: |env| Box::pin(env.shown("/news", "/results")),
        inputs: &[Input {
            name: "the anonymous view revoked",
            change: revoke_anonymous_views,
            expect: Expect::Hidden {
                gone: |_| vec![q("Notes")],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Listing),
        setup: None,
    },
    Surface {
        name: "term page access",
        calls: &[],
        read: |env| Box::pin(env.shown("/topics/languages", "/term")),
        inputs: &[Input {
            name: "the anonymous view revoked",
            change: revoke_anonymous_views,
            expect: Expect::Hidden {
                gone: |_| vec![q("Languages")],
                status: Some("404"),
            },
        }],
        cached: Cached::Page(CachedPage::Term),
        setup: None,
    },
    Surface {
        name: "search page access",
        calls: &[],
        read: |env| Box::pin(env.shown("/search?q=notes", "/found")),
        inputs: &[Input {
            name: "the anonymous view revoked",
            change: revoke_anonymous_views,
            expect: Expect::Hidden {
                gone: |_| vec![q("Notes")],
                status: None,
            },
        }],
        cached: Cached::Page(CachedPage::Search),
        setup: Some(|env, _| Box::pin(env.searchable("/search?q=notes", "Notes"))),
    },
    Surface {
        name: "sitemap access",
        calls: &[],
        read: |env| Box::pin(env.document("/sitemap/1.xml")),
        inputs: &[Input {
            name: "the anonymous view revoked",
            change: revoke_anonymous_views,
            expect: Expect::Hidden {
                gone: |_| vec!["/notes<".to_owned()],
                status: None,
            },
        }],
        cached: Cached::In("paths", "sitemap:e"),
        setup: None,
    },
    Surface {
        name: "sitemap of an item's address and indexing",
        calls: &[],
        read: |env| Box::pin(env.document("/sitemap/1.xml")),
        inputs: &[
            Input {
                name: "the item's alias changed",
                change: |env, round| {
                    Box::pin(async move {
                        paths::set_alias(
                            env.two(),
                            &Actor::testing_operator(),
                            env.alias().await,
                            &format!("/notes-moved-{round}"),
                        )
                        .await
                        .expect("alias");
                    })
                },
                expect: Expect::Changed {
                    new: |round| format!("/notes-moved-{round}<"),
                    old: |_| "/notes<".to_owned(),
                },
            },
            Input {
                name: "the item marked not to be indexed",
                change: |env, _| {
                    Box::pin(env.edit_on_two(json!({
                        "meta": { "title": "", "description": "", "noindex": true }
                    })))
                },
                expect: Expect::Hidden {
                    gone: |_| vec!["/notes-moved-1<".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("paths", "sitemap:e"),
        setup: None,
    },
    Surface {
        name: "sitemap in French",
        calls: &[],
        read: |env| Box::pin(env.document("/fr/sitemap/1.xml")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the French translation unpublished",
                change: |env, _| Box::pin(env.french_unpublished()),
                expect: Expect::Hidden {
                    gone: |_| vec!["/fr/notes-en-francais<".to_owned()],
                    status: None,
                },
            },
        ],
        cached: Cached::In("paths", "sitemap:e"),
        setup: None,
    },
    Surface {
        name: "listing feeds in French",
        calls: &[],
        read: |env| Box::pin(env.document("/fr/news/feed")),
        inputs: &[
            Input {
                name: "an unrelated change (an unpublished card saved)",
                change: |env, _| Box::pin(env.unrelated_change()),
                expect: Expect::Kept,
            },
            Input {
                name: "the French translation retitled",
                change: |env, round| Box::pin(env.french_retitled(round)),
                expect: Expect::Changed {
                    new: |round| format!(">Notes FR {round}<"),
                    old: |_| ">Notes en français<".to_owned(),
                },
            },
            Input {
                name: "the French translation unpublished",
                change: |env, _| Box::pin(env.french_unpublished()),
                expect: Expect::Hidden {
                    gone: |round| vec![format!(">Notes FR {}<", round - 1)],
                    status: None,
                },
            },
        ],
        cached: Cached::In("kernel", "feed:e"),
        setup: None,
    },
];
