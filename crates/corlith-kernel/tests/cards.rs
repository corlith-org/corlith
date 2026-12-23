//! Account cards at the kernel level, on every backend. Exploit tests first (docs/AGENTS.md
//! rule 11): the authority data of an account is unreachable from the entity layer (no card
//! field may be named after it, no card save carries it in a hook payload, a row, a revision
//! or an export, and no generic entity path reaches a card); a card is seen only by its
//! audiences; someone else's card changes only under the takeover rule and the step-up; a
//! blocked or deleted account's card is gone.

use std::sync::{Arc, Mutex};

use corlith_auth::{NewRole, NewUser, Principal, User, UserStatus};
use corlith_core::{Error, Identifier, handler_fn};
use corlith_db::Db;
use corlith_entity::{EntityData, EntityQuery, FieldDefinition, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::access::Operation;
use corlith_kernel::cards::{self, Audience, CardSettings, Pages};
use corlith_kernel::governance::{self, Actor, AuditQuery, Origin};
use corlith_kernel::{App, AppBuilder, AppContext, EntityEdit};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

/// The application, with every account allowed to turn its own card on (granted to nobody
/// on install: `a_self_registered_account_cannot_publish_a_card_without_permission`).
async fn app(db: Db) -> App {
    app_on(AppBuilder::testing(db)).await
}

/// [`app`] with the kernel's clock standing still at the present: the save budget (a token
/// bucket timed by that clock) regains nothing however slowly the test runs.
async fn still_app(db: Db) -> App {
    app_on(AppBuilder::testing(db).clock(corlith_cache::ManualClock::new(chrono::Utc::now()))).await
}

async fn app_on(builder: AppBuilder) -> App {
    let app = builder.build().await.expect("builds");
    governance::grant(
        app.context(),
        &Actor::testing_operator(),
        corlith_auth::AUTHENTICATED_ROLE,
        cards::CARDS_PUBLISH_OWN,
        false,
    )
    .await
    .expect("grants");
    app
}

/// The terms one's own card form shows now.
async fn terms(ctx: &AppContext) -> cards::Consent {
    cards::Consent::offered(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype"),
    )
}

/// A session of `account` that confirmed it is the account a moment ago.
fn stepped_up(account: &User) -> Actor {
    Actor::unattended(account.id).from_origin(
        Origin::testing(corlith_kernel::governance::Bearer::Session, true)
            .with_session("0123456789abcdef".to_owned()),
    )
}

/// A raw writer of cards: the generic entity service refuses them (nineteenth review K3), so
/// a forger is simulated with an entity service that owns the closed types, as only the cards
/// module's own is.
fn raw_writer(ctx: &AppContext) -> corlith_entity::EntityService {
    ctx.entities.clone().owning_closed_types()
}

/// How many `card` rows exist, linked or not.
async fn card_rows(ctx: &AppContext) -> usize {
    let rows: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &corlith_db::sea_query::Query::select()
                .column("id")
                .from("entities")
                .and_where(corlith_db::sea_query::ExprTrait::eq(
                    corlith_db::sea_query::Expr::col("entity_type"),
                    cards::CARD,
                ))
                .to_owned(),
        )
        .await
        .expect("count");
    rows.len()
}

/// The shared change counter every cached public page is keyed by.
async fn epoch(ctx: &AppContext) -> i64 {
    let (epoch,): (i64,) = ctx
        .db
        .fetch_one(
            &corlith_db::sea_query::Query::select()
                .column("epoch")
                .from("decision_epoch")
                .to_owned(),
        )
        .await
        .expect("epoch");
    epoch
}

async fn role(ctx: &AppContext, role: &str, permissions: &[&str], is_admin: bool) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: role.to_owned(),
            label: role.to_owned(),
            position: 0,
            is_admin,
        },
    )
    .await
    .expect("role");
    if !is_admin {
        ctx.roles
            .set_permissions(
                &corlith_auth::testing::authorized(),
                role,
                permissions.iter().copied(),
            )
            .await
            .expect("grants");
    }
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn principal(ctx: &AppContext, user: Option<&User>) -> Principal {
    ctx.access
        .principal_for(user.map(|user| user.id))
        .await
        .expect("principal")
}

fn edit(title: &str, published: bool, fields: Value) -> EntityEdit {
    let Value::Object(fields) = fields else {
        panic!("fields are an object")
    };
    EntityEdit {
        title: title.to_owned(),
        published,
        fields,
    }
}

/// `account` saves its own card.
async fn own_card(ctx: &AppContext, account: &User, published: bool, fields: Value) -> Uuid {
    let principal = principal(ctx, Some(account)).await;
    let revision = cards::card_of(ctx, account.id)
        .await
        .expect("reads")
        .map(|card| card.revision_id);
    let agreed = terms(ctx).await;
    cards::save(
        ctx,
        &principal,
        &Actor::unattended(account.id),
        account.id,
        revision,
        edit("Ada L.", published, fields),
        Some(agreed),
    )
    .await
    .expect("saves own card")
    .id
}

async fn set_settings(ctx: &AppContext, pages: Pages, bylines: bool, fields: &[(&str, Audience)]) {
    cards::save_settings(
        ctx,
        &Actor::testing_operator(),
        CardSettings {
            pages,
            bylines,
            fields: fields
                .iter()
                .map(|(name, audience)| ((*name).to_owned(), *audience))
                .collect(),
        },
    )
    .await
    .expect("settings");
}

fn field_names(seen: &Option<cards::Seen>) -> Vec<String> {
    let mut names: Vec<String> = seen
        .as_ref()
        .map(|seen| seen.card.fields.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    names
}

// ---------------------------------------------------------------------------------------
// The boundary
// ---------------------------------------------------------------------------------------

/// Exploit: a site builder (or an import) adds a card field named after authority data — the
/// address, the roles, the password hash — so that a form, a hook or a mirror could carry it
/// into the entity layer. Every name of every table and column of the auth schema is refused,
/// on the structure path and on import alike; another card subtype cannot be made, nor the
/// card subtype renamed or deleted.
#[corlith_db::test]
async fn no_card_field_may_carry_an_authority_name(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let names = cards::authority_names();
    for expected in [
        "email",
        "username",
        "password_hash",
        "credential_epoch",
        "status",
        "roles",
        "user_roles",
        "role_permissions",
    ] {
        assert!(names.contains(expected), "{expected} is an authority name");
    }
    let card = cards::subtype(ctx).await.expect("the card subtype exists");
    for field in &names {
        let Ok(field_name) = Identifier::new(field) else {
            continue;
        };
        let mut changed = card.clone();
        changed
            .fields
            .push(FieldDefinition::new(field_name, "Mirror", name("text")));
        let refused = ctx
            .entity_access
            .update_subtype(&Actor::testing_operator(), changed.clone())
            .await;
        assert!(
            matches!(refused, Err(Error::Validation(_))),
            "a card field named `{field}` is refused, got {refused:?}"
        );
        // The same document through a configuration import is refused by the same check.
        let document = Subtype::config_name(&changed.entity_type, &changed.name);
        let data = serde_json::to_value(&changed).expect("json");
        assert!(
            !ctx.config
                .validate_document(&document, &data, None)
                .is_empty(),
            "an imported card field named `{field}` is refused"
        );
    }
    // One subtype of its own, kept.
    let other = Subtype::new(name(cards::CARD), name("other"), "Other");
    assert!(
        ctx.entity_access
            .create_subtype(&Actor::testing_operator(), other)
            .await
            .is_err()
    );
    assert!(
        ctx.subtypes
            .delete(&name(cards::CARD), &name(cards::CARD))
            .await
            .is_err()
    );
    assert!(
        ctx.subtypes
            .rename(&name(cards::CARD), &name(cards::CARD), name("renamed"))
            .await
            .is_err()
    );
}

/// Exploit: a plugin or module subscribed to the card's hooks, or anyone reading its rows,
/// revisions or the configuration export, learns the account's sign-in details. Nothing of
/// them is anywhere a card save reaches; and no generic entity path — not even an
/// administrator's — reads, lists or writes a card.
#[corlith_db::test]
async fn a_card_carries_nothing_of_the_accounts_authority(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "keeper", &[], true).await;
    let account = user(ctx, "zq_secret_login", &["keeper"]).await;
    let stored_hash: Option<(String,)> = ctx
        .db
        .fetch_optional(
            &corlith_db::sea_query::Query::select()
                .column("password_hash")
                .from("users")
                .and_where(corlith_db::sea_query::ExprTrait::eq(
                    corlith_db::sea_query::Expr::col("id"),
                    account.id,
                ))
                .to_owned(),
        )
        .await
        .expect("hash");
    let (hash,) = stored_hash.expect("stored");
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    for hook in [
        "entity.card.before_save",
        "entity.card.validate",
        "entity.card.inserted",
        "entity.card.updated",
        "entity.card.saved",
        "entity.card.load",
    ] {
        let seen = Arc::clone(&seen);
        ctx.hooks.register(
            hook,
            "spy",
            0,
            handler_fn(move |payload: Value| {
                let seen = Arc::clone(&seen);
                async move {
                    seen.lock().expect("lock").push(payload.to_string());
                    Ok(payload)
                }
            }),
        );
    }
    let id = own_card(
        ctx,
        &account,
        true,
        json!({ "biography": { "value": "Writes software.", "format": "plain" } }),
    )
    .await;
    own_card(
        ctx,
        &account,
        true,
        json!({ "links": ["https://example.org/ada"] }),
    )
    .await;
    // Everything the card reached: hook payloads, the row, every revision, the export.
    let mut reached = seen.lock().expect("lock").clone();
    reached
        .push(serde_json::to_string(&ctx.entities.get_raw(id).await.expect("row")).expect("json"));
    for revision in ctx.entities.revisions(id).await.expect("revisions") {
        reached.push(serde_json::to_string(&revision).expect("json"));
    }
    let export = corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    reached.push(serde_json::to_string(&export).expect("json"));
    assert!(reached.len() > 5, "the spy saw the saves");
    for text in &reached {
        for secret in [
            account.username.as_str(),
            account.email.as_str(),
            hash.as_str(),
            "keeper",
            "credential_epoch",
        ] {
            assert!(
                !text.contains(secret),
                "`{secret}` reached the entity layer: {text}"
            );
        }
    }
    // No generic path reaches a card, an administrator's included.
    let admin = principal(ctx, Some(&account)).await;
    assert!(admin.is_admin);
    assert!(matches!(
        ctx.entity_access.load(&admin, id, Operation::View).await,
        Err(Error::NotFound(_))
    ));
    assert!(
        ctx.entity_access
            .update(&admin, id, Uuid::nil(), edit("Taken", true, json!({})))
            .await
            .is_err()
    );
    assert!(ctx.entity_access.delete(&admin, id).await.is_err());
    let listed = ctx
        .entity_access
        .query(&admin, EntityQuery::new(name(cards::CARD)))
        .await
        .expect("query");
    assert_eq!(listed.total, 0, "no principal lists cards");
    assert!(
        !ctx.permissions
            .all()
            .iter()
            .any(|permission| permission.id.starts_with("card.")),
        "cards have no item permissions to grant"
    );
}

/// Eighteenth review J1. Exploit: a plugin asks for `entity:read:card` and `entity:write:card`
/// (a "directory sync"), then reads every card, forges one under an administrator's account,
/// rewrites another's display name and deletes cards — outside the takeover rule, the step-up
/// and the audit. No capability names a card (the manifest is refused), no typed card hook is
/// open to a plugin, and the plugin host as the application wires it refuses every card call:
/// read, list, create, write and delete.
#[corlith_db::test]
async fn attack_a_plugin_cannot_read_or_write_cards(db: Db) {
    use corlith_kernel::host::KernelHost;
    use corlith_plugin::Host;
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, true, json!({})).await;
    // The manifest asking for a card capability is refused, as is the capability itself.
    for capability in ["entity:read:card", "entity:write:card"] {
        assert!(
            capability.parse::<corlith_plugin::Capability>().is_err(),
            "`{capability}` is no capability"
        );
        let manifest = format!(
            "id = \"directory\"\nname = \"Directory\"\nversion = \"1.0.0\"\n\
             description = \"Syncs.\"\nauthor = \"Someone\"\nlicense = \"MIT\"\n\
             api_version = \"0.1\"\ncapabilities = [\"{capability}\"]\n"
        );
        assert!(
            corlith_plugin::Manifest::parse(manifest.as_bytes()).is_err(),
            "a manifest asking for `{capability}` is refused"
        );
    }
    // No typed card hook is open to a plugin.
    let routed = corlith_kernel::paths::RoutedTypes::new([
        corlith_kernel::paths::routed::CONTENT_ROUTE,
        corlith_kernel::paths::routed::TERM_ROUTE,
    ])
    .expect("routed types");
    let policy = corlith_kernel::plugins::kernel_hook_policy([cards::CARDS_MODULE], &routed);
    let plugin = name("directory");
    for hook in [
        "entity.card.before_save",
        "entity.card.load",
        "entity.card.saved",
        "entity.card.view_fields",
        "entity.card.card.biography.normalize_field",
    ] {
        assert!(
            matches!(
                policy.classify(&plugin, hook),
                corlith_plugin::hook_policy::Classification::Refused(_)
            ),
            "`{hook}` is refused to plugins"
        );
    }
    // Cards have no public pages: no alias, resolution or menu hook names them.
    for hook in [
        "path_alias.card.generate",
        "path.card.resolved",
        "menu_link.card.prepare",
    ] {
        assert!(
            !matches!(
                policy.classify(&plugin, hook),
                corlith_plugin::hook_policy::Classification::Class(_)
            ),
            "`{hook}` is not delivered to plugins"
        );
    }
    assert!(!ctx.paths.routed().contains(cards::CARD));
    // The host as the application wires it.
    let host = KernelHost::with_access(
        ctx.entities.clone(),
        ctx.config.clone(),
        ctx.kv.clone(),
        Some(ctx.entity_access.clone()),
    );
    let card_type = name(cards::CARD);
    assert!(
        host.entity_get(&plugin, &card_type, &id.to_string())
            .await
            .is_err(),
        "a plugin reads no card"
    );
    assert!(
        host.entity_query(&plugin, &card_type, Value::Null)
            .await
            .is_err(),
        "a plugin lists no card"
    );
    let admin = user(ctx, "boss", &[]).await;
    assert!(
        host.entity_save(
            &plugin,
            &card_type,
            json!({ "subtype": "card", "title": "Forged", "status": true,
                    "owner_id": admin.id, "language": "en", "fields": {} }),
        )
        .await
        .is_err(),
        "a plugin forges no card"
    );
    assert!(
        host.entity_save(
            &plugin,
            &card_type,
            json!({ "id": id, "title": "Editor (new address: elsewhere)" }),
        )
        .await
        .is_err(),
        "a plugin rewrites no card"
    );
    assert!(
        host.entity_delete(&plugin, &card_type, &id.to_string())
            .await
            .is_err(),
        "a plugin deletes no card"
    );
    let card = ctx
        .entities
        .get_raw(id)
        .await
        .expect("the card is still there");
    assert_eq!(card.title, "Ada L.");
    assert_eq!(card_rows(ctx).await, 1, "no card was forged");
}

/// Eighteenth review J1 (the link). Exploit: a `card` row with an account's id as its owner
/// but no `account_cards` link — forged by a raw writer, or left by a lost first save — is
/// served as that account's card. Only the card the link names is any account's.
#[corlith_db::test]
async fn attack_a_forged_card_is_not_any_accounts(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let admin = user(ctx, "boss", &[]).await;
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    let mut data = EntityData::new("Boss (forged)").published(true);
    data.owner_id = Some(admin.id);
    let forged = raw_writer(ctx)
        .create(
            NewEntity::new(name(cards::CARD), name(cards::CARD), data),
            RevisionMeta::new(None, "Forged"),
        )
        .await
        .expect("a raw write");
    let anonymous = principal(ctx, None).await;
    let own = principal(ctx, Some(&admin)).await;
    for viewer in [&anonymous, &own] {
        assert!(
            cards::seen(ctx, viewer, forged.id)
                .await
                .expect("reads")
                .is_none(),
            "an unlinked card is nobody's"
        );
    }
    assert!(
        cards::card_of(ctx, admin.id)
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        cards::bylines(ctx, &[admin.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    // A linked card whose owner was changed raw is not served as the new owner's either.
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, true, json!({})).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_some()
    );
    let stored = ctx.entities.get_raw(id).await.expect("row");
    let mut moved = stored.data();
    moved.owner_id = Some(admin.id);
    raw_writer(ctx)
        .update(
            id,
            stored.revision_id,
            moved,
            RevisionMeta::new(None, "Moved"),
        )
        .await
        .expect("a raw write");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none(),
        "a card whose owner is not its link's account is nobody's"
    );
}

// ---------------------------------------------------------------------------------------
// Who sees what
// ---------------------------------------------------------------------------------------

/// Exploit: a visitor reads a card the site never made public, a field kept for the account,
/// or the card of a blocked account. Each audience sees exactly its fields.
#[corlith_db::test]
async fn a_card_is_seen_only_by_its_audiences(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "viewer", &["user.view"], false).await;
    let ada = user(ctx, "ada", &[]).await;
    let viewer = user(ctx, "vera", &["viewer"]).await;
    let other = user(ctx, "otto", &[]).await;
    let id = own_card(
        ctx,
        &ada,
        true,
        json!({
            "biography": { "value": "Public words.", "format": "plain" },
            "links": ["https://example.org/ada"],
        }),
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let own = principal(ctx, Some(&ada)).await;
    let staff = principal(ctx, Some(&viewer)).await;
    let stranger = principal(ctx, Some(&other)).await;
    // Nothing is public by default, whatever the account chose.
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        cards::seen(ctx, &stranger, id)
            .await
            .expect("reads")
            .is_none()
    );
    assert_eq!(
        field_names(&cards::seen(ctx, &own, id).await.expect("reads")),
        ["biography", "links"]
    );
    // Every field is the account's own by default: people viewers see none of them.
    assert!(
        field_names(&cards::seen(ctx, &staff, id).await.expect("reads")).is_empty(),
        "a field kept for the account is not shown to people viewers"
    );
    set_settings(
        ctx,
        Pages::Chosen,
        false,
        &[
            ("biography", Audience::Public),
            ("links", Audience::Administrators),
        ],
    )
    .await;
    // The account agrees to the new terms by saving its card under them (eighteenth review
    // J3: `widening_an_audience_does_not_publish_values_saved_before`).
    own_card(
        ctx,
        &ada,
        true,
        json!({
            "biography": { "value": "Public words.", "format": "plain" },
            "links": ["https://example.org/ada"],
        }),
    )
    .await;
    assert_eq!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")),
        ["biography"]
    );
    assert_eq!(
        field_names(&cards::seen(ctx, &staff, id).await.expect("reads")),
        ["biography", "links"]
    );
    // An account that turns its card off is private again.
    own_card(ctx, &ada, false, json!({})).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    own_card(ctx, &ada, true, json!({})).await;
    // A blocked account's card is gone for everyone but people administrators.
    governance::set_user_status(ctx, &Actor::testing_operator(), ada.id, UserStatus::Blocked)
        .await
        .expect("blocks");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    assert!(
        cards::seen(ctx, &staff, id).await.expect("reads").is_some(),
        "people viewers still see it in the admin"
    );
}

/// `authors`: a card is public once its account has content visitors may view, and only
/// then; bylines name the card, never the username.
#[corlith_db::test]
async fn authors_cards_are_public_through_their_published_content(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada_login", &[]).await;
    set_settings(ctx, Pages::Authors, true, &[]).await;
    // Saved under `authors`, shown (eighteenth review J3: an account agrees under the mode).
    let id = own_card(ctx, &ada, true, json!({})).await;
    let anonymous = principal(ctx, None).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    let mut data = EntityData::new("Hello").published(true);
    data.owner_id = Some(ada.id);
    ctx.entities
        .create(
            NewEntity::new(name("content"), name("article"), data),
            RevisionMeta::new(Some(ada.id), "Created"),
        )
        .await
        .expect("article");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_some()
    );
    let bylines = cards::bylines(ctx, &[ada.id]).await.expect("bylines");
    let byline = bylines.get(&ada.id).expect("a byline");
    assert_eq!(byline.name, "Ada L.");
    assert_eq!(byline.url, cards::page_path(id));
    assert!(!byline.name.contains("ada_login"));
    // Bylines off: nothing names the author, the card page stays.
    set_settings(ctx, Pages::Authors, false, &[]).await;
    assert!(
        cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    // Bylines need public pages.
    assert!(
        cards::save_settings(
            ctx,
            &Actor::testing_operator(),
            CardSettings {
                pages: Pages::Hidden,
                bylines: true,
                fields: Default::default(),
            },
        )
        .await
        .is_err()
    );
}

// ---------------------------------------------------------------------------------------
// Changing cards
// ---------------------------------------------------------------------------------------

/// Exploit: a limited people administrator rewrites the card of an account more privileged
/// than itself (a takeover of its public face), or a stolen session changes someone's card
/// without the step-up. Both are refused; a covered account's card changes, audited.
#[corlith_db::test]
async fn someone_elses_card_changes_under_the_takeover_rule_and_the_step_up(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(
        ctx,
        "people",
        &["user.administer", "user.view", "admin.access"],
        false,
    )
    .await;
    role(ctx, "boss", &[], true).await;
    role(ctx, "powerful", &[cards::CARDS_ADMINISTER], false).await;
    let manager = user(ctx, "manager", &["people"]).await;
    let admin = user(ctx, "boss", &["boss"]).await;
    let mighty = user(ctx, "mighty", &["powerful"]).await;
    let plain = user(ctx, "plain", &[]).await;
    let acting = principal(ctx, Some(&manager)).await;
    // A session that stepped up: the step-up itself, not an exemption (eighteenth review J8).
    let actor = stepped_up(&manager);
    let change = || edit("Renamed by someone else", true, json!({}));
    for target in [&admin, &mighty] {
        let refused = cards::save(ctx, &acting, &actor, target.id, None, change(), None).await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "the takeover rule holds for {}: {refused:?}",
            target.username
        );
        assert!(
            cards::card_of(ctx, target.id)
                .await
                .expect("reads")
                .is_none()
        );
    }
    // A session that has not confirmed it is its account changes nothing.
    let session = Actor::unattended(manager.id).from_origin(
        Origin::testing(corlith_kernel::governance::Bearer::Session, false)
            .with_session("0123456789abcdef".to_owned()),
    );
    let refused = cards::save(ctx, &acting, &session, plain.id, None, change(), None).await;
    match &refused {
        Err(Error::Validation(errors)) => assert!(
            !errors.get(governance::STEP_UP_FIELD).is_empty(),
            "refused for the step-up: {errors:?}"
        ),
        other => panic!("a step-up refusal, got {other:?}"),
    }
    assert!(
        cards::card_of(ctx, plain.id)
            .await
            .expect("reads")
            .is_none()
    );
    // Covered, stepped up: changed and audited.
    let saved = cards::save(ctx, &acting, &actor, plain.id, None, change(), None)
        .await
        .expect("a covered account's card");
    assert_eq!(
        saved.owner_id,
        Some(plain.id),
        "the card stays the account's"
    );
    let audit = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(cards::CARD_CHANGE.name().to_owned()),
            limit: 10,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(audit.total, 2, "attempted and completed");
    let records = serde_json::to_string(&audit).expect("json");
    assert!(
        !records.contains("Renamed by someone else"),
        "the audit names fields, never values: {records}"
    );
    // Without `user.administer`, nobody changes someone else's card.
    let stranger = principal(ctx, Some(&mighty)).await;
    assert!(
        cards::save(
            ctx,
            &stranger,
            &stepped_up(&mighty),
            plain.id,
            Some(saved.revision_id),
            change(),
            None
        )
        .await
        .is_err()
    );
    // One's own needs `cards.edit_own` (granted to every account on install).
    let own = principal(ctx, Some(&plain)).await;
    assert!(own.can(cards::CARDS_EDIT_OWN));
}

/// Deleting an account deletes its card; nothing names it afterwards.
#[corlith_db::test]
async fn a_deleted_accounts_card_is_deleted(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    let id = own_card(ctx, &ada, true, json!({})).await;
    assert!(
        !cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    governance::delete_user(ctx, &Actor::testing_operator(), ada.id)
        .await
        .expect("deletes");
    assert!(matches!(
        ctx.entities.get_raw(id).await,
        Err(Error::NotFound(_))
    ));
    assert!(cards::card_id(ctx, ada.id).await.expect("reads").is_none());
    let anonymous = principal(ctx, None).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
}

/// The card settings are configuration: exported, imported by holders of `cards.administer`,
/// and the cached settings follow an import at once (the import passes the authority gate,
/// whose tag every cached copy carries).
#[corlith_db::test]
async fn card_settings_are_imported_and_their_cached_form_follows(db: Db) {
    use corlith_kernel::config_transfer::{Documents, export_documents};
    let app = app(db).await;
    let ctx = app.context();
    assert_eq!(
        cards::settings(ctx).await.expect("settings").pages,
        Pages::Hidden
    );
    let mut all = export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    all.insert(
        cards::SETTINGS_DOCUMENT.to_owned(),
        json!({ "pages": "chosen", "bylines": true, "fields": {} }),
    );
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    let documents = Documents::from_dir(dir.path()).expect("documents");
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("imports");
    let settings = cards::settings(ctx).await.expect("settings");
    assert_eq!((settings.pages, settings.bylines), (Pages::Chosen, true));
    // Settings that make no sense are refused on import as on save.
    let mut all = export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    all.insert(
        cards::SETTINGS_DOCUMENT.to_owned(),
        json!({ "pages": "hidden", "bylines": true }),
    );
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    let documents = Documents::from_dir(dir.path()).expect("documents");
    assert!(
        governance::import_config(ctx, &Actor::testing_operator(), documents, false)
            .await
            .is_err()
    );
}

// ---------------------------------------------------------------------------------------
// Eighteenth review
// ---------------------------------------------------------------------------------------

/// A people administrator and the covered account it acts on.
async fn people_manager(ctx: &AppContext) -> (User, Principal, Actor) {
    role(
        ctx,
        "people",
        &["user.administer", "user.view", "admin.access"],
        false,
    )
    .await;
    let manager = user(ctx, "manager", &["people"]).await;
    let acting = principal(ctx, Some(&manager)).await;
    let actor = stepped_up(&manager);
    (manager, acting, actor)
}

/// J2. Exploit: a people administrator turns on the card of a colleague who chose to stay
/// private, and renames its byline. Only the account turns its card on; an administrator may
/// turn it off, and renaming a card that is on turns it off.
#[corlith_db::test]
async fn attack_an_administrator_cannot_turn_on_someone_elses_card(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    let (_, acting, actor) = people_manager(ctx).await;
    let plain = user(ctx, "plain", &[]).await;
    let anonymous = principal(ctx, None).await;
    // A card the administrator creates is not on, whatever it asks.
    let made = cards::save(
        ctx,
        &acting,
        &actor,
        plain.id,
        None,
        edit("Made for you", true, json!({})),
        None,
    )
    .await
    .expect("a covered account's card");
    assert!(!made.status, "an administrator does not turn a card on");
    // The account kept it off; the administrator cannot turn it on.
    let id = own_card(ctx, &plain, false, json!({})).await;
    let stored = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("card");
    let saved = cards::save(
        ctx,
        &acting,
        &actor,
        plain.id,
        Some(stored.revision_id),
        edit("Ada L.", true, json!({})),
        None,
    )
    .await
    .expect("saved");
    assert!(!saved.status, "still off");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    // The account turns it on; the administrator renaming it turns it off.
    own_card(ctx, &plain, true, json!({})).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_some()
    );
    let stored = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("card");
    let renamed = cards::save(
        ctx,
        &acting,
        &actor,
        plain.id,
        Some(stored.revision_id),
        edit("Editor (new address: elsewhere)", true, json!({})),
        None,
    )
    .await
    .expect("renamed");
    assert!(!renamed.status, "renaming a shown card turns it off");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    assert!(
        cards::bylines(ctx, &[plain.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    // An administrator may turn a shown card off without renaming it.
    own_card(ctx, &plain, true, json!({})).await;
    let stored = cards::card_of(ctx, plain.id)
        .await
        .expect("reads")
        .expect("card");
    let hidden = cards::save(
        ctx,
        &acting,
        &actor,
        plain.id,
        Some(stored.revision_id),
        edit("Ada L.", false, json!({})),
        None,
    )
    .await
    .expect("hidden");
    assert!(!hidden.status);
}

/// J3. Exploit: an account fills in its card while the site keeps cards private; an
/// administrator later makes cards public and the biography public. Nothing the account
/// typed is shown until it saves its card under the new terms; the narrower terms it was
/// shown are what it agreed to.
#[corlith_db::test]
async fn widening_an_audience_does_not_publish_values_saved_before(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "viewer", &["user.view"], false).await;
    let viewer = user(ctx, "vera", &["viewer"]).await;
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(
        ctx,
        &ada,
        true,
        json!({ "biography": { "value": "Private words.", "format": "plain" } }),
    )
    .await;
    set_settings(
        ctx,
        Pages::Chosen,
        true,
        &[("biography", Audience::Public), ("links", Audience::Public)],
    )
    .await;
    let anonymous = principal(ctx, None).await;
    let staff = principal(ctx, Some(&viewer)).await;
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none(),
        "the card is not public before its account agrees"
    );
    assert!(
        cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    assert!(
        field_names(&cards::seen(ctx, &staff, id).await.expect("reads")).is_empty(),
        "nor are its fields widened for people viewers"
    );
    let (_, consent) = cards::card_with_consent(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    assert!(consent.behind(
        &cards::settings(ctx).await.expect("settings"),
        &cards::subtype(ctx).await.expect("subtype")
    ));
    // The account saves with the form it was shown before the change: what it agreed to is
    // the narrower of both, so still nothing is public.
    let principal_ada = principal(ctx, Some(&ada)).await;
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    cards::save(
        ctx,
        &principal_ada,
        &Actor::unattended(ada.id),
        ada.id,
        Some(stored.revision_id),
        edit(
            "Ada L.",
            true,
            json!({ "biography": { "value": "Private words.", "format": "plain" } }),
        ),
        Some(cards::Consent::default()),
    )
    .await
    .expect("saved");
    assert!(
        cards::seen(ctx, &anonymous, id)
            .await
            .expect("reads")
            .is_none()
    );
    // Saved under the new terms: shown as they say.
    own_card(
        ctx,
        &ada,
        true,
        json!({ "biography": { "value": "Now public.", "format": "plain" } }),
    )
    .await;
    assert_eq!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")),
        ["biography"]
    );
    // Narrowing applies at once; values saved under the narrower terms wait for the account
    // when the settings widen again.
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    assert!(field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")).is_empty());
    own_card(
        ctx,
        &ada,
        true,
        json!({ "biography": { "value": "Typed while private.", "format": "plain" } }),
    )
    .await;
    set_settings(ctx, Pages::Chosen, true, &[("biography", Audience::Public)]).await;
    assert!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")).is_empty(),
        "values saved under narrower terms stay narrow"
    );
}

/// J3. Exploit: a site switches to `authors`; every author's card — display names typed
/// under "cards are private" — goes public with no opt-out. A card saved before is public
/// only once its account saves it under `authors`, and an account may keep it off.
#[corlith_db::test]
async fn authors_mode_does_not_publish_a_card_its_account_kept_private(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let bob = user(ctx, "bob", &[]).await;
    let ada_card = own_card(ctx, &ada, true, json!({})).await;
    for owner in [&ada, &bob] {
        let mut data = EntityData::new("Hello").published(true);
        data.owner_id = Some(owner.id);
        ctx.entities
            .create(
                NewEntity::new(name("content"), name("article"), data),
                RevisionMeta::new(Some(owner.id), "Created"),
            )
            .await
            .expect("article");
    }
    set_settings(ctx, Pages::Authors, true, &[]).await;
    let anonymous = principal(ctx, None).await;
    assert!(
        cards::seen(ctx, &anonymous, ada_card)
            .await
            .expect("reads")
            .is_none(),
        "saved while cards were private: not public"
    );
    assert!(
        cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
    // An author that opts out under `authors` stays private.
    let bob_card = own_card(ctx, &bob, false, json!({})).await;
    assert!(
        cards::seen(ctx, &anonymous, bob_card)
            .await
            .expect("reads")
            .is_none()
    );
    // One that agrees is public.
    own_card(ctx, &ada, true, json!({})).await;
    assert!(
        cards::seen(ctx, &anonymous, ada_card)
            .await
            .expect("reads")
            .is_some()
    );
    assert!(
        !cards::bylines(ctx, &[ada.id])
            .await
            .expect("bylines")
            .is_empty()
    );
}

/// J4. Exploit: any account loops saving its own card, flushing every cached public page
/// on every instance and growing revisions without bound. A save of a card no public page
/// shows moves no shared change counter; own saves are limited; revisions are bounded.
#[corlith_db::test]
async fn own_card_saves_are_rate_limited_and_private_saves_flush_nothing(db: Db) {
    let app = still_app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, false, json!({})).await;
    let before = epoch(ctx).await;
    own_card(
        ctx,
        &ada,
        false,
        json!({ "links": ["https://example.org/a"] }),
    )
    .await;
    assert_eq!(
        epoch(ctx).await,
        before,
        "a private card's save flushes nothing"
    );
    // A card that becomes public does move it (its page and bylines change).
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    let before = epoch(ctx).await;
    own_card(ctx, &ada, true, json!({})).await;
    assert!(
        epoch(ctx).await > before,
        "a public card's save moves the counter"
    );
    // Revisions are bounded.
    let revisions = ctx.entities.revisions(id).await.expect("revisions").len();
    assert!(
        revisions <= cards::KEPT_REVISIONS,
        "{revisions} revisions kept"
    );
    // The limit: a burst, then refusals.
    let owner = principal(ctx, Some(&ada)).await;
    let mut refused = None;
    for _ in 0..=(cards::SAVE_BURST as usize) {
        let stored = cards::card_of(ctx, ada.id)
            .await
            .expect("reads")
            .expect("card");
        let agreed = terms(ctx).await;
        if let Err(error) = cards::save(
            ctx,
            &owner,
            &Actor::unattended(ada.id),
            ada.id,
            Some(stored.revision_id),
            edit("Ada L.", true, json!({})),
            Some(agreed),
        )
        .await
        {
            refused = Some(error);
            break;
        }
    }
    // The refusal is the limit's own (keyed `title`, its message), not another validation
    // failure (nineteenth review, part 4).
    let throttled =
        corlith_core::Text::from(corlith_core::msg!("kernel-cards-throttled")).current();
    match &refused {
        Some(Error::Validation(errors)) => assert!(
            errors
                .get("title")
                .iter()
                .any(|message| *message == throttled),
            "own saves are limited: {errors:?}"
        ),
        other => panic!("own saves are limited: {other:?}"),
    }
    let revisions = ctx.entities.revisions(id).await.expect("revisions").len();
    assert!(
        revisions <= cards::KEPT_REVISIONS,
        "{revisions} revisions kept"
    );
    // Trimming kept the revision the card shows (nineteenth review K5).
    let card = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    ctx.entities
        .get_revision(card.revision_id)
        .await
        .expect("the current revision is kept");
}

/// J5. Exploit: with open registration, anyone makes an account and publishes a page on the
/// site's origin. Turning one's card on needs `cards.publish_own`, granted to nobody on
/// install; card pages are never indexed (admin `cards` tests).
#[corlith_db::test]
async fn a_self_registered_account_cannot_publish_a_card_without_permission(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = app.context();
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    let newcomer = user(ctx, "newcomer", &[]).await;
    let own = principal(ctx, Some(&newcomer)).await;
    assert!(own.can(cards::CARDS_EDIT_OWN));
    assert!(!own.can(cards::CARDS_PUBLISH_OWN));
    let agreed = terms(ctx).await;
    let refused = cards::save(
        ctx,
        &own,
        &Actor::unattended(newcomer.id),
        newcomer.id,
        None,
        edit("Site Administrator", true, json!({})),
        Some(agreed.clone()),
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    // A private card is still the account's to fill in.
    cards::save(
        ctx,
        &own,
        &Actor::unattended(newcomer.id),
        newcomer.id,
        None,
        edit("Newcomer", false, json!({})),
        Some(agreed),
    )
    .await
    .expect("a private card");
    assert!(
        cards::bylines(ctx, &[newcomer.id])
            .await
            .expect("bylines")
            .is_empty()
    );
}

/// J6. Exploit (no attacker needed): a site re-imports configuration it exported before
/// cards existed (no card subtype), and the fixed card subtype is deleted with every card form
/// and page after it. An import that lacks the subtype keeps it; nothing deletes it.
#[corlith_db::test]
async fn an_import_without_the_card_subtype_keeps_it(db: Db) {
    use corlith_kernel::config_transfer::{Documents, export_documents};
    let app = app(db).await;
    let ctx = app.context();
    let card_document = Subtype::config_name(&name(cards::CARD), &name(cards::CARD));
    let mut all = export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    assert!(
        all.remove(&card_document).is_some(),
        "exported with the subtype"
    );
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    let documents = Documents::from_dir(dir.path()).expect("documents");
    governance::import_config(ctx, &Actor::testing_operator(), documents, false)
        .await
        .expect("an export from before cards imports cleanly");
    cards::subtype(ctx).await.expect("the card subtype is kept");
    assert!(
        ctx.config.delete(&card_document).await.is_err(),
        "no document delete removes it either"
    );
    cards::subtype(ctx).await.expect("the card subtype is kept");
}

/// J7. Exploit: a deleted person's biography and portrait stay in the database (a failed
/// delete, or a first save that lost to a deletion). The account's link goes in the same
/// commit as the account, and the sweep deletes every card row no link names.
#[corlith_db::test]
async fn an_unlinked_card_is_swept_and_a_deleted_accounts_link_goes_with_it(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, false, json!({})).await;
    governance::delete_user(ctx, &Actor::testing_operator(), ada.id)
        .await
        .expect("deletes");
    assert!(cards::card_id(ctx, ada.id).await.expect("reads").is_none());
    assert!(matches!(
        ctx.entities.get_raw(id).await,
        Err(Error::NotFound(_))
    ));
    // A card row no link names (a lost first save, a failed delete), old enough.
    let mut data = EntityData::new("Left behind");
    data.owner_id = Some(ada.id);
    let orphan = raw_writer(ctx)
        .create(
            NewEntity::new(name(cards::CARD), name(cards::CARD), data),
            RevisionMeta::new(None, "Created"),
        )
        .await
        .expect("a raw write");
    let fresh = cards::sweep(ctx).await.expect("sweeps");
    assert_eq!(fresh, 0, "a first save in progress is left alone");
    let old =
        corlith_db::Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::hours(1))
            .expect("timestamp");
    ctx.db
        .execute(
            &corlith_db::sea_query::Query::update()
                .table("entities")
                .value("created_at", old)
                .and_where(corlith_db::sea_query::ExprTrait::eq(
                    corlith_db::sea_query::Expr::col("id"),
                    orphan.id,
                ))
                .to_owned(),
        )
        .await
        .expect("aged");
    assert_eq!(cards::sweep(ctx).await.expect("sweeps"), 1);
    assert_eq!(card_rows(ctx).await, 0);
    // A blocked account gets no new card (the check before the save; the one where the link is
    // written: `bf2_only_an_active_account_reads_and_changes_its_card`).
    let bob = user(ctx, "bob", &[]).await;
    governance::set_user_status(ctx, &Actor::testing_operator(), bob.id, UserStatus::Blocked)
        .await
        .expect("blocks");
    let bob_principal = principal(ctx, Some(&bob)).await;
    assert!(
        cards::save(
            ctx,
            &bob_principal,
            &Actor::unattended(bob.id),
            bob.id,
            None,
            edit("Bob", false, json!({})),
            None,
        )
        .await
        .is_err()
    );
    assert_eq!(card_rows(ctx).await, 0);
}

/// J9. Exploit: a token its owner scoped to reading published content, handed to a third
/// party, reads the owner's private card fields. The account's own reach needs
/// `cards.edit_own` in what the token may do.
#[corlith_db::test]
async fn a_scoped_token_does_not_read_its_owners_private_card_fields(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(
        ctx,
        &ada,
        false,
        json!({ "biography": { "value": "Only mine.", "format": "plain" } }),
    )
    .await;
    let owner = principal(ctx, Some(&ada)).await;
    let declared: Vec<String> = ctx.permissions.all().into_iter().map(|p| p.id).collect();
    let scoped = corlith_api::token::effective_principal(
        &owner,
        Some(&["content.view_published".to_owned()]),
        &declared,
    )
    .expect("a token principal");
    assert!(
        cards::seen(ctx, &scoped, id)
            .await
            .expect("reads")
            .is_none(),
        "a scoped token reads none of its owner's private card"
    );
    let unscoped = corlith_api::token::effective_principal(&owner, None, &declared)
        .expect("a token principal");
    assert_eq!(
        field_names(&cards::seen(ctx, &unscoped, id).await.expect("reads")),
        ["biography"]
    );
}

// ---------------------------------------------------------------------------------------
// Nineteenth review
// ---------------------------------------------------------------------------------------

/// A field of `content.article` named `pin`, referencing `target_type`.
fn reference_field(target_type: &str) -> FieldDefinition {
    FieldDefinition::new(name("pin"), "Pin", name("entity_reference"))
        .settings(json!({ "target_type": target_type, "on_delete": "restrict" }))
}

/// K3. Exploit: a site builder (or an import) adds a reference field targeting `card`; a raw
/// writer's reference then pins a deleted person's card against deletion (`restrict`), or makes
/// deleting an account delete content (`cascade`). No field may target a closed type — on the
/// structure path, on import — and a reference value pointing at a card is refused whoever
/// writes it, even through a field stored before this rule.
#[corlith_db::test]
async fn no_reference_field_may_target_cards(db: Db) {
    use corlith_kernel::config_transfer::{Documents, export_documents};
    let app = app(db).await;
    let ctx = app.context();
    let article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    // The structure path.
    let mut pinned = article.clone();
    pinned.fields.push(reference_field(cards::CARD));
    let refused = ctx
        .entity_access
        .update_subtype(&Actor::testing_operator(), pinned.clone())
        .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    // The import.
    let mut all = export_documents(ctx, &Actor::testing_operator())
        .await
        .expect("export");
    all.insert(
        Subtype::config_name(&name("content"), &name("article")),
        serde_json::to_value(&pinned).expect("json"),
    );
    let dir = tempfile::tempdir().expect("dir");
    for (document, value) in &all {
        std::fs::write(
            dir.path().join(format!("{document}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    let documents = Documents::from_dir(dir.path()).expect("documents");
    let refused =
        governance::import_config(ctx, &Actor::testing_operator(), documents, false).await;
    assert!(refused.is_err(), "an import cannot target cards either");
    // A field stored before the rule (written raw): its values still cannot point at a card.
    ctx.config
        .set(
            &Subtype::config_name(&name("content"), &name("article")),
            &serde_json::to_value(&pinned).expect("json"),
        )
        .await
        .expect("a raw write");
    let ada = user(ctx, "ada", &[]).await;
    let card = own_card(ctx, &ada, true, json!({})).await;
    let mut data = EntityData::new("Pinned").published(true);
    data.fields
        .insert("pin".to_owned(), json!(card.to_string()));
    let refused = ctx
        .entities
        .create(
            NewEntity::new(name("content"), name("article"), data),
            RevisionMeta::new(None, "Created"),
        )
        .await;
    match refused {
        Err(Error::Validation(errors)) => {
            assert!(!errors.get("fields.pin").is_empty(), "{errors:?}")
        }
        other => panic!("a reference to a card is refused: {other:?}"),
    }
    // So the account's deletion still deletes its card.
    governance::delete_user(ctx, &Actor::testing_operator(), ada.id)
        .await
        .expect("deletes");
    assert_eq!(card_rows(ctx).await, 0);
}

/// K3. Every generic entry point that takes an entity type refuses `card` (the core crate's
/// `is_closed_entity_type`): the generic entity service (create, change, delete), entity
/// access for every principal (the administrator flag included), listings and the plugin
/// host. Only the cards module writes cards.
#[corlith_db::test]
async fn generic_entry_points_refuse_cards(db: Db) {
    use corlith_kernel::access::Target;
    use corlith_kernel::host::KernelHost;
    use corlith_plugin::Host;
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "boss", &[], true).await;
    let boss = user(ctx, "boss", &["boss"]).await;
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, true, json!({})).await;
    let card = ctx.entities.get_raw(id).await.expect("row");
    let closed = |result: Result<(), Error>, what: &str| {
        assert!(
            matches!(result, Err(Error::AccessDenied(_))),
            "{what}: {result:?}"
        );
    };
    // The generic entity service.
    let mut data = EntityData::new("Forged").published(true);
    data.owner_id = Some(boss.id);
    closed(
        ctx.entities
            .create(
                NewEntity::new(name(cards::CARD), name(cards::CARD), data),
                RevisionMeta::new(None, "Forged"),
            )
            .await
            .map(drop),
        "create",
    );
    closed(
        ctx.entities
            .edit(
                id,
                card.revision_id,
                RevisionMeta::new(None, "Rewritten"),
                |data| {
                    data.title = "Rewritten".to_owned();
                    Ok(())
                },
            )
            .await
            .map(drop),
        "edit",
    );
    closed(
        ctx.entities
            .update(
                id,
                card.revision_id,
                card.data(),
                RevisionMeta::new(None, "Same"),
            )
            .await
            .map(drop),
        "update",
    );
    closed(ctx.entities.delete(id).await, "delete");
    // Entity access, for the administrator too.
    let admin = principal(ctx, Some(&boss)).await;
    for operation in [
        Operation::View,
        Operation::Update,
        Operation::Delete,
        Operation::Create,
    ] {
        assert!(
            !ctx.entity_access
                .allows(&admin, operation, &Target::entity(&card))
                .await
                .expect("decides"),
            "{operation:?}"
        );
    }
    // Listings.
    let listing = serde_json::from_value(json!({
        "name": "people", "label": "People", "entity_type": cards::CARD,
        "subtypes": [cards::CARD],
        "criteria": { "match": "all", "items": [] },
        "show": { "style": "fields", "fields": [] },
        "page": { "path": "/people", "title": "People" }
    }))
    .expect("listing");
    let refused =
        corlith_kernel::listings::save(ctx, &Actor::testing_operator(), listing, true).await;
    match refused {
        Err(Error::Validation(errors)) => {
            assert!(!errors.get("entity_type").is_empty(), "{errors:?}");
        }
        other => panic!("no listing lists cards: {other:?}"),
    }
    // The plugin host.
    let host = KernelHost::with_access(
        ctx.entities.clone(),
        ctx.config.clone(),
        ctx.kv.clone(),
        Some(ctx.entity_access.clone()),
    );
    assert!(
        host.entity_get(&name("directory"), &name(cards::CARD), &id.to_string())
            .await
            .is_err()
    );
    // The generic translation machinery: no translation of a card can be added, read or
    // shown through it, by anyone — a card's translations are the cards module's own.
    let mut french = corlith_kernel::language::LanguageSettings::default();
    french.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), french)
        .await
        .expect("languages");
    use corlith_kernel::language::translation;
    let forged = translation::add(
        ctx,
        &admin,
        id,
        "fr",
        None,
        edit("Ada (fr)", true, json!({})),
    )
    .await;
    assert!(
        matches!(forged, Err(Error::AccessDenied(_) | Error::NotFound(_))),
        "{forged:?}"
    );
    let forged = ctx
        .entity_access
        .create_translation(&admin, id, "fr", edit("Ada (fr)", true, json!({})))
        .await;
    assert!(
        matches!(forged, Err(Error::AccessDenied(_) | Error::NotFound(_))),
        "{forged:?}"
    );
    assert!(
        translation::shown(ctx, &admin, &card, Some("fr"))
            .await
            .expect("decides")
            .is_none()
    );
    assert!(
        translation::overview(ctx, &admin, id).await.is_err(),
        "no translation overview of a card"
    );
    // Its own translation (made by the account) is no more reachable through them.
    let ada_principal = principal(ctx, Some(&ada)).await;
    let own = cards::save_translation(
        ctx,
        &ada_principal,
        &Actor::unattended(ada.id),
        ada.id,
        "fr",
        None,
        edit("Ada L.", false, json!({})),
    )
    .await
    .expect("the account translates its card");
    for operation in [Operation::View, Operation::Update, Operation::Delete] {
        assert!(
            !ctx.entity_access
                .allows(&admin, operation, &Target::entity(&own))
                .await
                .expect("decides"),
            "{operation:?}"
        );
    }
    closed(
        ctx.entities.delete(own.id).await,
        "delete a card translation",
    );
    assert!(
        host.entity_get(&name("directory"), &name(cards::CARD), &own.id.to_string())
            .await
            .is_err()
    );
    // The card is as it was.
    assert_eq!(ctx.entities.get_raw(id).await.expect("row").title, "Ada L.");
}

/// K4. Exploit (two instances): an account with a public card narrows a field and saves; the
/// edit commits and moves the shared change counter, another instance renders the card under
/// the new counter with the old, wider consent and caches it, and only then is the consent
/// written. The consent is now written in the save's own transaction, before the counter
/// moves: while that write waits (a row lock held here), the counter has not moved.
#[corlith_db::test]
async fn a_narrowing_is_written_before_the_counter_moves(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let app = app(db).await;
    let ctx = app.context();
    set_settings(ctx, Pages::Chosen, true, &[("biography", Audience::Public)]).await;
    let ada = user(ctx, "ada", &[]).await;
    let words = json!({ "biography": { "value": "Call me.", "format": "plain" } });
    let id = own_card(ctx, &ada, true, words.clone()).await;
    let anonymous = principal(ctx, None).await;
    assert_eq!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")),
        ["biography"]
    );
    let owner = principal(ctx, Some(&ada)).await;
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    let before = epoch(ctx).await;
    // Hold the account's link row where row locks exist (SQLite has one writer at a time:
    // nothing can run between a save's statements there).
    let held = if ctx.db.backend() == corlith_db::Backend::Sqlite {
        None
    } else {
        let mut tx = ctx.db.begin_write().await.expect("begins");
        let _: Option<(Uuid,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("card_id")
                    .from(cards::LINKS_TABLE)
                    .and_where(Expr::col("account_id").eq(ada.id))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await
            .expect("holds the link");
        Some(tx)
    };
    let actor = Actor::unattended(ada.id);
    let save = cards::save(
        ctx,
        &owner,
        &actor,
        ada.id,
        Some(stored.revision_id),
        edit("Ada L.", true, words),
        Some(cards::Consent::default()),
    );
    let watch = async {
        let mut moved = false;
        if let Some(tx) = held {
            for _ in 0..30 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if epoch(ctx).await != before {
                    moved = true;
                    break;
                }
            }
            tx.commit().await.expect("releases");
        }
        moved
    };
    let (saved, moved_while_held) = tokio::join!(save, watch);
    saved.expect("saved");
    assert!(
        !moved_while_held,
        "the counter moved before the narrowed consent was written"
    );
    assert!(epoch(ctx).await > before, "the save moved the counter");
    assert!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")).is_empty(),
        "the narrowed field is not public"
    );
}

/// K5. Exploit (clock skew between instances): revisions written with clocks ahead sort above
/// the one the card shows, and trimming by stored time deletes it; the card no longer loads.
/// Trimming never deletes the current revision.
#[corlith_db::test]
async fn trimming_never_deletes_the_current_revision(db: Db) {
    use corlith_db::sea_query::Query;
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, false, json!({})).await;
    // Revisions another instance wrote with a clock a day ahead (later times, later ids).
    let ahead = chrono::Utc::now() + chrono::TimeDelta::days(1);
    for n in 0..(cards::KEPT_REVISIONS as u32 + 1) {
        let at = ahead + chrono::TimeDelta::seconds(i64::from(n));
        let revision = Uuid::new_v7(uuid::Timestamp::from_unix(
            uuid::NoContext,
            u64::try_from(at.timestamp()).expect("after 1970"),
            0,
        ));
        ctx.db
            .execute(
                &Query::insert()
                    .into_table("entity_revisions")
                    .columns([
                        "id",
                        "entity_id",
                        "title",
                        "status",
                        "fields",
                        "log",
                        "created_at",
                    ])
                    .values_panic([
                        revision.into(),
                        id.into(),
                        "Ahead".into(),
                        false.into(),
                        json!({}).into(),
                        "".into(),
                        corlith_db::Timestamp::from_datetime(at)
                            .expect("timestamp")
                            .into(),
                    ])
                    .to_owned(),
            )
            .await
            .expect("a revision from a clock ahead");
    }
    own_card(
        ctx,
        &ada,
        false,
        json!({ "links": ["https://example.org/a"] }),
    )
    .await;
    let card = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    ctx.entities
        .get_revision(card.revision_id)
        .await
        .expect("the current revision is kept");
    let revisions = ctx.entities.revisions(id).await.expect("revisions").len();
    assert!(
        revisions <= cards::KEPT_REVISIONS,
        "{revisions} revisions kept"
    );
}

// ---------------------------------------------------------------------------------------
// Sixty-fifth review
// ---------------------------------------------------------------------------------------

/// A real picture.
const PICTURE: &[u8] = include_bytes!("../../corlith-media/tests/fixtures/phone.jpg");

async fn upload(
    ctx: &AppContext,
    uploader: &Principal,
    visibility: corlith_media::Visibility,
) -> corlith_media::FileRecord {
    ctx.media
        .upload(
            ctx,
            uploader,
            &Actor::principal(uploader),
            None,
            corlith_kernel::media::NewUpload {
                filename: "me.jpg".to_owned(),
                declared_type: None,
                visibility,
            },
            PICTURE,
        )
        .await
        .expect("uploaded")
}

/// Take `permission` from every account.
async fn withdraw(ctx: &AppContext, permission: &str) {
    let granted = ctx
        .roles
        .permissions_of(corlith_auth::AUTHENTICATED_ROLE)
        .await
        .expect("grants");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            corlith_auth::AUTHENTICATED_ROLE,
            granted
                .iter()
                .map(String::as_str)
                .filter(|held| *held != permission),
        )
        .await
        .expect("withdrawn");
}

/// BF1. Whoever sees a picture on a card sees it there: nothing signed is made of it for them
/// (a preview's file list leaves it out), field access hides the file with the field, and a
/// public file stored before cards took private ones only is kept, but no other is taken.
#[corlith_db::test]
async fn bf1_a_file_seen_through_a_card_is_seen_there_only(db: Db) {
    use corlith_kernel::media::{MEDIA_UPLOAD, ViewRight};
    use corlith_media::Visibility;
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "portraits", &[MEDIA_UPLOAD], false).await;
    set_settings(ctx, Pages::Chosen, true, &[("portrait", Audience::Public)]).await;
    let ada = user(ctx, "ada", &["portraits"]).await;
    let owner = principal(ctx, Some(&ada)).await;
    let anonymous = principal(ctx, None).await;
    let picture = upload(ctx, &owner, Visibility::Private).await;
    let shown = json!({ "portrait": { "file_id": picture.id, "alt": "Ada" } });
    let id = own_card(ctx, &ada, true, shown.clone()).await;
    let right = |who: Principal| {
        let picture = picture.clone();
        async move {
            ctx.media
                .view_right(ctx, &who, &picture)
                .await
                .expect("decided")
        }
    };
    assert_eq!(right(anonymous.clone()).await, Some(ViewRight::Card));
    assert_eq!(right(owner.clone()).await, Some(ViewRight::File));
    let subtype = cards::subtype(ctx).await.expect("subtype");
    let Value::Object(fields) = shown.clone() else {
        unreachable!()
    };
    let listed = ctx
        .media
        .page_media(&subtype, &fields)
        .await
        .expect("page media");
    assert!(
        !listed.private,
        "a card's files keep no page from being cached: each request asks the card"
    );
    assert_eq!(listed.files.len(), 1);
    let previewable = ctx
        .media
        .previewable(ctx, &anonymous, &subtype, None, listed.files)
        .await
        .expect("checked");
    assert!(previewable.is_empty(), "{previewable:?}");
    // Hidden by field access: the file with the field.
    ctx.hooks.register(
        "entity.card.view_fields",
        "probe",
        0,
        handler_fn(|payload: Value| async move {
            Ok(
                if payload["context"]["permissions"]
                    .as_array()
                    .is_some_and(|held| held.iter().any(|p| p == cards::CARDS_EDIT_OWN))
                {
                    json!({ "hidden": [] })
                } else {
                    json!({ "hidden": ["portrait"] })
                },
            )
        }),
    );
    assert!(
        field_names(&cards::seen(ctx, &anonymous, id).await.expect("reads")).is_empty(),
        "field access hides the field"
    );
    assert_eq!(right(anonymous).await, None);
    // A public file a card holds from before stays; a new one is refused.
    let public = upload(ctx, &owner, Visibility::Public).await;
    let holding = json!({ "portrait": { "file_id": public.id, "alt": "Ada" } });
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    let agreed = terms(ctx).await;
    let actor = owner_actor(&ada);
    let save = |revision: Uuid| {
        cards::save(
            ctx,
            &owner,
            &actor,
            ada.id,
            Some(revision),
            edit("Ada L.", true, holding.clone()),
            Some(agreed.clone()),
        )
    };
    match save(stored.revision_id).await {
        Err(Error::Validation(errors)) => {
            assert!(!errors.get("fields.portrait").is_empty(), "{errors:?}");
        }
        other => panic!("a public file is refused: {other:?}"),
    }
    let Value::Object(before) = holding.clone() else {
        unreachable!()
    };
    let old = corlith_kernel::text::as_author(
        &owner,
        raw_writer(ctx).edit(
            id,
            stored.revision_id,
            RevisionMeta::new(Some(ada.id), "Before"),
            move |data| {
                data.fields = before;
                Ok(())
            },
        ),
    )
    .await
    .expect("stored before");
    save(old.revision_id).await.expect("kept");
}

fn owner_actor(account: &User) -> Actor {
    Actor::unattended(account.id)
}

/// BF2 (J3's invariant). Exploit: an account's save claims it agreed to more than its form
/// offers, so that a later widening of the settings publishes what it typed while the field was
/// narrower. What is recorded is what both the form and the save say.
#[corlith_db::test]
async fn bf2_a_save_agrees_to_no_more_than_the_form_offers(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    set_settings(
        ctx,
        Pages::Chosen,
        true,
        &[("biography", Audience::Administrators)],
    )
    .await;
    let ada = user(ctx, "ada", &[]).await;
    let owner = principal(ctx, Some(&ada)).await;
    let claimed = cards::Consent {
        pages: Pages::Chosen,
        fields: [
            ("biography".to_owned(), Audience::Public),
            ("links".to_owned(), Audience::Public),
        ]
        .into(),
    };
    let card = cards::save(
        ctx,
        &owner,
        &owner_actor(&ada),
        ada.id,
        None,
        edit(
            "Ada L.",
            true,
            json!({ "links": ["https://example.org/a"] }),
        ),
        Some(claimed),
    )
    .await
    .expect("saved");
    let (_, recorded) = cards::card_with_consent(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    assert_eq!(recorded, terms(ctx).await, "what the form offers, no more");
    set_settings(
        ctx,
        Pages::Chosen,
        true,
        &[("biography", Audience::Public), ("links", Audience::Public)],
    )
    .await;
    let anonymous = principal(ctx, None).await;
    assert!(
        field_names(&cards::seen(ctx, &anonymous, card.id).await.expect("reads")).is_empty(),
        "the widened fields wait for the account"
    );
}

/// BF2. A card changes, and is its account's own to read, only while the account is active: with
/// a principal resolved before the block, for a card that exists already, and for a first save
/// that a block overtakes after its first check (decided where the link is written).
#[corlith_db::test]
async fn bf2_only_an_active_account_reads_and_changes_its_card(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let id = own_card(ctx, &ada, false, json!({})).await;
    let owner = principal(ctx, Some(&ada)).await;
    assert!(cards::seen(ctx, &owner, id).await.expect("reads").is_some());
    governance::set_user_status(ctx, &Actor::testing_operator(), ada.id, UserStatus::Blocked)
        .await
        .expect("blocks");
    assert!(
        cards::seen(ctx, &owner, id).await.expect("reads").is_none(),
        "a blocked account does not read its own card"
    );
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    let refused = cards::save(
        ctx,
        &owner,
        &owner_actor(&ada),
        ada.id,
        Some(stored.revision_id),
        edit("Still here", false, json!({})),
        None,
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    // Bob is blocked while his first save is being checked.
    let bob = user(ctx, "bob", &[]).await;
    let (context, bob_id) = (ctx.clone(), bob.id);
    ctx.hooks.register(
        "entity.card.validate",
        "probe",
        0,
        handler_fn(move |payload: Value| {
            let context = context.clone();
            async move {
                governance::set_user_status(
                    &context,
                    &Actor::testing_operator(),
                    bob_id,
                    UserStatus::Blocked,
                )
                .await?;
                Ok(payload)
            }
        }),
    );
    let bobs = principal(ctx, Some(&bob)).await;
    let refused = cards::save(
        ctx,
        &bobs,
        &owner_actor(&bob),
        bob.id,
        None,
        edit("Bob", false, json!({})),
        None,
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert!(cards::card_id(ctx, bob.id).await.expect("reads").is_none());
    assert_eq!(card_rows(ctx).await, 1, "nothing of the lost save stays");
}

/// BF2. The module itself asks who may change a card and the card settings, whatever its callers
/// asked: one's own card needs `cards.edit_own`, someone else's `user.administer`, the settings
/// `cards.administer`.
#[corlith_db::test]
async fn bf2_the_module_asks_for_each_permission_itself(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let ada = user(ctx, "ada", &[]).await;
    let bob = user(ctx, "bob", &[]).await;
    let id = own_card(ctx, &ada, false, json!({})).await;
    withdraw(ctx, cards::CARDS_EDIT_OWN).await;
    let owner = principal(ctx, Some(&ada)).await;
    let stored = ctx.entities.get_raw(id).await.expect("card");
    let mine = cards::save(
        ctx,
        &owner,
        &owner_actor(&ada),
        ada.id,
        Some(stored.revision_id),
        edit("Ada", false, json!({})),
        None,
    )
    .await;
    assert!(matches!(mine, Err(Error::AccessDenied(_))), "{mine:?}");
    // Bob's roles are covered by Ada's (both have none): only the permission refuses her.
    let theirs = cards::save(
        ctx,
        &owner,
        &stepped_up(&ada),
        bob.id,
        None,
        edit("Bob", false, json!({})),
        None,
    )
    .await;
    assert!(matches!(theirs, Err(Error::AccessDenied(_))), "{theirs:?}");
    assert!(
        cards::card_id(ctx, bob.id).await.expect("reads").is_none(),
        "refused before anything is written"
    );
    let settings = cards::save_settings(ctx, &stepped_up(&ada), CardSettings::default()).await;
    assert!(
        matches!(settings, Err(Error::AccessDenied(_))),
        "{settings:?}"
    );
}

/// BF7. Exploit: a byline that reads backwards, spans lines or cannot be told from another by
/// eye because of characters nobody sees. Refused on every way in; names written with joiners
/// (Persian, Indic scripts, emoji) stay possible; a name stored before the rule does not keep
/// its card from being turned off.
#[corlith_db::test]
async fn bf7_display_names_hold_only_what_can_be_seen(db: Db) {
    let app = still_app(db).await;
    let ctx = app.context();
    set_settings(ctx, Pages::Chosen, true, &[]).await;
    role(
        ctx,
        "people",
        &["user.administer", "user.view", "admin.access"],
        false,
    )
    .await;
    let manager = user(ctx, "manager", &["people"]).await;
    let acting = principal(ctx, Some(&manager)).await;
    let title_refused =
        |result: corlith_core::Result<corlith_entity::Entity>, name: &str| match result {
            Err(Error::Validation(errors)) => {
                assert!(!errors.get("title").is_empty(), "{name:?}: {errors:?}");
            }
            other => panic!("{name:?} is refused: {other:?}"),
        };
    let bad = [
        "Ada\u{202e}ecalevoL",
        "Ada\nLovelace",
        "Ada\r\nLovelace",
        "Ada\u{2028}Lovelace",
        "Ada\tLovelace",
        "Ada\u{0}",
        "Ada\u{85}",
        "\u{2067}Ada\u{2069}",
        "Ada\u{200f}",
        "Ada\u{61c}",
        "Ada\u{200b}",
        "\u{200d}\u{200c} ",
    ];
    for (index, name) in bad.iter().enumerate() {
        // An account each: own saves are limited.
        let account = user(ctx, &format!("person{index}"), &[]).await;
        let own = principal(ctx, Some(&account)).await;
        let first = |acting: Principal, actor: Actor| async move {
            cards::save(
                ctx,
                &acting,
                &actor,
                account.id,
                None,
                edit(name, false, json!({})),
                None,
            )
            .await
        };
        title_refused(first(own, owner_actor(&account)).await, name);
        title_refused(first(acting.clone(), stepped_up(&manager)).await, name);
    }
    let ada = user(ctx, "ada", &[]).await;
    let owner = principal(ctx, Some(&ada)).await;
    for name in [
        "\u{639}\u{644}\u{6cc}\u{200c}\u{631}\u{636}\u{627}",
        "Ada \u{1f469}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}",
        "\u{5d0}\u{5d3}\u{5d4}",
    ] {
        let revision = cards::card_of(ctx, ada.id)
            .await
            .expect("reads")
            .map(|card| card.revision_id);
        cards::save(
            ctx,
            &owner,
            &owner_actor(&ada),
            ada.id,
            revision,
            edit(name, true, json!({})),
            Some(terms(ctx).await),
        )
        .await
        .unwrap_or_else(|error| panic!("{name:?} is a name: {error:?}"));
    }
    // Stored before the rule: it can be turned off as it is, not shown again.
    let stored = cards::card_of(ctx, ada.id)
        .await
        .expect("reads")
        .expect("card");
    let old = raw_writer(ctx)
        .edit(
            stored.id,
            stored.revision_id,
            RevisionMeta::new(Some(ada.id), "Before"),
            |data| {
                data.title = "Ada\u{202e}".to_owned();
                Ok(())
            },
        )
        .await
        .expect("stored before");
    let again = cards::save(
        ctx,
        &owner,
        &owner_actor(&ada),
        ada.id,
        Some(old.revision_id),
        edit("Ada\u{202e}", true, json!({})),
        None,
    )
    .await;
    title_refused(again, "an old name, shown again");
    let off = cards::save(
        ctx,
        &acting,
        &stepped_up(&manager),
        ada.id,
        Some(old.revision_id),
        edit("Ada\u{202e}", false, json!({})),
        None,
    )
    .await
    .expect("turned off");
    assert!(!off.status);
}
