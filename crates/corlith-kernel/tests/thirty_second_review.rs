//! The thirty-second review's findings outside files in use (those are in
//! `tests/file_uses.rs`): the catalogue sync that stalled every request while one load hung,
//! and the personal data and origin of an audited failure's detail (Y7).

use std::sync::Arc;
use std::time::Duration;

use corlith_db::Db;
use corlith_kernel::AppBuilder;
use corlith_kernel::language::interface::PackageSource;
use tokio::sync::Notify;

/// Packages whose catalogues take as long as the test says.
struct Slow {
    identities: String,
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait::async_trait]
impl PackageSource for Slow {
    fn running_identities(&self) -> String {
        self.identities.clone()
    }

    async fn catalogues(&self) -> Vec<(String, String, String)> {
        self.started.notify_one();
        self.release.notified().await;
        Vec::new()
    }
}

/// Y7 (exploit): while one sync loaded the packages' catalogues, every other request that found
/// them changed waited on the same lock, with no bound: one slow load stalled every page of the
/// instance. Now the others go on with what is stored, and a load past its bound is given up.
#[corlith_db::test]
async fn y7_one_slow_catalogue_load_stalls_no_other_request(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let interface = app.context().interface.clone();
    let source = Arc::new(Slow {
        identities: "slow@1".to_owned(),
        started: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    });
    let loading = {
        let (interface, source) = (interface.clone(), Arc::clone(&source));
        tokio::spawn(async move { interface.sync_packages(source.as_ref()).await })
    };
    source.started.notified().await;
    // Another request while the load hangs: it does not wait for it.
    tokio::time::timeout(
        Duration::from_secs(5),
        interface.sync_packages(source.as_ref()),
    )
    .await
    .expect("a request waited for another's catalogue load");
    source.release.notify_one();
    loading.await.expect("the load finished");
    // A load that never ends is given up at its bound, and the next one can run.
    interface.set_load_timeout(Duration::from_millis(50));
    let hung = Slow {
        identities: "hung@1".to_owned(),
        started: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    tokio::time::timeout(Duration::from_secs(5), interface.sync_packages(&hung))
        .await
        .expect("a hung load was not given up");
    tokio::time::timeout(Duration::from_secs(5), interface.sync_packages(&hung))
        .await
        .expect("the next sync could not run after a hung load");
}

/// Y7: an audited failure's detail keeps a database error's kind and constraint, never the
/// personal data it quotes.
#[test]
fn y7_a_failure_detail_keeps_no_personal_data() {
    use corlith_kernel::governance::detail_text;
    for (text, personal) in [
        (
            "duplicate key value violates unique constraint \"users_email_key\" DETAIL: Key (email)=(ada@example.org) already exists.",
            "ada@example.org",
        ),
        (
            "Key (username, language)=(Ada Lovelace (née Byron), en) already exists",
            "Lovelace",
        ),
        (
            "Duplicate entry 'ada@example.org' for key 'users.users_email_key'",
            "ada@example.org",
        ),
        (
            "Duplicate entry 'Ada Lovelace' for key 'username'",
            "Lovelace",
        ),
        (
            "could not deliver to ada.lovelace+site@example.org: refused",
            "ada.lovelace",
        ),
        // Thirty-third review Z13: PostgreSQL's detail of a check or not-null violation
        // quotes the whole row.
        (
            "new row for relation \"users\" violates check constraint \"users_name_check\" DETAIL: Failing row contains (0190a000-0000-7000-8000-000000000001, Ada Lovelace (née Byron), x).",
            "Lovelace",
        ),
    ] {
        let kept = detail_text(text);
        assert!(!kept.contains(personal), "{personal} survived: {kept}");
    }
    let kept = detail_text("duplicate key value violates unique constraint \"users_email_key\"");
    assert!(kept.contains("users_email_key"), "{kept}");
    let kept = detail_text("Duplicate entry 'x' for key 'users.users_email_key'");
    assert!(kept.contains("for key 'users.users_email_key'"), "{kept}");
}

/// Thirty-third review Z13 (exploit): the request that started a load of the packages'
/// catalogues waited for it, up to the load's bound (30 s), on every page while loads kept
/// timing out. A request waits at most a second now; the load finishes in its own task and
/// stores what it read.
#[corlith_db::test]
async fn z13_a_request_waits_a_bounded_time_for_the_catalogue_load_it_started(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let interface = app.context().interface.clone();
    let source = Arc::new(Slow {
        identities: "slow@2".to_owned(),
        started: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    });
    let started = std::time::Instant::now();
    tokio::time::timeout(
        Duration::from_secs(5),
        interface.sync_packages_for_request(Arc::clone(&source) as Arc<dyn PackageSource>),
    )
    .await
    .expect("the request waited for its load");
    assert!(
        started.elapsed()
            < corlith_kernel::language::interface::REQUEST_WAIT + Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    // The load goes on without the request, and is stored when it ends: the next request
    // finds nothing to load.
    source.release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while interface.known().as_deref() != Some("slow@2") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the load finished on its own");
}

/// Packages whose running versions change, and whose catalogues then load slowly.
struct Changing {
    identities: std::sync::Mutex<String>,
    catalogues: Vec<(String, String, String)>,
    release: Arc<Notify>,
    slow: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl PackageSource for Changing {
    fn running_identities(&self) -> String {
        self.identities.lock().expect("lock").clone()
    }

    async fn catalogues(&self) -> Vec<(String, String, String)> {
        if self.slow.load(std::sync::atomic::Ordering::SeqCst) {
            self.release.notified().await;
            return Vec::new();
        }
        self.catalogues.clone()
    }
}

/// Thirty-fourth review AA11 (exploit): a package is removed and the next load of the running
/// packages' catalogues is slow. Before, after the one-second wait the request went on with the
/// stored catalogues — the removed package's wording — and overrides were checked against
/// them. Now the request uses the core wording only, and an override of the removed package's
/// message is refused.
#[corlith_db::test]
async fn aa11_a_removed_packages_wording_is_never_used_while_the_load_runs(db: Db) {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let interface = app.context().interface.clone();
    let source = Arc::new(Changing {
        identities: std::sync::Mutex::new("acme@1".to_owned()),
        catalogues: vec![(
            "acme".to_owned(),
            "en".to_owned(),
            "pkg-acme-hello = Hello from Acme\n".to_owned(),
        )],
        release: Arc::new(Notify::new()),
        slow: std::sync::atomic::AtomicBool::new(false),
    });
    let current = interface
        .sync_packages_for_request(Arc::clone(&source) as Arc<dyn PackageSource>)
        .await;
    assert!(current, "the catalogues loaded");
    let built = interface
        .built_for_request("en", false, current)
        .await
        .expect("built");
    assert!(
        built.messages.has("pkg-acme-hello"),
        "the package's wording is used"
    );
    // The package is removed; the next load hangs.
    *source.identities.lock().expect("lock") = String::new();
    source.slow.store(true, std::sync::atomic::Ordering::SeqCst);
    let current = interface
        .sync_packages_for_request(Arc::clone(&source) as Arc<dyn PackageSource>)
        .await;
    assert!(!current, "still loading");
    let built = interface
        .built_for_request("en", false, current)
        .await
        .expect("built");
    assert!(
        !built.messages.has("pkg-acme-hello"),
        "a removed package's wording is not shown"
    );
    let overrides = corlith_kernel::language::interface::Overrides {
        messages: [("pkg-acme-hello".to_owned(), "Hi".to_owned())]
            .into_iter()
            .collect(),
    };
    assert!(
        !corlith_kernel::language::interface::problems(
            &interface.packages_for_request(current),
            &overrides
        )
        .is_empty(),
        "an override of a removed package's message is not accepted"
    );
    source.release.notify_one();
}
