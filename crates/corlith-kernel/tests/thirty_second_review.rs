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
    ] {
        let kept = detail_text(text);
        assert!(!kept.contains(personal), "{personal} survived: {kept}");
    }
    let kept = detail_text("duplicate key value violates unique constraint \"users_email_key\"");
    assert!(kept.contains("users_email_key"), "{kept}");
    let kept = detail_text("Duplicate entry 'x' for key 'users.users_email_key'");
    assert!(kept.contains("for key 'users.users_email_key'"), "{kept}");
}
