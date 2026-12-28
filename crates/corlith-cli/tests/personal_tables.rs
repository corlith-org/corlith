//! Every table is one that `corlith personal export|erase` reaches, one whose rows go with the
//! account, or one that is listed here with the reason why it does neither. The command line knows
//! all modules, so a table nobody thought about fails here.
//!
//! The list is held against the database: a row about a person is put into the tables, and what is
//! left of it after an erasure and after the account is deleted is looked for in every table.

use std::collections::BTreeSet;
use std::path::Path;

use corlith_auth::NewUser;
use corlith_backup::tables::{TABLES, Table, Treat};
use corlith_cli::Environment;
use corlith_core::{Identifier, Settings};
use corlith_db::schema::{Migration, Type};
use corlith_db::transfer::{self, Cell, TableShape};
use corlith_db::{Db, Timestamp};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::site_assistant::personal;
use corlith_kernel::state::{ENTRIES, Keys};
use corlith_mail::{Email, Mailbox};
use serde_json::json;
use uuid::Uuid;

use Stance::{Account, Kept, Nobody, Outside, Reached};

/// What becomes of what a table says of a person.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stance {
    /// An erasure deletes it. Proven here, or by the test named (`file::function`).
    Reached(Option<&'static str>),
    /// An export shows it and an erasure leaves it, for the reason given.
    Kept(&'static str),
    /// It goes when the account is deleted (People), which an erasure does not do.
    Account,
    /// It may say something of a person, and neither shows or deletes it, for the reason given.
    Outside(&'static str),
    /// It says nothing of a person.
    Nobody,
}

const PLUGINS: Option<&str> = Some(
    "corlith-kernel/tests/plugin_personal.rs::erasing_reaches_every_plugin_whether_it_runs_or_not",
);
const RECORDS: Option<&str> = Some(
    "corlith-kernel/tests/plugin_records.rs::what_is_kept_about_a_person_is_exported_and_erased",
);
const VISITORS: Option<&str> =
    Some("corlith-admin/tests/plugin_visitors.rs::nothing_of_a_guest_is_left_after_an_erasure");

const HISTORY: &str = "the site's content and its history belong to the site, and name an author by \
                       the id of the account; whoever may edit takes a person's name out of a text";
const AUDIT: &str =
    "the record of who changed what, a chain that holds only whole, and what waits to get into it";
const DATED: &str = "deletes itself after hours or days, and is no more than a count or a note";
const OWN_ID: &str = "names an account by its id only, which says nothing once that is deleted";
const COPIES: &str = "made from other tables, and made anew when those change";
const SITE: &str =
    "what the site says of itself; an address in it is one the site gives as its own";

/// Every table, in the order of `corlith_backup::tables::TABLES`.
const STANCES: &[(&str, Stance)] = &[
    ("config", Outside(SITE)),
    ("kv", Reached(VISITORS)),
    ("kv_namespaces", Nobody),
    ("entities", Outside(HISTORY)),
    ("entity_revisions", Outside(HISTORY)),
    ("entity_references", Nobody),
    ("entity_pending_references", Nobody),
    ("users", Account),
    ("roles", Nobody),
    ("user_roles", Account),
    ("role_permissions", Nobody),
    ("login_attempts", Outside(DATED)),
    ("user_tokens", Account),
    ("two_step_methods", Account),
    ("two_step_recovery_codes", Account),
    ("two_step_roles", Nobody),
    ("two_step_enrolment_codes", Account),
    ("role_loans", Account),
    ("plugin_state", Outside(SITE)),
    ("governance_lock", Nobody),
    ("authority_audit", Outside(AUDIT)),
    ("plugin_ledger", Outside(AUDIT)),
    ("decision_epoch", Nobody),
    ("content_heads", Nobody),
    ("content_records", Outside(AUDIT)),
    ("entity_keys", Nobody),
    ("import_runs", Nobody),
    (
        "import_records",
        Outside(
            "which page or file of the other site became which here, by its number or its address \
             there: the site's content, whoever it was by",
        ),
    ),
    (
        "import_messages",
        Outside("what an import said of the other site's pages and accounts; goes with the run"),
    ),
    ("jobs", Reached(PLUGINS)),
    ("job_producers", Nobody),
    ("job_queues", Nobody),
    (
        "job_attempts",
        Outside(
            "why a job failed, without its payload's words and without mail addresses in the usual \
             spellings; goes with the job, also when that is erased",
        ),
    ),
    ("job_schedules", Nobody),
    ("job_effects", Nobody),
    ("mail_deliveries", Nobody),
    (
        "mail_suppressions",
        Kept("without it the site would write again to somebody who asked it not to"),
    ),
    ("mail_rate_counters", Outside(DATED)),
    ("cache_entries", Outside(COPIES)),
    ("cache_tags", Nobody),
    ("cache_state", Nobody),
    ("cache_bins", Nobody),
    (
        "files",
        Outside("files of the site's library; one a person sent to a plugin is erased with it"),
    ),
    ("file_references", Nobody),
    ("file_derivatives", Nobody),
    ("file_quota", Outside(OWN_ID)),
    ("file_removals", Nobody),
    ("file_removal_looks", Nobody),
    ("path_aliases", Outside(HISTORY)),
    ("path_redirects", Outside(HISTORY)),
    ("page_metadata", Outside(HISTORY)),
    ("path_write_lock", Nobody),
    ("path_claims", Nobody),
    ("path_follow_ups", Outside(AUDIT)),
    ("api_tokens", Account),
    ("api_token_use", Account),
    ("agents", Outside(OWN_ID)),
    ("agent_use", Outside(OWN_ID)),
    ("approval_requests", Outside(AUDIT)),
    ("site_assistant_conversations", Reached(None)),
    ("api_idempotency", Outside(DATED)),
    ("scheduled_backups", Nobody),
    ("working_copies", Account),
    ("content_preview_links", Account),
    // Links, accounts, tokens, agents and sessions by their ids, for a minute.
    ("content_preview_links_left", Outside(DATED)),
    ("publication_schedule", Outside(OWN_ID)),
    ("entity_translations", Nobody),
    ("search_documents", Outside(COPIES)),
    ("search_terms", Outside(COPIES)),
    ("event_log", Outside(DATED)),
    ("account_cards", Account),
    ("plugin_record_stores", Nobody),
    ("plugin_record_collections", Nobody),
    ("plugin_records", Reached(RECORDS)),
    ("plugin_record_index", Reached(PLUGINS)),
    ("plugin_messages", Reached(PLUGINS)),
    ("plugin_media", Reached(VISITORS)),
    ("plugin_record_words", Reached(RECORDS)),
    ("plugin_uploads", Reached(VISITORS)),
    ("plugin_submissions", Reached(None)),
    (
        "plugin_spent",
        Outside("digests of sign-ins that are over; nobody can be found by one"),
    ),
    ("plugin_file_grants", Reached(None)),
    ("plugin_visit_salts", Nobody),
    ("plugin_content_choices", Nobody),
    ("plugin_content_types", Nobody),
    ("plugin_content_positions", Nobody),
    ("plugin_content_dates", Nobody),
    ("plugin_content_previews", Nobody),
    ("plugin_deliveries", Nobody),
    (
        "plugin_connections",
        Outside("the site's own account at another service, which an administrator connected"),
    ),
    ("plugin_connection_attempts", Reached(None)),
    ("plugin_links", Reached(None)),
    ("plugin_link_uses", Reached(None)),
    (
        "plugin_short_links",
        Outside(
            "the site's own short addresses and where a plugin has them lead, set for everybody",
        ),
    ),
    (
        "plugin_site_rules",
        Outside("what plugins close of the site, by role, path, type or item, never by person"),
    ),
    ("mail_senders", Reached(None)),
    ("plugin_catalogue", Nobody),
];

fn migrations() -> Vec<Migration> {
    Environment::default()
        .builder()
        .migrations()
        .expect("migrations")
}

fn stance(table: &str) -> Option<Stance> {
    STANCES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, stance)| *stance)
}

#[test]
fn every_table_is_exported_and_erased_or_says_why_not() {
    let shapes = transfer::tables(&migrations()).expect("tables");
    let there: BTreeSet<&str> = shapes.iter().map(|shape| shape.name).collect();
    let listed: BTreeSet<&str> = STANCES.iter().map(|(name, _)| *name).collect();
    assert_eq!(listed.len(), STANCES.len(), "a table is listed twice");
    let missing: Vec<_> = there.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "say in this file whether these tables name people, and whether `corlith personal` \
         exports and erases what they say, or why not: {missing:?}"
    );
    let gone: Vec<_> = listed.difference(&there).collect();
    assert!(gone.is_empty(), "no such tables: {gone:?}");
    for (name, stance) in STANCES {
        match stance {
            Outside(why) | Kept(why) => {
                assert!(why.split_whitespace().count() >= 8, "{name}: say why");
            }
            Reached(Some(proof)) => {
                let (file, function) = proof.split_once("::").expect("file::function");
                let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(file);
                let text = std::fs::read_to_string(&file).expect("the file of the proof");
                assert!(
                    text.contains(&format!("async fn {function}(")),
                    "{name}: {proof} is gone"
                );
            }
            // A copy of the site without personal data leaves nothing out of such a table, and
            // does not leave the table out because of what it says of people. (Why a table is
            // begun anew after a restore says nothing of that.)
            Nobody => match class(name) {
                Some(Table::Copied(columns)) => {
                    let personal: Vec<_> = columns
                        .iter()
                        .filter(|(_, treat)| !matches!(treat, Treat::Keep | Treat::Blank))
                        .collect();
                    assert!(personal.is_empty(), "{name} names people: {personal:?}");
                }
                Some(Table::Emptied(why)) => panic!("{name} names people: {why}"),
                Some(Table::Unneeded(_) | Table::Anew(_)) | None => {}
            },
            Reached(None) | Account => {}
        }
        if let Some(Table::Unneeded(why)) = class(name) {
            assert_eq!(*stance, Nobody, "{name} is said to name nobody: {why}");
        }
    }
}

/// What the table `name` is to a backup.
fn class(name: &str) -> Option<Table> {
    let found = TABLES.iter().find(|(table, _)| *table == name);
    found.map(|(_, class)| *class)
}

const ANN: &str = "ann@example.com";
const BOB: &str = "bob@example.com";
const LATER: &str = "ann.later@example.com";

/// A job of the site's own, `kind` in `state`, that carries `payload`.
fn job(kind: &str, state: &str, payload: serde_json::Value) -> Vec<(&'static str, Cell)> {
    vec![
        ("job_type", text(kind)),
        ("state", text(state)),
        ("payload", Cell::Json(payload)),
    ]
}

/// Mail the site itself queued to `to`, as the mailer writes it down.
fn mail(to: &str) -> serde_json::Value {
    let from = Mailbox::parse("site@example.com").expect("an address");
    let email = Email::builder(from)
        .to(Mailbox::parse(to).expect("an address"))
        .subject("Sign in")
        .text("https://example.com/sign-in/secret")
        .build()
        .expect("a message");
    json!({ "email": email, "class": "notice" })
}

/// What the site remembers beside account `id`: its language, what it was told of, and how it likes
/// the Page Designer. Every entry that is kept so by the store's own list is among them.
async fn remember(ctx: &AppContext, id: Uuid) {
    let principal = ctx.access.principal_for(Some(id)).await.expect("Ann");
    let likes = [("grid".to_owned(), json!(true))].into_iter().collect();
    corlith_kernel::design::prefs::set(ctx, &principal, likes)
        .await
        .expect("kept");
    for (namespace, key, value) in [
        ("language", format!("admin:{id}"), json!("en")),
        ("approval_notices", format!("told:{id}"), json!({})),
        ("approval_notices", format!("off:{id}"), json!(true)),
        ("backup_notices", format!("off:{id}"), json!(true)),
    ] {
        let store = ctx
            .kv
            .namespace(Identifier::new(namespace).expect("a name"));
        store.set(&key, &value).await.expect("stored");
    }
    for (namespace, there) in remembered(ctx, id).await {
        assert!(there, "{namespace}: remember something in it here");
    }
}

/// The entries of the store that are kept for each account, and whether there is one for `id`.
async fn remembered(ctx: &AppContext, id: Uuid) -> Vec<(&'static str, bool)> {
    let mut found = Vec::new();
    for entry in ENTRIES {
        if let Keys::OfAccount(prefix) = entry.keys {
            let namespace = Identifier::new(entry.namespace).expect("a name");
            let store = ctx.kv.namespace(namespace);
            let kept = store.get(&format!("{prefix}{id}")).await.expect("read");
            found.push((entry.namespace, kept.is_some()));
        }
    }
    found
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_owned())
}

/// A row of `shape` with `values`, and something harmless in the other columns.
fn row(shape: &TableShape, values: &[(&str, Cell)]) -> transfer::Row {
    let later = Timestamp::saturating(chrono::Utc::now() + chrono::TimeDelta::hours(1));
    let cell = |column: &corlith_db::schema::Column| match column.ty {
        _ if column.nullable => Cell::Null,
        Type::Uuid => Cell::Uuid(Uuid::now_v7()),
        Type::Text { .. } => text("x"),
        Type::Bool => Cell::Bool(false),
        Type::Int => Cell::Int(1),
        Type::BigInt => Cell::BigInt(1),
        Type::Json => Cell::Json(json!({})),
        Type::Timestamp => Cell::Timestamp(later),
    };
    for (name, _) in values {
        assert!(shape.index_of(name).is_some(), "{}.{name}", shape.name);
    }
    shape
        .columns
        .iter()
        .map(|column| {
            let given = values.iter().find(|(name, _)| *name == column.name);
            given.map_or_else(|| cell(column), |(_, cell)| cell.clone())
        })
        .collect()
}

/// The tables with a row that holds `needle`.
async fn naming(db: &Db, needle: &str) -> BTreeSet<&'static str> {
    let mut found = BTreeSet::new();
    let mut tx = db.begin_snapshot().await.expect("begins");
    for shape in transfer::tables(&migrations()).expect("tables") {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let (read, named) = tokio::join!(tx.stream_rows(&shape, sender), async {
            let mut named = false;
            while let Some(batch) = receiver.recv().await {
                named |= batch.iter().any(|row| format!("{row:?}").contains(needle));
            }
            named
        });
        read.expect("reads");
        if named {
            found.insert(shape.name);
        }
    }
    tx.rollback().await.expect("ends");
    found
}

/// A row about Ann in every table that is proven here; then she is erased, then her account is
/// deleted, and each time the whole database is looked through.
#[corlith_db::test]
async fn nothing_names_a_person_but_what_the_list_says(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let mut settings = Settings::default();
    settings.plugins.dir = dir.path().join("plugins");
    settings.storage.files_dir = dir.path().join("files");
    settings.assets.build_dir = dir.path().join("build");
    let env = Environment {
        settings,
        db: Some(db.clone()),
        ..Environment::default()
    };
    let setup = env.setup().await.expect("sets up");
    let ctx = setup.context();
    let operator = Actor::testing_operator();
    let account = NewUser::new("ann", ANN, "correct horse battery staple");
    let ann = ctx
        .users
        .create(&corlith_auth::testing::authorized(), account)
        .await
        .expect("an account")
        .id;
    let holder = text(&format!("account:{ann}"));
    let id = |id: Uuid| Cell::Uuid(id);
    let token = Uuid::now_v7();
    let planted: Vec<(&str, Vec<(&str, Cell)>)> = vec![
        (
            "site_assistant_conversations",
            vec![
                ("account_id", id(ann)),
                ("state", text("ready")),
                ("body", text("{\"said\":[],\"steps\":[],\"holds\":[]}")),
            ],
        ),
        ("plugin_submissions", vec![("holder", holder.clone())]),
        ("plugin_file_grants", vec![("holder", holder)]),
        ("plugin_connection_attempts", vec![("account", id(ann))]),
        (
            "plugin_links",
            vec![
                ("id", text("l")),
                ("address", text("mailto:ann@example.com")),
            ],
        ),
        ("plugin_link_uses", vec![("link", text("l"))]),
        ("mail_senders", vec![("address", text(ANN))]),
        (
            "mail_suppressions",
            vec![("address", text(ANN)), ("reason", text("manual"))],
        ),
        (
            "user_roles",
            vec![("user_id", id(ann)), ("role", text("authenticated"))],
        ),
        (
            "role_loans",
            vec![("user_id", id(ann)), ("role", text("authenticated"))],
        ),
        ("user_tokens", vec![("user_id", id(ann))]),
        // The address she asked to change to: an erasure takes this one of the account's links.
        (
            "user_tokens",
            vec![
                ("user_id", id(ann)),
                ("purpose", text("confirm_address")),
                ("address", text(LATER)),
                ("address_folded", text(LATER)),
            ],
        ),
        // Her request for it, not run yet: found by the address the account has.
        (
            "jobs",
            job(
                "mail.account_request",
                "pending",
                json!({ "kind": {
                    "kind": "address", "account": ann, "credential_epoch": 0,
                    "email": LATER, "of": ANN,
                } }),
            ),
        ),
        ("two_step_methods", vec![("user_id", id(ann))]),
        ("two_step_recovery_codes", vec![("user_id", id(ann))]),
        ("two_step_enrolment_codes", vec![("user_id", id(ann))]),
        ("api_tokens", vec![("id", id(token)), ("user_id", id(ann))]),
        ("api_token_use", vec![("token_id", id(token))]),
        ("working_copies", vec![("account_id", id(ann))]),
        ("content_preview_links", vec![("made_by", id(ann))]),
        ("account_cards", vec![("account_id", id(ann))]),
        // Mail and jobs of the site itself, whatever became of them.
        ("jobs", job("mail.send", "pending", mail(ANN))),
        ("jobs", job("mail.send", "dead", mail(ANN))),
        ("jobs", job("mail.send", "succeeded", mail(ANN))),
        (
            "jobs",
            job(
                "mail.account_request",
                "pending",
                json!({ "kind": { "kind": "password_reset", "email": "Ann@Example.com" } }),
            ),
        ),
        // Work to be done whose last failure says the address.
        (
            "jobs",
            [
                job("search.rebuild", "pending", json!({})),
                vec![("last_error", text(&format!("no answer for {ANN}")))],
            ]
            .concat(),
        ),
        ("jobs", job("mail.send", "pending", mail(BOB))),
    ];
    for (name, stance) in STANCES {
        assert!(
            !matches!(stance, Reached(None) | Account | Kept(_))
                || *name == "users"
                || planted.iter().any(|(table, _)| table == name),
            "{name}: put a row about Ann into it here, or name the test that does"
        );
    }
    let shapes = transfer::tables(&migrations()).expect("tables");
    let mut tx = db.begin().await.expect("begins");
    for (table, values) in &planted {
        let shape = shapes
            .iter()
            .find(|shape| shape.name == *table)
            .expect(table);
        tx.insert_rows(shape, vec![row(shape, values)])
            .await
            .expect(table);
    }
    tx.commit().await.expect("commits");
    remember(ctx, ann).await;
    assert!(naming(&db, &ann.to_string()).await.contains("kv"));

    let export = personal::export(ctx, &operator, ANN)
        .await
        .expect("exports");
    let export = serde_json::to_value(export).expect("JSON");
    for part in ["submissions", "grants", "addresses"] {
        assert_eq!(export[part].as_array().map(Vec::len), Some(1), "{export}");
    }
    assert_eq!(export["addresses"][0]["address"], json!(LATER));
    for part in ["site_assistant", "sender", "no_mail"] {
        assert!(export[part].is_object(), "{part}: {export}");
    }

    let (erased, conversation) = personal::erase(ctx, &operator, ANN).await.expect("erases");
    assert!(erased.is_complete() && conversation, "{erased:?}");
    assert_eq!(
        (erased.messages, erased.jobs, erased.addresses),
        (3, 2, 1),
        "{erased:?}"
    );
    for others in [BOB, "search.rebuild"] {
        assert!(naming(&db, others).await.contains("jobs"), "{others}");
    }
    for (namespace, there) in remembered(ctx, ann).await {
        assert!(!there, "{namespace}: left after an erasure");
    }
    let later = naming(&db, LATER).await;
    assert!(later.is_empty(), "the address that waited: {later:?}");
    let named = |found: BTreeSet<&'static str>| found.into_iter().map(|name| (name, stance(name)));
    let link = naming(&db, "\"l\"").await;
    assert!(
        !link.contains("plugin_links") && !link.contains("plugin_link_uses"),
        "{link:?}"
    );
    for needle in [ANN.to_owned(), ann.to_string()] {
        for (table, stance) in named(naming(&db, &needle).await) {
            assert!(
                matches!(stance, Some(Account | Kept(_) | Outside(_))),
                "{table} still names a person who was erased ({needle}): {stance:?}"
            );
        }
    }

    // Deleting the account is enough for what is kept beside it.
    remember(ctx, ann).await;
    governance::delete_user(ctx, &operator, ann)
        .await
        .expect("deletes the account");
    for (namespace, there) in remembered(ctx, ann).await {
        assert!(!there, "{namespace}: left after the account");
    }
    for needle in [ANN.to_owned(), ann.to_string(), token.to_string()] {
        for (table, stance) in named(naming(&db, &needle).await) {
            assert!(
                matches!(stance, Some(Kept(_) | Outside(_))),
                "{table} still names a person whose account is deleted ({needle}): {stance:?}"
            );
        }
    }
}
