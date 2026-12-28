//! Fifth review, kernel side: exploit tests written before the fixes (each names the
//! finding it proves).
//!
//! * **V5** — entity writes never wait for the authority gate; work that can happen before
//!   the lock does (hashing, compiling, token checks); a subtype rename never deadlocks with
//!   entity saves.
//! * **V7** — page caching is bypassed for any non-kernel read hook at any scope.
//! * **V8** — page-cache keys and entries are bounded and superseded entries are evicted.
//! * **V11** — a job producer reaches only the module it was minted for.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use corlith_auth::{AccountNotice, AccountNotifier, SelfServiceConfig};
use corlith_core::{Error, Identifier};
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_db::{Backend, Db};
use corlith_entity::{EntityData, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::pages::{CacheMetadata, Context, PageRequest};
use corlith_kernel::{App, AppBuilder, AppContext, Module, Registrar};
use corlith_plugin::Package;
use corlith_plugin::testing::example_guest;
use serde_json::{Map, Value, json};

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("identifier")
}

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("app builds")
}

fn article(title: &str) -> NewEntity {
    NewEntity::new(name("content"), name("article"), EntityData::new(title))
}

// ---------------------------------------------------------------------------------------
// V5

/// How long work that must not wait for the gate may take while the gate is held. Work that does
/// wait for it never ends, since the gate is released only afterwards: so this decides nothing
/// about what is found, and leaves a busy machine time.
const WHILE_GATED: Duration = Duration::from_secs(10);

/// V5 exploit: while the authority gate is held (as it is during plugin compilation, password
/// hashing and every other change), an entity save in another task must complete. Today every
/// entity commit updates the gate's own lock row and waits for it. SQLite has one writer at
/// a time (the gate's `BEGIN IMMEDIATE` is that lock), so this is asserted on the server
/// backends; on SQLite the point of the fix is that nothing slow runs under the gate.
#[corlith_db::test]
async fn v5_an_entity_save_does_not_wait_for_the_authority_gate(db: Db) {
    let sqlite = db.backend() == Backend::Sqlite;
    let app = app(db).await;
    let ctx = app.context().clone();
    let lock = ctx.governance.lock().await.expect("the gate");
    // On SQLite the save waits, and is not asserted on.
    let limit = if sqlite {
        Duration::from_millis(200)
    } else {
        WHILE_GATED
    };
    let saving = tokio::time::timeout(limit, {
        let ctx = ctx.clone();
        async move {
            ctx.entities
                .create(article("while gated"), RevisionMeta::default())
                .await
        }
    })
    .await;
    // Release first: a failed assertion must not leave the database locked.
    lock.release().await.expect("released");
    if sqlite {
        return;
    }
    let saved = saving
        .expect("V5: an entity save waited for the authority gate")
        .expect("saved");
    assert_eq!(saved.entity_type, name("content"));
}

/// A notifier that keeps the last notice (to read the token it carries).
#[derive(Debug, Default)]
struct Recorder(std::sync::Mutex<Vec<AccountNotice>>);

#[async_trait]
impl AccountNotifier for Recorder {
    async fn notify(&self, notice: AccountNotice) -> corlith_core::Result<()> {
        self.0.lock().expect("recorder").push(notice);
        Ok(())
    }
}

/// V5 exploit: a reset (or verification) request with a bogus token must be refused before
/// the gate's lock is taken, so a flood of them can neither queue behind the lock nor hold it.
/// With the gate held elsewhere, the refusal still arrives at once.
#[corlith_db::test]
async fn v5_a_bogus_token_never_takes_the_gate(db: Db) {
    let app = app(db).await;
    let ctx = app.context().clone();
    let lock = ctx.governance.lock().await.expect("the gate");
    let refused = tokio::time::timeout(WHILE_GATED, {
        let ctx = ctx.clone();
        async move {
            let reset =
                governance::reset_password(&ctx, "bogus.token", "correct horse battery", None)
                    .await;
            let verify = governance::verify_email(
                &ctx,
                "bogus.token",
                "someone",
                "correct horse battery",
                false,
                None,
            )
            .await;
            (reset, verify)
        }
    })
    .await;
    lock.release().await.expect("released");
    let (reset, verify) =
        refused.expect("V5: a bogus token waited for the authority gate before it was refused");
    assert!(matches!(reset, Err(Error::Validation(_))), "{reset:?}");
    assert!(matches!(verify, Err(Error::Validation(_))), "{verify:?}");
}

/// Ask for a reset link for vera's account and return its token.
async fn reset_token(requesting: &corlith_auth::UserService, recorder: &Recorder) -> String {
    recorder.0.lock().expect("recorder").clear();
    requesting
        .start_password_reset(
            &corlith_auth::testing::authorized(),
            "vera@example.com",
            None,
            None,
        )
        .await
        .expect("requested");
    recorder
        .0
        .lock()
        .expect("recorder")
        .iter()
        .find_map(|notice| match notice {
            AccountNotice::PasswordReset { token, .. } => Some(token.expose().to_owned()),
            _ => None,
        })
        .expect("a reset notice")
}

/// V5 exploit: the password is hashed before the gate's lock is taken, and outside every
/// database write transaction.
///
/// 1. *At the instant the hash starts* (a probe on the hashing, run in the resetting task
///    before anything is computed), the gate must be free: the probe takes it itself, within
///    two seconds. A reset that hashed under its own lock would make the probe wait for that
///    very lock and give up. On SQLite taking the gate is `BEGIN IMMEDIATE`, the database's
///    single writer, so this also proves that no write transaction is open anywhere then.
///    This holds on every backend.
/// 2. *With the gate held elsewhere*, on the server backends a valid reset must already have
///    done its hashing while it waits (hashing is never serialized behind the lock). On SQLite
///    the held gate is the single writer, and a redemption first records its attempt against
///    its budgets (seventh review X3: counted before any hashing), so there it waits for the
///    writer with nothing hashed yet, and hashes once the gate is released.
#[corlith_db::test]
async fn v5_passwords_are_hashed_before_the_gate_is_taken(db: Db) {
    let sqlite = db.backend() == Backend::Sqlite;
    let app = app(db).await;
    let ctx = app.context().clone();
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new("vera", "vera@example.com", "correct horse battery staple"),
        )
        .await
        .expect("user");
    let recorder = Arc::new(Recorder::default());
    let requesting = ctx
        .users
        .clone()
        .with_self_service(SelfServiceConfig::default(), recorder.clone());
    let hashing = ctx.users.config().hashing.clone();
    let hashes = || hashing.stats().hashes;

    // 1. The gate (and on SQLite the writer) is free when the hash starts.
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let gate_free_at_hash: Arc<std::sync::Mutex<Vec<bool>>> = Arc::default();
    let probe: corlith_auth::testing::HashProbe = {
        let governance = ctx.governance.clone();
        let armed = armed.clone();
        let seen = gate_free_at_hash.clone();
        Arc::new(move || {
            let governance = governance.clone();
            let armed = armed.clone();
            let seen = seen.clone();
            Box::pin(async move {
                if !armed.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let free =
                    match tokio::time::timeout(Duration::from_secs(2), governance.lock()).await {
                        Ok(Ok(lock)) => lock.release().await.is_ok(),
                        _ => false,
                    };
                seen.lock().expect("probe record").push(free);
            })
        })
    };
    assert!(hashing.probe_hashes(probe), "the probe is set once");
    let token = reset_token(&requesting, &recorder).await;
    let reset = governance::reset_password(&ctx, &token, "another long passphrase", None).await;
    armed.store(false, std::sync::atomic::Ordering::SeqCst);
    let seen = gate_free_at_hash.lock().expect("probe record").clone();
    assert_eq!(
        seen,
        [true],
        "V5: the reset hashed once, and the gate (on SQLite, the database's writer) was free \
         when it did; `false` means it hashed under a lock"
    );
    assert_eq!(reset.expect("reset").id, user.id);

    // 2. A gate held elsewhere does not hold back the hashing (server backends), and on
    //    SQLite nothing is hashed before the attempt is budgeted.
    let token = reset_token(&requesting, &recorder).await;
    let lock = ctx.governance.lock().await.expect("the gate");
    let before = hashes();
    let resetting = tokio::spawn({
        let ctx = ctx.clone();
        async move { governance::reset_password(&ctx, &token, "yet another passphrase", None).await }
    });
    let mut hashed = false;
    for _ in 0..40 {
        if hashes() > before {
            hashed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    lock.release().await.expect("released");
    let reset = resetting.await.expect("task");
    if sqlite {
        assert!(
            !hashed,
            "X3: on SQLite the attempt is budgeted (a write) before any hashing"
        );
    } else {
        assert!(
            hashed,
            "V5: the password was hashed only once the gate was taken (it would be hashed under the lock)"
        );
    }
    assert_eq!(reset.expect("reset").id, user.id);
    assert_eq!(hashes(), before + 1, "one hash per redemption");
}

/// V5 exploit: a plugin package is compiled before the gate's lock is taken. With the gate
/// held elsewhere, an install must already have compiled the component while it waits.
#[corlith_db::test]
async fn v5_a_plugin_is_compiled_before_the_gate_is_taken(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let app = AppBuilder::testing(db)
        .plugins_dir(dir.path())
        .settings(|settings| settings.plugins.trusted_keys = vec![public])
        .build()
        .await
        .expect("app builds");
    let ctx = app.context().clone();
    let runtime = corlith_kernel::plugins::cached_runtime(dir.path()).expect("the shared runtime");
    let compiled = || {
        runtime
            .compile_cache_stats()
            .map_or(0, |stats| stats.compiled)
    };
    let manifest =
        "id = \"compiler\"\nname = \"Compiler\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n";
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.as_bytes().to_vec(), component).expect("package");
    package.sign(&key);
    let package = package.to_archive().expect("archive");

    let lock = ctx.governance.lock().await.expect("the gate");
    let before = compiled();
    let installing = tokio::spawn({
        let ctx = ctx.clone();
        async move { governance::plugins::install(&ctx, &Actor::testing_operator(), &package).await }
    });
    let mut done = false;
    for _ in 0..100 {
        if compiled() > before {
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    lock.release().await.expect("released");
    let installed = installing.await.expect("task");
    assert!(
        done,
        "V5: the package was compiled only once the gate was taken (it would be compiled under the lock)"
    );
    installed.expect("installed");
}

/// V5 exploit: a subtype rename (a gate operation that writes entities) running beside entity
/// saves never deadlocks: no operation fails with a storage error (a deadlock abort), and
/// everything finishes.
#[corlith_db::test]
async fn v5_a_subtype_rename_beside_entity_saves_never_deadlocks(db: Db) {
    let app = app(db).await;
    let ctx = app.context().clone();
    let content = name("content");
    ctx.entity_access
        .create_subtype(
            &Actor::testing_system(),
            Subtype::new(content.clone(), name("alpha"), "Alpha"),
        )
        .await
        .expect("subtype");
    let mut ids = Vec::new();
    for n in 0..6 {
        let entity = ctx
            .entities
            .create(
                NewEntity::new(
                    content.clone(),
                    name("alpha"),
                    EntityData::new(format!("seed {n}")),
                ),
                RevisionMeta::default(),
            )
            .await
            .expect("seed");
        ids.push(entity.id);
    }
    let renamer = tokio::spawn({
        let ctx = ctx.clone();
        let content = content.clone();
        async move {
            let mut failures = Vec::new();
            let mut current = name("alpha");
            for round in 0..12 {
                let next = name(if round % 2 == 0 { "beta" } else { "alpha" });
                match corlith_kernel::subtype_rename::rename_subtype(
                    &ctx,
                    &Actor::testing_operator(),
                    &content,
                    &current,
                    next.clone(),
                )
                .await
                {
                    Ok(_) => current = next,
                    Err(error) => failures.push(error),
                }
            }
            failures
        }
    });
    let mut savers = Vec::new();
    for lane in 0..3_usize {
        let ctx = ctx.clone();
        let ids = ids.clone();
        savers.push(tokio::spawn(async move {
            let mut failures = Vec::new();
            for round in 0..24_usize {
                let id = ids[(lane * 2 + round) % ids.len()];
                let outcome = match ctx.entities.get_raw(id).await {
                    Ok(current) => ctx
                        .entities
                        .edit(id, current.revision_id, RevisionMeta::default(), |data| {
                            data.title = format!("saved {lane}/{round}");
                            Ok(())
                        })
                        .await
                        .map(drop),
                    Err(error) => Err(error),
                };
                if let Err(error) = outcome {
                    failures.push(error);
                }
                // Also a save in another subtype: it must never wait on the rename.
                if let Err(error) = ctx
                    .entities
                    .create(article("beside"), RevisionMeta::default())
                    .await
                {
                    failures.push(error);
                }
            }
            failures
        }));
    }
    let everything = async {
        let mut failures = renamer.await.expect("renamer");
        for saver in savers {
            failures.extend(saver.await.expect("saver"));
        }
        failures
    };
    let failures = tokio::time::timeout(Duration::from_secs(120), everything)
        .await
        .expect("V5: the rename and the saves never finished (deadlock)");
    // A save that loses the race to the rename may be told the entity or subtype changed
    // (a conflict or not found); a storage error is a database deadlock abort or a timeout.
    let storage: Vec<&Error> = failures
        .iter()
        .filter(|error| matches!(error, Error::Storage(_)))
        .collect();
    assert!(
        storage.is_empty(),
        "V5: the rename and entity saves deadlocked: {storage:?}"
    );
}

// ---------------------------------------------------------------------------------------
// V7

/// A module on a non-content entity type that hides entities by a subtype-scoped hook.
struct Memos;

impl Module for Memos {
    fn name(&self) -> &'static str {
        "memos"
    }

    fn version(&self) -> &'static str {
        "1"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.entity_type("memo", "Memo");
        registrar.hook(
            "entity.memo.private.access",
            0,
            corlith_core::handler_fn(|mut payload| async move {
                if let Some(object) = payload.as_object_mut() {
                    object.insert("allowed".to_owned(), json!(false));
                }
                Ok(payload)
            }),
        );
    }
}

/// V7 exploit: any non-kernel provider of an `access`, `load` or `restrict_query` hook, at
/// any scope for any entity type, turns page caching off.
#[corlith_db::test]
async fn v7_a_subtype_scoped_read_hook_on_any_type_bypasses_the_page_cache(db: Db) {
    let app = AppBuilder::testing(db)
        .module(Memos)
        .build()
        .await
        .expect("app builds");
    let ctx = app.context();
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    let reason = ctx.pages.bypass_reason(&anonymous);
    assert!(
        reason
            .as_deref()
            .is_some_and(|reason| reason.contains("memos")),
        "V7: a subtype-scoped access hook of a module on another entity type did not bypass the page cache: {reason:?}"
    );
    // The rule holds for the other two hooks and every scope, per request.
    for hook in [
        "entity.note.load",
        "entity.note.draft.load",
        "entity.restrict_query",
        "entity.note.draft.restrict_query",
        "entity.note.access",
    ] {
        ctx.hooks.remove_provider("memos");
        assert_eq!(ctx.pages.bypass_reason(&anonymous), None, "{hook}");
        ctx.hooks.register(
            hook,
            "somebody",
            0,
            corlith_core::handler_fn(|payload| async move { Ok(payload) }),
        );
        assert!(
            ctx.pages
                .bypass_reason(&anonymous)
                .is_some_and(|reason| reason.contains("somebody")),
            "{hook}"
        );
        ctx.hooks.remove_provider("somebody");
    }
    // Hooks that are not read hooks do not matter, nor does the kernel's own provider.
    ctx.hooks.register(
        "entity.note.draft.saved",
        "somebody",
        0,
        corlith_core::handler_fn(|payload| async move { Ok(payload) }),
    );
    assert_eq!(ctx.pages.bypass_reason(&anonymous), None);
}

// ---------------------------------------------------------------------------------------
// V8

fn page(query: &str) -> PageRequest {
    PageRequest {
        page: corlith_kernel::pages::CachedPage::Home,
        path: "/".to_owned(),
        query: query.to_owned(),
    }
}

async fn render(ctx: &AppContext, request: &PageRequest) -> corlith_kernel::pages::Rendered {
    let anonymous = ctx.access.principal_for(None).await.expect("anonymous");
    ctx.pages
        .render(&anonymous, request, || async {
            let mut props = Map::new();
            props.insert("query".to_owned(), Value::String(request.query.clone()));
            Ok((
                props,
                CacheMetadata::new()
                    .with_max_age(ctx.pages.max_age())
                    .with_context(Context::new(Context::URL_PATH).expect("context"))
                    .with_context(Context::url_query()),
            ))
        })
        .await
        .expect("rendered")
}

async fn cached_pages(db: &Db) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from("cache_entries")
                .and_where(Expr::col("bin").eq("pages"))
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// V8 exploit: the number of cached variants of one page (one path, many queries) is bounded.
#[corlith_db::test]
async fn v8_the_variants_of_one_path_are_bounded(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .settings(|settings| {
            settings.cache.backend = corlith_core::settings::CacheBackendSetting::Database
        })
        .build()
        .await
        .expect("app builds");
    let ctx = app.context();
    for n in 0..200 {
        render(ctx, &page(&format!("offset={}", n * 10))).await;
    }
    let cached = cached_pages(&db).await;
    assert!(
        cached <= 65,
        "V8: {cached} variants of one path were cached (the number is unbounded)"
    );
    // Past the bound, a page is still rendered correctly (just not stored).
    let late = render(ctx, &page("offset=1990")).await;
    assert_eq!(late.props["query"], json!("offset=1990"));
}

/// V8 exploit: entries of superseded epochs are evicted once the epoch moves, without
/// waiting for the hourly prune.
#[corlith_db::test]
async fn v8_superseded_entries_are_evicted_without_the_hourly_prune(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .settings(|settings| {
            settings.cache.backend = corlith_core::settings::CacheBackendSetting::Database;
            settings.cache.page_evict_interval_secs = 0;
        })
        .build()
        .await
        .expect("app builds");
    let ctx = app.context();
    for n in 0..5 {
        render(ctx, &page(&format!("offset={}", n * 10))).await;
    }
    assert_eq!(
        cached_pages(&db).await,
        6,
        "five pages and their index entry"
    );
    // Any entity write moves the epoch: the five entries can never be found again.
    ctx.entities
        .create(article("moves the epoch"), RevisionMeta::default())
        .await
        .expect("saved");
    render(ctx, &page("offset=0")).await;
    let cached = cached_pages(&db).await;
    assert_eq!(
        cached, 2,
        "V8: {cached} entries are held after the epoch moved (the superseded ones stay until the hourly prune)"
    );
}

// ---------------------------------------------------------------------------------------
// V11

/// V11 exploit (tripwire in the style of `authority_writers`): the shared context offers no
/// lookup of a job producer by module name, so no holder of the context reaches the kernel's
/// or another module's producer. Producers are handed to their module when it registers.
#[test]
fn v11_the_shared_context_offers_no_producer_lookup_by_name() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/jobs.rs"),
    )
    .expect("jobs.rs");
    let public_lookup = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter(|line| line.contains("fn producer("))
        .collect::<Vec<_>>();
    assert!(
        public_lookup.is_empty(),
        "V11: JobSystem exposes a producer lookup by module name: {public_lookup:?}"
    );
}

// ---------------------------------------------------------------------------------------
// V4 (kernel side): the ledger key from the settings, adoption through the gate, and a
// ledger row written straight into the database is not trusted.

const LEDGER_KEY_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn tenancy_manifest(id: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [\"entity:read:content\", \"entity:write:content\"]\n\n\
         [[hooks]]\nname = \"entity.content.access\"\n"
    )
}

async fn keyed_app(db: &Db, dir: &std::path::Path, trusted: &str, key: Option<&str>) -> App {
    let trusted = trusted.to_owned();
    let key = key.map(corlith_core::settings::SecretText::new);
    AppBuilder::testing(db.clone())
        .plugins_dir(dir)
        .settings(move |settings| {
            settings.plugins.trusted_keys = vec![trusted];
            settings.plugins.ledger_key = key;
        })
        .build()
        .await
        .expect("app builds")
}

async fn install_tenancy(app: &App, key: &ed25519_dalek::SigningKey) {
    let ctx = app.context();
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package =
        Package::new(tenancy_manifest("tenancy").into_bytes(), component).expect("package");
    package.sign(key);
    governance::plugins::install(
        ctx,
        &Actor::testing_operator(),
        &package.to_archive().expect("archive"),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&name("tenancy")).await.expect("review");
    let granted = ["entity:read:content", "entity:write:content"]
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    governance::plugins::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        &name("tenancy"),
        granted,
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
}

/// V4 exploit: with a ledger key in the settings, a correctly chained `Pin` row for the
/// attacker's key, appended straight to the database, is not trusted after a restart: the
/// plugin is held (its restrictions deny) and the attacker's upgrade is a publisher change.
#[corlith_db::test]
async fn v4_a_ledger_row_inserted_into_the_database_is_not_trusted_after_restart(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let (other, other_public) = corlith_plugin::generate_keypair();
    let first = keyed_app(&db, dir.path(), &public, Some(LEDGER_KEY_HEX)).await;
    install_tenancy(&first, &key).await;
    assert!(first.context().plugins.manager().ledger_authenticated());
    drop(first);

    // The attack: whoever holds the database credentials appends a chained pin.
    let store = corlith_kernel::plugins::PluginStateTable::new(db.clone());
    let entries = corlith_plugin::PluginStateStore::ledger(&store)
        .await
        .expect("reads")
        .expect("a separate ledger");
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: corlith_plugin::LedgerEntry = serde_json::from_value(json!({
        "kind": "pin", "id": "tenancy", "key": other_public, "version": "1.0.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip,
    }))
    .expect("an entry");
    corlith_plugin::PluginStateStore::append_ledger(&store, &[forged])
        .await
        .expect("appended");

    let second = keyed_app(&db, dir.path(), &public, Some(LEDGER_KEY_HEX)).await;
    let ctx = second.context();
    let plugins = ctx.plugins.list().await.expect("list");
    let tenancy = plugins
        .iter()
        .find(|p| p.id == name("tenancy"))
        .expect("listed");
    assert!(
        !tenancy.active && tenancy.held.is_some(),
        "V4: a ledger row inserted directly into the database was trusted: {tenancy:?}"
    );
    assert!(ctx.plugins.manager().ledger_authenticated());
    let _ = other;
}

/// V4: a site that configures the key for the first time has its ledger adopted at startup,
/// through the gate as the system, with an audit record; the plugin keeps running.
#[corlith_db::test]
async fn v4_configuring_the_key_adopts_the_ledger_through_the_gate_once(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let unkeyed = keyed_app(&db, dir.path(), &public, None).await;
    install_tenancy(&unkeyed, &key).await;
    assert!(!unkeyed.context().plugins.manager().ledger_authenticated());
    drop(unkeyed);

    let keyed = keyed_app(&db, dir.path(), &public, Some(LEDGER_KEY_HEX)).await;
    let ctx = keyed.context();
    assert!(ctx.plugins.manager().ledger_authenticated());
    let plugins = ctx.plugins.list().await.expect("list");
    assert!(
        plugins.iter().all(|p| p.active && p.held.is_none()),
        "{plugins:?}"
    );
    let adopted = governance::audit_log(
        ctx,
        &governance::AuditQuery {
            action: Some("plugin.ledger_key.adopt".to_owned()),
            limit: 10,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(adopted.entries.len(), 1);
    assert_eq!(adopted.entries[0].actor_kind, "system");
    drop(keyed);
    // A restart adopts nothing more.
    let again = keyed_app(&db, dir.path(), &public, Some(LEDGER_KEY_HEX)).await;
    let log = governance::audit_log(
        again.context(),
        &governance::AuditQuery {
            action: Some("plugin.ledger_key.adopt".to_owned()),
            limit: 10,
            ..governance::AuditQuery::default()
        },
    )
    .await
    .expect("log");
    assert_eq!(log.entries.len(), 1);
}

/// The recovery screen is the manager's own list: a plugin held because its signer is no
/// longer *trusted* (not revoked) is recoverable too.
#[corlith_db::test]
async fn recoverable_versions_are_the_managers_own_list(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let (_, someone_else) = corlith_plugin::generate_keypair();
    let first = keyed_app(&db, dir.path(), &public, None).await;
    install_tenancy(&first, &key).await;
    drop(first);
    // Restarted trusting another key only: the signer is no longer trusted, so held.
    let second = keyed_app(&db, dir.path(), &someone_else, None).await;
    let ctx = second.context();
    let id = name("tenancy");
    let managers = ctx
        .plugins
        .manager()
        .recoverable_versions(&id)
        .await
        .expect("list");
    assert!(!managers.is_empty(), "the manager offers the version");
    let kernels = ctx.plugins.recoverable(&id).await.expect("list");
    assert_eq!(
        kernels
            .iter()
            .map(|v| v.version.clone())
            .collect::<Vec<_>>(),
        managers
            .iter()
            .map(|v| v.version.clone())
            .collect::<Vec<_>>(),
        "the kernel's own computation disagrees with the manager's"
    );
}
