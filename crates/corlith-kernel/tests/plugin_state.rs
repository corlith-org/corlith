//! The kernel's table-backed plugin state store on every backend: compare-and-swap saves,
//! and `peek`, which reads the current state without moving the swap cursor.

use corlith_db::Db;
use corlith_kernel::AppBuilder;
use corlith_kernel::plugins::{PluginStateTable, STALE_STATE, stored_revision};
use corlith_plugin::{PluginState, PluginStateStore};

#[corlith_db::test]
async fn peek_reads_without_adopting_the_state(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let a = PluginStateTable::new(db.clone());
    let b = PluginStateTable::new(db.clone());
    // A creates revision 1; B adopts it and saves revision 2.
    a.load().await.expect("load");
    a.save(&PluginState::default()).await.expect("rev 1");
    b.load().await.expect("load");
    b.save(&PluginState::default()).await.expect("rev 2");
    assert_eq!(stored_revision(&db).await.expect("revision"), 2);
    // A peeks: it sees the stored state, but its cursor stays at revision 1…
    a.peek().await.expect("peek");
    assert_eq!(a.seen(), 1);
    // …so saving its stale snapshot still fails.
    let stale = a.save(&PluginState::default()).await.expect_err("stale");
    assert!(
        matches!(&stale, corlith_core::Error::Conflict(m) if m == STALE_STATE),
        "{stale}"
    );
    // A store that never loaded peeks too (an empty state reads as the default).
    let fresh = PluginStateTable::new(db);
    fresh.peek().await.expect("peek");
    assert_eq!(fresh.seen(), 0);
    drop(app);
}
