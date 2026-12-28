# Eighty-fourth review, part 2: listings that follow references and show groups, addresses and their audit records, image renditions and display settings (2026-12-27)

Attacks were run on all four databases.

**Verdict.** I found no way for a listing's page, feed, groups, figures, order, filters, page numbers or cached copies to tell anything of an item, translation or field the reader may not view. The one exception is the raw reference id in the web API (BZ4), which is older than the batch. No Critical, High or Medium finding. Five Low ones:
- BZ1, BZ2 and BZ5 come with this batch.
- BZ3 and BZ4 are older in kind. Part of BZ3 is already an open item in the ROADMAP.

No product code was changed.

## Scope

`git diff main batch13`, three parts:
- listings that follow a reference and show groups;
- addresses: audit records, the page of addresses, breadcrumbs;
- image renditions and display settings.

Preview links, accounts, sessions, two-step sign-in, mail and jobs belong to part 1.

## How I ran things

- **Databases:** SQLite, PostgreSQL (54329), MySQL (33069), MariaDB (33079), the servers already running.
- **Tests from the earlier start:** I read the code first and then ran its 15 tests. I count only my own runs. I added 4 tests, and rewrote the exploits as 7 shorter ones (below).
- **Final round:** built from unmodified source after the guard switches were taken out, with the same result on each of the four databases:

| Tests | Result on each database |
|---|---|
| batch's own: admin `listings_related` / `address_items` / `renditions` | 13 / 4 / 1 pass |
| batch's own: kernel `renditions`, entity `through` | 5 / 8 pass |
| exploits below, admin / kernel | all 5 / all 2 fail, as intended |
| attacks, earlier admin file | 7 pass, 3 fail (BZ2, BZ3, BZ4) |
| attacks, my admin file | 2 pass, 2 fail (BZ3, BZ5) |

- The kernel attack file (2 pass, 3 fail, all BZ1) ran on all four databases in the round before the guards were taken out, not in the final one. The source was the same.
- **Guards:** 19 switches, one at a time, SQLite only. See "Guards taken out".

## Findings

### BZ1 — Low — undoing the first change of the renditions, or an import without the document, removes a rendition in use
- **Where:** `crates/corlith-kernel/src/renditions.rs:264-269` (`context_after`), used by `governance/mod.rs` at `check_import(&ctx.display, &after, &stored, &renditions)`.
- **Cause:** when `media.renditions` will not be stored afterwards, the check uses `settings_context()`, the list in force **now**. What will be in force is the list the site started with.
- **Exploit and result:**
  - A site's first change adds `card`, and a presentation names it. Removing `card` by the form is refused. Undoing the first change succeeds and leaves `["medium", "large"]`.
  - An import that takes the document away does the same. Afterwards the site refuses its own export: "presentation.content.album.full: components.cover.settings: there is no image rendition `card`".
- **Who:** needs the right to administer media, or to import configuration. No escalation: it gets round a guard and leaves a configuration that cannot be restored.
- **Reasoned, not run:** an ordinary full import is authoritative within its namespaces, so one from a site that never changed its renditions should do the same. I ran the import with the scope an undo uses (`Exactly`).
- **Fix:** judge a missing document by the start list. `of_document(None)` already returns it, and also covers `fixed`: `context_of(&self.of_document(after.get(DOCUMENT)))`.

### BZ2 — Low — the audit record of a save repeats the page title and description of an item the reader may not view
- **Where:** `crates/corlith-kernel/src/paths/mod.rs:1315-1334` (`write_meta`), recorded as `paths.alias.update`. Its readers are all holders of `paths.administer` or `redirects.administer` (`governance/audit/actions.rs:44, 323`).
- **Exploit and result:** an administrator gives an unpublished item the page title "Merger with Acme" and a description. A person who manages addresses and redirects and may read the audit log is refused the item, and the page of addresses shows them no title. The audit page shows them both texts in full, before and after. The log also keeps them after the item is deleted (reasoned).
- **New:** `main` wrote no such record.
- **Fix:** record which parts changed (`title`, `description`, `noindex`), not the texts. Or show the texts only to a reader who may view the item now.
- **Related, for the owner:** the generated address in these records contains the title of an unpublished item too. The page of addresses shows addresses to the same people, so I did not count it.

### BZ3 — Low — the page of addresses and the breadcrumbs name items an access hook hides
- **Where:** `crates/corlith-admin/src/paths.rs:104-125` (`seen`, an item's own slot) and `crates/corlith-kernel/src/paths/layout.rs:90-127` (`visible_items`, used by `path_crumbs` at 374). Both ask only `entity_access.query`, the database's part of the decision, never the access hooks. The language slot in `seen` does ask them (`visible_translation_in`).
- **Exploit and result:**
  - A hook refuses `Embargoed` to everybody but administrators. `/admin/paths` gives its title and edit link to a person whose right is to addresses and published content.
  - `/docs` answers a visitor 404, but `/docs/guide` shows them the breadcrumb "Embargoed" linking to `/docs`.
- **Not new in kind:** `main` asked the same way in both places. `docs/ROADMAP.md:974` lists menus, breadcrumbs and the sitemap as open; the page of addresses is not in that line. Items hidden by roles, by being unpublished or by a stage are not affected, because the query leaves them out.
- **Fix:** put the items found through `viewable_ids` (or `allows`) in both places. That closes the ROADMAP line for menus and breadcrumbs too. The sitemap needs its own look.

### BZ4 — Low — a listing's web API tells which items name an item the caller may not view
- **Where:** `crates/corlith-kernel/src/api/handlers.rs:850` (`list_listing_items`) through `present` (689): reference fields carry the raw ids.
- **Exploit and result:** `Beta` and `Delta` name an unpublished person. Her own address answers a visitor 404. `/api/v1/listings/stories/items` gives the visitor her id in the `author` field of both, so which items share her, and how many, is told. The same listing's groups put these items under "without" on purpose, and `docs/guide/web-api.md` promises that filters do not confirm a hidden id.
- **What is told:** an id and the link, never a title or a value.
- **Older than the batch:** the handler is unchanged; the first half of the eleventh review's B18 is the same thing. The batch makes it matter more, since groups now withhold exactly this.
- **Not checked:** by reading, `/types/{type}/items` uses the same `present`. I ran only the listing endpoint.
- **Fix:** in `present`, leave out ids of items the caller may not view, by one `viewable_ids` per answer. If the owner decides that ids may be shown, say so in the guide.

### BZ5 — Low — a regeneration stopped half-way leaves changed addresses without a record
- **Where:** `crates/corlith-kernel/src/paths/changes.rs:1738-1822`. Each address is written with `Audit::Run` (no record of its own), and the one record of the run is written after the loop (1807).
- **Exploit and result:** an attempt changes one address and then meets its time limit on the second. The next attempt finds the first already right and changes the second. Two addresses changed, and the only record of a run says `"changed": 1`. The record made when the job was queued names no number.
- **Reasoned, not run:**
  - A restart or a lost lease should have the same effect.
  - So should a failure of `record_run` itself: the retry sees nothing left to change and records nothing.
  - The job that follows a moved term writes the same way (`paths/generated.rs:729`).
- **Not a forgery:** nobody else is named, and the queued record names who asked.
- **Fix:** write the counts in the transaction of the changes. Record at each page of items, or keep a running count in the job's stored state written with each change, so that the record says what all attempts did.

### Info
- **BZ6. Pinning leaves no record.** Marking an address manual where it already is, so it stops following the title, changes how it behaves and is not recorded (run on SQLite: 2 records before and 2 after). `paths/mod.rs:1219-1312` records only a changed path.
- **BZ7. Deleting an item** records its addresses, but not the page metadata and redirects removed with it (`forget`, 1337; read only).
- **BZ8. The "before" of page metadata** is read before the transaction, from the cache. Two saves at once can record a wrong "before" (read only).
- **BZ9. A column of named items** is cut to five before hidden ones are taken out (`listings/referenced.rs:178`). Five hidden ones first leave an empty column though visible ones follow. Nothing of them is told except that something is missing (read only).
- **BZ10. The limit of 20 renditions** has no test in the batch. See "Guards taken out".

## The exploits

`crates/corlith-kernel/tests/review84b_findings.rs`:

```rust
//! Eighty-fourth review, part 2: BZ1. Each fails until it is fixed.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::{Error, Identifier, Permission};
use corlith_db::Db;
use corlith_display::document::{Component, LabelPlacement, Presentation};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::{
    self, Actor, AuditQuery, Bearer, Origin, Source, audit_log, undo,
};
use corlith_kernel::media::MEDIA_ADMINISTER;
use corlith_kernel::renditions::{self, Change, DOCUMENT};
use corlith_kernel::tools::{Front, Invoker};
use corlith_kernel::{App, AppBuilder, AppContext, Module};
use corlith_media::rendition::{ImageRendition, Operation};
use serde_json::json;

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

fn scaled(named: &str, width: u32) -> ImageRendition {
    ImageRendition::new(
        name(named),
        vec![Operation::Scale {
            width: Some(width),
            height: None,
            upscale: false,
        }],
    )
}

/// Declares who reads the audit log, as the administration module does.
struct AuditLog;

impl Module for AuditLog {
    fn name(&self) -> &'static str {
        "audit_log"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &["system"]
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![Permission::new("audit_log", "audit.view", "Audit log")]
    }
}

async fn built(db: Db) -> App {
    AppBuilder::testing(db)
        .module(AuditLog)
        .build()
        .await
        .expect("builds")
}

async fn account(ctx: &AppContext, username: &str, permissions: &[&str]) -> User {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: username.to_owned(),
            label: username.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    governance::save_grants(
        ctx,
        &Actor::testing_operator(),
        BTreeMap::from([(
            username.to_owned(),
            permissions.iter().map(|p| (*p).to_owned()).collect(),
        )]),
        true,
        &[],
    )
    .await
    .expect("grants");
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                username,
                format!("{username}@example.com"),
                "correct horse battery staple",
            ),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(&corlith_auth::testing::authorized(), user.id, [username])
        .await
        .expect("assigned");
    user
}

async fn actor(ctx: &AppContext, user: &User) -> Actor {
    Actor::principal(&ctx.access.principal_for(Some(user.id)).await.expect("who"))
}

async fn names(ctx: &AppContext) -> Vec<String> {
    let held = ctx.media.renditions().await.expect("renditions");
    held.iter().map(|one| one.name.to_string()).collect()
}

/// A presentation of `album` whose picture is shown in `rendition`.
fn shown_in(rendition: &str) -> Presentation {
    Presentation {
        entity_type: name("content"),
        subtype: name("album"),
        name: name("full"),
        label: "Full".to_owned(),
        components: vec![Component {
            field: name("cover"),
            presenter: name("image"),
            settings: json!({ "rendition": rendition }),
            label: LabelPlacement::None,
            section: None,
        }],
        hidden: Vec::new(),
        sections: Vec::new(),
        byline: true,
    }
}

async fn albums(ctx: &AppContext) {
    let subtype = Subtype::new(name("content"), name("album"), "Album")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), subtype)
        .await
        .expect("subtype");
}

/// The newest record of a change of the renditions.
async fn last_change(ctx: &AppContext) -> governance::AuditEntry {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some("media.renditions.update".to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit")
    .entries
    .into_iter()
    .max_by_key(|entry| entry.seq)
    .expect("a record")
}

/// `card` is added as the site's first change of its renditions, and a presentation names it.
async fn card(ctx: &AppContext) {
    albums(ctx).await;
    renditions::change(
        ctx,
        &Actor::testing_operator(),
        Change::Add(scaled("card", 4)),
    )
    .await
    .expect("added");
    corlith_kernel::display::save_presentation(ctx, &Actor::testing_operator(), shown_in("card"))
        .await
        .expect("saved");
}

/// Undoing that first change takes the rendition in use away.
#[corlith_db::test]
async fn bz1_undoing_the_first_change_does_not_take_away_a_rendition_in_use(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    card(ctx).await;
    let root = account(ctx, "keeper", &[MEDIA_ADMINISTER, "audit.view"]).await;
    let principal = ctx.access.principal_for(Some(root.id)).await.expect("who");
    let by = actor(ctx, &root).await;
    // By hand it is refused.
    let refused = renditions::change(ctx, &by, Change::Remove(name("card"))).await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    let record = last_change(ctx).await;
    let session = Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    );
    let invoker = Invoker::of(principal, session, Front::Api);
    let undone = undo::undo(ctx, &invoker, record.id).await;
    let held = names(ctx).await;
    let used = renditions::uses(ctx).await.expect("uses");
    assert!(
        undone.is_err() && held.contains(&"card".to_owned()),
        "the undo answered {undone:?}; the renditions are {held:?}, and `card` is named by {:?}",
        used.get("card")
    );
}

/// So does an import that takes the document away; then the site refuses its own export.
#[corlith_db::test]
async fn bz1_after_it_the_site_cannot_import_what_it_exports(db: Db) {
    let app = built(db).await;
    let ctx = app.context();
    card(ctx).await;
    let operator = Actor::testing_operator();
    let round_trip = || async {
        let dir = tempfile::tempdir().expect("dir");
        corlith_kernel::config_transfer::export_to_dir(ctx, &operator, dir.path())
            .await
            .expect("exported");
        let documents = Documents::from_dir(dir.path()).expect("documents");
        governance::import_config(ctx, &operator, documents, false).await
    };
    round_trip()
        .await
        .expect("before: what is exported is imported");
    let stored = ctx.config.get(DOCUMENT).await.expect("read");
    let dir = tempfile::tempdir().expect("dir");
    let taken_away = governance::import_config_in(
        ctx,
        &operator,
        Documents::from_dir(dir.path()).expect("documents"),
        false,
        &governance::ImportScope::Exactly(BTreeMap::from([(DOCUMENT.to_owned(), stored)])),
    )
    .await;
    let after = round_trip().await;
    assert!(
        taken_away.is_err() && after.is_ok(),
        "taking the document away answered {:?}; the export then imports as {after:?}",
        taken_away.map(|summary| summary.deleted)
    );
}
```

`crates/corlith-admin/tests/review84b_findings.rs`:

```rust
//! Eighty-fourth review, part 2: the exploits of BZ2 to BZ5. Each fails until its finding is fixed.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{EntityData, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_http::testing::TestClient;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{Actor, AuditEntry, AuditQuery, audit_log};
use corlith_kernel::{AppContext, listings};
use serde_json::{Value, json};
use uuid::Uuid;

async fn pattern(ctx: &AppContext, alias: &str) {
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        alias,
        "",
        "",
    )
    .await
    .expect("pattern");
}

async fn records(ctx: &AppContext, action: &str) -> Vec<AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    let query = AuditQuery {
        action: Some(action.to_owned()),
        limit: 500,
        ..AuditQuery::default()
    };
    let mut entries = audit_log(ctx, &query).await.expect("audit").entries;
    entries.sort_by_key(|entry| entry.seq);
    entries
}

async fn form_edit(client: &mut TestClient, ctx: &AppContext, id: Uuid, title: &str, more: Value) {
    let entity = ctx.entities.get_raw(id).await.expect("stored");
    let mut body = json!({
        "title": title, "published": entity.status, "fields": entity.fields,
        "revision_id": entity.revision_id,
    });
    if let (Value::Object(body), Value::Object(more)) = (&mut body, more) {
        body.extend(more);
    }
    let answered = send(
        client,
        Method::PUT,
        &format!("/admin/content/content/{id}"),
        body,
        &format!("/admin/content/content/{id}/edit"),
    )
    .await;
    assert_eq!(answered.status.as_u16(), 303, "{}", answered.text());
}

/// Articles titled `Embargoed` are refused to everybody but administrators, one by one.
fn embargo(ctx: &AppContext) {
    ctx.hooks.register(
        "entity.content.article.access".to_owned(),
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            let hidden = payload["entity"]["title"] == json!("Embargoed")
                && payload["operation"] == json!("view")
                && payload["principal_class"] != json!("administrator");
            Ok(json!({ "allowed": !hidden }))
        }),
    );
}

/// BZ2: the audit record of a save repeats the page title and description of an item to people
/// who may not view it.
#[corlith_db::test]
async fn bz2_page_metadata_is_not_told_to_who_may_not_view_the_item(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "{title}").await;
    role(
        ctx,
        "redirector",
        &[
            "admin.access",
            "audit.view",
            "paths.administer",
            "redirects.administer",
        ],
    )
    .await;
    user(ctx, "redirector", &["redirector"]).await;
    let plan = article(ctx, "Plan", false, None).await;
    let mut root = login(&app, "root").await;
    let meta = json!({ "meta": { "title": "Merger with Acme", "description": "Announced on Friday the ninth", "noindex": true } });
    form_edit(&mut root, ctx, plan.id, "Plan", meta).await;
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");

    let mut reader = login(&app, "redirector").await;
    // They may not view the item, and the page of addresses names no title of it.
    let refused = reader
        .inertia_get(&format!("/admin/content/content/{}/edit", plan.id))
        .await;
    assert_ne!(refused.status, StatusCode::OK, "{}", refused.text());
    let addresses = page(&mut reader, "/admin/paths", "Admin/Paths/Aliases").await;
    let shown = addresses.props["aliases"].to_string();
    assert!(
        !shown.contains("Plan") && !shown.contains("Merger"),
        "{shown}"
    );
    let listed = page(
        &mut reader,
        "/admin/audit?action=paths.alias.",
        "Admin/Audit/Index",
    )
    .await;
    let told = listed.props["entries"].to_string();
    assert!(
        !told.contains("Merger with Acme") && !told.contains("Friday the ninth"),
        "the audit log tells them its page title and description: {told}"
    );
}

/// BZ3: the page of addresses names an item an access hook hides.
#[corlith_db::test]
async fn bz3_the_page_of_addresses_names_no_item_an_access_hook_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    pattern(ctx, "at-{title}").await;
    let may = ["admin.access", "paths.administer", "content.view_published"];
    role(ctx, "aliaser", &may).await;
    user(ctx, "aliaser", &["aliaser"]).await;
    let held = article(ctx, "Embargoed", true, None).await;
    embargo(ctx);
    let mut reader = login(&app, "aliaser").await;
    let addresses = page(&mut reader, "/admin/paths", "Admin/Paths/Aliases").await;
    let rows = addresses.props["aliases"]["items"]
        .as_array()
        .expect("rows")
        .clone();
    let row = rows
        .iter()
        .find(|row| row["entity_id"] == json!(held.id))
        .expect("its row");
    assert_eq!(
        row["title"],
        Value::Null,
        "named to somebody its own page refuses: {row}"
    );
}

/// BZ3, for visitors: so do the breadcrumbs of a page below its address.
#[corlith_db::test]
async fn bz3_breadcrumbs_name_no_item_an_access_hook_hides(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    admin(ctx).await;
    pattern(ctx, "{title}").await;
    let mut root = login(&app, "root").await;
    let held = article(ctx, "Embargoed", true, None).await;
    let guide = article(ctx, "Guide", true, None).await;
    let typed = |path: &str| json!({ "path": { "manual": true, "alias": path } });
    form_edit(&mut root, ctx, held.id, "Embargoed", typed("/docs")).await;
    form_edit(&mut root, ctx, guide.id, "Guide", typed("/docs/guide")).await;
    embargo(ctx);
    let mut anyone = visitor(&app).await;
    let refused = anyone.get("/docs").await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "her own page");
    let shown = anyone.get("/docs/guide").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let trail = shown.page().props["layout"]["breadcrumbs"].clone();
    assert!(
        !trail.to_string().contains("Embargoed") && !trail.to_string().contains("\"/docs\""),
        "the breadcrumbs name an item its own page refuses the visitor: {trail}"
    );
}

/// BZ4: a listing's web API tells which items name an item the caller may not view.
#[corlith_db::test]
async fn bz4_the_web_api_does_not_say_which_items_name_a_hidden_one(db: Db) {
    let app = app_with(db, |builder| builder.settings(|s| s.api.enabled = true)).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let person = Subtype::new(name("content"), name("person"), "Person");
    let story = Subtype::new(name("content"), name("story"), "Story").with_field(
        FieldDefinition::new(name("author"), "Author", name("entity_reference")).settings(
            json!({ "target_type": "content", "target_subtypes": ["person"], "on_delete": "set_null" }),
        ),
    );
    for subtype in [person, story] {
        ctx.entity_access
            .create_subtype(&operator, subtype)
            .await
            .expect("subtype");
    }
    let create = async |kind: &str, title: &str, published: bool, author: Option<Uuid>| {
        let mut data = EntityData::new(title).published(published);
        if let Some(author) = author {
            data.fields.insert("author".to_owned(), json!(author));
        }
        corlith_kernel::text::as_site(ctx.entities.create(
            NewEntity::new(name("content"), name(kind), data),
            RevisionMeta::default(),
        ))
        .await
        .expect("created")
    };
    let zora = create("person", "Zora", false, None).await;
    let ada = create("person", "Ada", true, None).await;
    for title in ["Beta", "Delta"] {
        create("story", title, true, Some(zora.id)).await;
    }
    create("story", "Alpha", true, Some(ada.id)).await;
    let listing = serde_json::from_value(json!({
        "name": "stories", "label": "Stories", "entity_type": "content", "subtypes": ["story"],
        "api": true, "page": { "path": "/stories", "title": "Stories" },
    }))
    .expect("a listing");
    listings::save(ctx, &operator, listing, true)
        .await
        .expect("saved");
    let mut anyone = visitor(&app).await;
    let hers = anyone.get(&format!("/api/v1/content/{}", zora.id)).await;
    assert_eq!(hers.status, StatusCode::NOT_FOUND, "{}", hers.text());
    let answer = anyone.get("/api/v1/listings/stories/items").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text());
    let named: Vec<(Value, Value)> = answer.json()["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| (item["title"].clone(), item["fields"]["author"].clone()))
        .collect();
    assert!(
        !format!("{named:?}").contains(&zora.id.to_string()),
        "hers are told: {named:?}"
    );
}

/// BZ5: what a regeneration changed before its attempt was stopped is in no record.
#[corlith_db::test]
async fn bz5_a_regeneration_that_is_stopped_leaves_no_change_without_a_record(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| settings.jobs.timeout_secs = 2)
    })
    .await;
    let ctx = app.context();
    pattern(ctx, "posts/{title}").await;
    let first = article(ctx, "Apple", true, None).await;
    let second = article(ctx, "Pear", true, None).await;
    pattern(ctx, "news/{title}").await;
    let stuck = Arc::new(AtomicBool::new(true));
    let held = Arc::clone(&stuck);
    ctx.hooks.register(
        "path_alias.content.generate".to_owned(),
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let held = Arc::clone(&held);
            async move {
                if payload["title"] == json!("Pear") && held.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                Ok(payload)
            }
        }),
    );
    corlith_kernel::paths::enqueue_regenerate(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
    )
    .await
    .expect("queued");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let report = runner.run_due().await.expect("runs");
    assert_eq!(report.timed_out, 1, "the attempt was stopped: {report:?}");
    let alias = async |id| ctx.paths.alias_of("content", id).await.expect("read");
    assert_eq!(alias(first.id).await.as_deref(), Some("/news/apple"));
    assert_eq!(alias(second.id).await.as_deref(), Some("/posts/pear"));
    stuck.store(false, Ordering::SeqCst);
    for _ in 0..240 {
        runner.run_due().await.expect("runs");
        if alias(second.id).await.as_deref() == Some("/news/pear") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(alias(second.id).await.as_deref(), Some("/news/pear"));
    let runs: Vec<Value> = records(ctx, "paths.alias.regenerate")
        .await
        .into_iter()
        .map(|entry| entry.summary)
        .collect();
    let counted: u64 = runs.iter().filter_map(|run| run["changed"].as_u64()).sum();
    let single = records(ctx, "paths.alias.update").await;
    let named = single
        .iter()
        .filter(|entry| entry.summary["after"] == json!("/news/apple"))
        .count();
    assert_eq!(
        counted + named as u64,
        2,
        "two addresses changed; the records of the runs: {runs:?}"
    );
}
```

## What I tried that held (run on all four databases)

- **A named item that is unpublished, or that an access hook hides.** Some 30 ways of asking gave the same answer as when the item is not named at all:
  - conditions inside an "any" group, on published, dates, `in`, `ne`, `contains`, and a term of the named item;
  - orders by created, updated or a field, both ways, one item a page, with pages up to 99;
  - groups limited to one, by count both ways, with least and greatest;
  - list columns, visitor filters and sorts, RSS and Atom feeds, and the web API of a filtered listing.
- **Choosing the group of a hidden item by its id** gives what an unknown id gives, also in a list with a visible id and together with a filter on the name.
- **A hidden term of a named item** cannot be chosen by; **an unpublished translation of a named item** is not shown, in the group name or the order either.
- **Shared copies:** an administrator asks first, then a listing author and two visitors, twice, over pages, a zone's piece, the feed and the web API. Nobody got the administrator's copy.
- **Private pictures:** never the sample on the renditions page. The signed address of one of their renditions is refused without its signature, with a later expiry, and moved to another rendition.
- **Rendition bounds in an import:** too many, too wide, a long label, too many steps, a name twice, an unknown member and no width are all refused, and nothing changes.
- **Import and undo of renditions** without the right to administer media are refused.
- **Settings:** an undeclared setting, one of another presenter, a missing or malformed rendition and a number out of bounds are stored neither by the page nor by an import.

By reading only: names and values reach SQL bound or from checked identifiers. The limits (10 uses, 3 references followed, 200 items decided one by one, 101 groups) bound the queries. A rendition's cost is bounded by 8 steps, 4096 pixels a side, and time and memory estimates before each step. Each address record commits in the transaction of its change, and names the plugin, account, operator or system from the task, not from input.

## Guards taken out

Nineteen switches, one at a time, on SQLite. Eighteen make a test of the batch fail:
- **Listings:** settling the referenced items; the inner restriction (kernel and entity tests); withheld figures; checked groups; the column's field; hooks on the named type; visible ids in filters; fixed fields of groups.
- **Addresses:** one record a run; the records of deletion and of metadata; the translation's decision; the plugin's name (not caught by `address_items`, but by the kernel unit test `an_address_write_is_recorded_as_whose_it_is`).
- **Renditions:** in use; the context after an import; the permission (kernel tests; the admin test passes without it); removing old files.

**Not caught by the batch's rendition tests in the kernel:** the limit of 20 renditions. `an_import_is_held_to_the_bounds_of_the_form` in `kernel_attacks.rs` catches it and could be taken over.

## What was not covered

- No load was put on any site; costs are reasoned.
- Two instances, or two saves, at the same time: BZ8 and the moment in `SiteRenditions::take` between changing the derivatives and the list are read only.
- Guards were taken out on SQLite only. Full suites, `cargo xtask ci`, browser tests and Linux were not run.
- Step-up for the renditions page: I did not attack it. The renditions change is on the list of content actions that need none; I read that and no more.
- The assistant's tools for listings were read, not attacked. The sitemap was not tested for BZ3.

## Read before a release

A person should read:
- `crates/corlith-kernel/src/access.rs` (`reach`, `grouped`, `decided_one_by_one`) and `listings/groups.rs`: all of the privacy of figures rests on them.
- `crates/corlith-kernel/src/renditions.rs` `context_after`, once BZ1 is fixed.
- `crates/corlith-kernel/src/governance/audit/actions.rs`: who reads the address records, with BZ2 in mind.

The owner should decide:
- whether raw ids of hidden items may stay in the web API (BZ4);
- whether an access hook alone must hide an item from menus, breadcrumbs, the sitemap and the page of addresses (BZ3).

## Status

| | Severity | Finding | State |
|---|---|---|---|
| BZ1 | Low | undo or import removes a rendition in use | open, run on all four |
| BZ2 | Low | page title and description of a hidden item in the audit log | open, run on all four |
| BZ3 | Low | addresses page and breadcrumbs name items a hook hides | open, run on all four; older in kind |
| BZ4 | Low | listing web API gives ids of hidden named items | open, run on all four; older |
| BZ5 | Low | stopped regeneration leaves changes unrecorded | open, run on all four |
| BZ6 | Info | pinning an address is not recorded | open, run on SQLite |
| BZ7 to BZ9 | Info | see above | open, read only |
| BZ10 | Info | no batch test of the limit of 20 renditions | open, seen with the guard out |
