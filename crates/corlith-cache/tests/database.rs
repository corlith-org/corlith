//! The database and chain backends on whichever backend `TEST_DATABASE_URL` selects
//! (Postgres, MySQL, MariaDB or SQLite), including two simulated instances sharing one
//! database.

use std::sync::Arc;
use std::time::Duration;

use corlith_cache::testing::RawWrites;
use corlith_cache::{
    BackendKind, BinLimits, BinSpec, Cache, CacheBackend, CacheSettings, Cached, ChainBackend,
    Clock, Computed, DatabaseBackend, Entry, ManualClock, MemoryLimits, SCHEMA, SetOptions, Tag,
    Tier,
};
use corlith_core::Identifier;
use corlith_db::Db;

async fn migrated(db: &Db) {
    db.migrate(SCHEMA).await.expect("cache schema applies");
}

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("valid")
}

fn tag(value: &str) -> Tag {
    Tag::new(value).expect("valid")
}

fn spec(bin: &str, limits: BinLimits) -> BinSpec {
    BinSpec {
        name: name(bin),
        limits,
        confined: false,
    }
}

fn database(db: &Db, clock: &Arc<ManualClock>) -> DatabaseBackend {
    DatabaseBackend::new(db.clone(), clock.clone())
}

fn chain(db: &Db, clock: &Arc<ManualClock>, interval: Duration) -> ChainBackend {
    ChainBackend::new(
        MemoryLimits::default(),
        database(db, clock),
        interval,
        clock.clone(),
    )
}

#[corlith_db::test]
async fn stores_reads_and_deletes_bytes(db: Db) {
    migrated(&db).await;
    // Applying again is a no-op.
    assert_eq!(db.migrate(SCHEMA).await.expect("idempotent"), 0);
    let clock = ManualClock::fixed();
    let cache = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let bin = cache.bin(name("data"));
    let bytes: Vec<u8> = (0..=255).collect();
    assert!(
        bin.set(
            "all bytes",
            bytes.clone(),
            &SetOptions::default(),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert_eq!(
        bin.get("all bytes").await.expect("get"),
        Some(Cached::Value(bytes))
    );
    // Overwrite, any key content (keys are hashed).
    let key = "ключ with spaces / and ' quotes";
    assert!(
        bin.set(
            key,
            b"one".to_vec(),
            &SetOptions::default(),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert!(
        bin.set(
            key,
            b"two".to_vec(),
            &SetOptions::default(),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert_eq!(
        bin.get(key).await.expect("get"),
        Some(Cached::Value(b"two".to_vec()))
    );
    // Negative entries and empty values are distinct.
    assert!(
        bin.set_absent(
            "missing",
            &SetOptions::default(),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert!(
        bin.set(
            "empty",
            Vec::new(),
            &SetOptions::default(),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert_eq!(bin.get("missing").await.expect("get"), Some(Cached::Absent));
    assert_eq!(
        bin.get("empty").await.expect("get"),
        Some(Cached::Value(Vec::new()))
    );
    // TTL by the injected clock.
    assert!(
        bin.set(
            "short",
            b"x".to_vec(),
            &SetOptions::ttl(Duration::from_secs(60)),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    clock.advance(Duration::from_secs(59));
    assert!(bin.get("short").await.expect("get").is_some());
    clock.advance(Duration::from_secs(1));
    assert_eq!(bin.get("short").await.expect("get"), None);
    // Bins are separate; delete and clear.
    let other = cache.bin(name("other"));
    assert_eq!(other.get(key).await.expect("get"), None);
    bin.delete(key).await.expect("delete");
    bin.delete(key).await.expect("deleting twice is fine");
    assert_eq!(bin.get(key).await.expect("get"), None);
    bin.clear().await.expect("clear");
    assert_eq!(bin.get("empty").await.expect("get"), None);
}

#[corlith_db::test]
async fn tag_invalidation_is_strict_and_survives_computation_races(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let backend = Arc::new(database(&db, &clock));
    let cache = Cache::new(backend.clone(), clock.clone());
    let bin = cache.bin(name("render"));
    let article = tag("entity:content:1");
    let list = tag("entity_list:content");
    let opts = SetOptions::tags([article.clone(), list.clone()]);
    assert!(
        bin.set(
            "page",
            b"v1".to_vec(),
            &opts,
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert!(
        bin.set(
            "other",
            b"o".to_vec(),
            &SetOptions::tags([tag("x")]),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    cache
        .invalidate_tags(&[])
        .await
        .expect("no tags is a no-op");
    let before = bin.snapshot().await.expect("snapshot");
    cache
        .invalidate_tags(std::slice::from_ref(&list))
        .await
        .expect("invalidate");
    assert!(bin.snapshot().await.expect("snapshot").stamp() > before.stamp());
    assert_eq!(bin.get("page").await.expect("get"), None);
    assert!(
        bin.get("other").await.expect("get").is_some(),
        "other tags untouched"
    );
    // Computed before an invalidation, written after it: invalid.
    let stale_snapshot = bin.snapshot().await.expect("snapshot");
    cache
        .invalidate_tags(std::slice::from_ref(&article))
        .await
        .expect("invalidate");
    assert!(
        bin.set("page", b"stale".to_vec(), &opts, &stale_snapshot)
            .await
            .expect("set")
    );
    assert_eq!(bin.get("page").await.expect("get"), None);
    // get_or_compute reads the stamp before computing: an invalidation during the
    // computation (here: inside it) is not lost.
    let value = bin
        .get_or_compute("page", || async {
            cache
                .invalidate_tags(std::slice::from_ref(&article))
                .await?;
            Ok(Computed::value(b"raced".to_vec(), vec![article.clone()]))
        })
        .await
        .expect("computed");
    assert_eq!(value.as_deref(), Some(&b"raced"[..]));
    assert_eq!(
        bin.get("page").await.expect("get"),
        None,
        "stored but already invalid"
    );
    // Many tags in one call (more than one statement's worth).
    let many: Vec<Tag> = (0..450).map(|i| tag(&format!("bulk:{i}"))).collect();
    assert!(
        bin.set(
            "bulk",
            b"b".to_vec(),
            &SetOptions::tags([many[449].clone()]),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    cache.invalidate_tags(&many).await.expect("invalidate");
    assert_eq!(bin.get("bulk").await.expect("get"), None);
}

#[corlith_db::test]
async fn quotas_hold_per_bin(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let backend = database(&db, &clock);
    let limits = BinLimits {
        max_entries: 2,
        max_bytes: 1000,
        max_entry_bytes: 500,
        max_invalidations_per_minute: 0,
    };
    let quota = spec("plugin_x", limits);
    let other = spec("core", BinLimits::UNLIMITED);
    let entry = |bytes: usize, ttl: Option<i64>| {
        Entry::new(
            Some(vec![1; bytes]),
            Vec::new(),
            0,
            ttl.map(|s| clock.now() + chrono::TimeDelta::seconds(s)),
        )
    };
    assert!(
        backend
            .set(&other, "k", entry(10, None))
            .await
            .expect("set")
    );
    assert!(
        backend
            .set(&quota, "a", entry(10, Some(10)))
            .await
            .expect("set")
    );
    assert!(
        backend
            .set(&quota, "b", entry(10, None))
            .await
            .expect("set")
    );
    // Full by count: refused, others untouched.
    assert!(
        !backend
            .set(&quota, "c", entry(10, None))
            .await
            .expect("set")
    );
    assert!(backend.get(&other, "k").await.expect("get").is_some());
    // Replacing an entry does not need extra room.
    assert!(
        backend
            .set(&quota, "b", entry(20, None))
            .await
            .expect("set")
    );
    // Too large for the entry limit: refused, and the old value under the key is gone.
    assert!(
        !backend
            .set(&quota, "b", entry(600, None))
            .await
            .expect("set")
    );
    assert!(backend.get(&quota, "b").await.expect("get").is_none());
    assert!(
        backend
            .set(&quota, "b", entry(20, None))
            .await
            .expect("set")
    );
    // Once "a" expires its room is reclaimed on the next write.
    clock.advance(Duration::from_secs(10));
    assert!(
        backend
            .set(&quota, "c", entry(10, None))
            .await
            .expect("set")
    );
    // Bytes: two entries of 400 do not fit in 1000 with the third one present.
    backend.delete(&quota, "c").await.expect("delete");
    assert!(
        !backend
            .set(&quota, "big", entry(950, None))
            .await
            .expect("set")
    );
    backend.clear(&quota).await.expect("clear");
    assert!(
        backend
            .set(&quota, "x", entry(400, None))
            .await
            .expect("set")
    );
    assert!(
        backend
            .set(&quota, "y", entry(400, None))
            .await
            .expect("set")
    );
    assert!(!backend.set(&quota, "z", entry(1, None)).await.expect("set"));
}

#[corlith_db::test]
async fn pruning_removes_expired_rows_and_compacts_tags(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let backend = database(&db, &clock);
    let cache = Cache::new(Arc::new(backend.clone()), clock.clone());
    let bin = cache.bin(name("b"));
    assert!(
        bin.set(
            "short",
            b"s".to_vec(),
            &SetOptions::ttl(Duration::from_secs(5)),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert!(
        bin.set(
            "old",
            b"o".to_vec(),
            &SetOptions::tags([tag("keep")]),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    cache
        .invalidate_tags(&[tag("t1"), tag("t2")])
        .await
        .expect("invalidate");
    clock.advance(Duration::from_secs(10));
    let report = backend
        .prune(Duration::from_secs(3600))
        .await
        .expect("pruned");
    assert_eq!((report.entries, report.tags, report.floor), (1, 0, 0));
    assert!(bin.get("old").await.expect("get").is_some());
    // After the retention, the tag rows are folded into the floor: entries stamped
    // before it become invalid and are removed.
    clock.advance(Duration::from_secs(3600));
    let fresh_stamp = bin.snapshot().await.expect("snapshot");
    let report = backend
        .prune(Duration::from_secs(3600))
        .await
        .expect("pruned");
    assert_eq!(report.tags, 2);
    assert_eq!(report.floor, fresh_stamp.stamp());
    assert_eq!(report.entries, 1, "the entry below the floor");
    assert_eq!(bin.get("old").await.expect("get"), None);
    // Entries stamped at the floor stay valid; pruning again changes nothing.
    assert!(
        bin.set(
            "new",
            b"n".to_vec(),
            &SetOptions::tags([tag("t1")]),
            &bin.snapshot().await.expect("snapshot")
        )
        .await
        .expect("set")
    );
    assert!(bin.get("new").await.expect("get").is_some());
    let report = backend
        .prune(Duration::from_secs(3600))
        .await
        .expect("pruned");
    assert_eq!((report.entries, report.tags), (0, 0));
}

/// The staleness bound with two simulated instances sharing one database: an
/// invalidation committed at `T` is not served by the other instance at or after
/// `T + sync_interval`; the database tier is never stale.
#[corlith_db::test]
async fn two_instances_converge_within_the_sync_interval(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let interval = Duration::from_secs(5);
    let a = Cache::new(Arc::new(chain(&db, &clock, interval)), clock.clone());
    let b_backend = Arc::new(chain(&db, &clock, interval));
    let b = Cache::new(b_backend.clone(), clock.clone());
    let (bin_a, bin_b) = (a.bin(name("render")), b.bin(name("render")));
    let article = tag("entity:content:1");
    let opts = SetOptions::tags([article.clone()]);

    // B computes and caches (and reads it back, syncing at the start); A reads it through
    // the database tier.
    assert!(
        bin_b
            .set(
                "page",
                b"v1".to_vec(),
                &opts,
                &bin_b.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    assert!(bin_b.get("page").await.expect("get").is_some());
    assert_eq!(
        bin_a.get("page").await.expect("get"),
        Some(Cached::Value(b"v1".to_vec()))
    );
    assert_eq!(b_backend.memory_usage().0, 1);

    // A invalidates at T. A itself never serves the stale value.
    clock.advance(Duration::from_secs(1));
    a.invalidate_tags(std::slice::from_ref(&article))
        .await
        .expect("invalidate");
    assert_eq!(bin_a.get("page").await.expect("get"), None);

    // Inside the window B's memory tier may still answer (this is the documented bound)…
    clock.advance(Duration::from_secs(3));
    assert_eq!(
        bin_b.get("page").await.expect("get"),
        Some(Cached::Value(b"v1".to_vec()))
    );
    // …but at T + interval it must not, and never again after.
    clock.advance(Duration::from_secs(1) + interval - Duration::from_secs(4));
    assert_eq!(bin_b.get("page").await.expect("get"), None);
    assert_eq!(bin_b.get("page").await.expect("get"), None);

    // A fresh value written by A after the invalidation is visible to B.
    assert!(
        bin_a
            .set(
                "page",
                b"v2".to_vec(),
                &opts,
                &bin_a.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    assert_eq!(
        bin_b.get("page").await.expect("get"),
        Some(Cached::Value(b"v2".to_vec()))
    );
}

#[corlith_db::test]
async fn a_zero_sync_interval_is_never_stale(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let a = Cache::new(Arc::new(chain(&db, &clock, Duration::ZERO)), clock.clone());
    let b = Cache::new(Arc::new(chain(&db, &clock, Duration::ZERO)), clock.clone());
    let (bin_a, bin_b) = (a.bin(name("r")), b.bin(name("r")));
    let t = tag("config:site");
    for round in 0..3_u8 {
        assert!(
            bin_b
                .set(
                    "k",
                    vec![round],
                    &SetOptions::tags([t.clone()]),
                    &bin_b.snapshot().await.expect("snapshot")
                )
                .await
                .expect("set")
        );
        assert!(
            bin_b.get("k").await.expect("get").is_some(),
            "warm B's memory tier"
        );
        a.invalidate_tags(std::slice::from_ref(&t))
            .await
            .expect("invalidate");
        assert_eq!(bin_b.get("k").await.expect("get"), None, "round {round}");
    }
    // Deletes and clears go through both tiers.
    assert!(
        bin_b
            .set(
                "d",
                b"x".to_vec(),
                &SetOptions::default(),
                &bin_b.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    bin_b.delete("d").await.expect("delete");
    assert_eq!(bin_b.get("d").await.expect("get"), None);
    assert!(
        bin_b
            .set(
                "e",
                b"x".to_vec(),
                &SetOptions::default(),
                &bin_b.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    bin_b.clear().await.expect("clear");
    assert_eq!(bin_a.get("e").await.expect("get"), None);
    assert_eq!(bin_b.get("e").await.expect("get"), None);
}

#[corlith_db::test]
async fn an_instance_that_falls_far_behind_drops_its_memory_tier(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let small = MemoryLimits {
        max_tracked_tags: 3,
        ..MemoryLimits::default()
    };
    let b_backend = Arc::new(ChainBackend::new(
        small,
        database(&db, &clock),
        Duration::from_secs(1),
        clock.clone(),
    ));
    assert_eq!(b_backend.sync_interval(), Duration::from_secs(1));
    let b = Cache::new(b_backend, clock.clone());
    let a = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let bin_b = b.bin(name("r"));
    assert!(
        bin_b
            .set(
                "k",
                b"v".to_vec(),
                &SetOptions::tags([tag("untouched")]),
                &bin_b.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    assert!(bin_b.get("k").await.expect("get").is_some());
    // More invalidations than B tracks, none of them of its entry's tag.
    let flood: Vec<Tag> = (0..10).map(|i| tag(&format!("other:{i}"))).collect();
    a.invalidate_tags(&flood).await.expect("invalidate");
    clock.advance(Duration::from_secs(1));
    // B raised its floor instead of tracking them, which dropped its memory entry; the
    // entry is still valid in the database, so the read is a database hit.
    assert_eq!(
        bin_b.get("k").await.expect("get"),
        Some(Cached::Value(b"v".to_vec()))
    );
    // B's own invalidations beyond its cap work too.
    b.invalidate_tags(&flood).await.expect("invalidate");
    assert!(
        bin_b
            .set(
                "j",
                b"v".to_vec(),
                &SetOptions::tags([tag("other:1")]),
                &bin_b.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
    );
    assert!(bin_b.get("j").await.expect("get").is_some());
}

#[corlith_db::test]
async fn concurrent_invalidations_get_distinct_versions(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let backend = Arc::new(database(&db, &clock));
    let cache = Cache::new(backend.clone(), clock.clone());
    let start = backend.snapshot().await.expect("snapshot");
    let mut tasks = Vec::new();
    for i in 0..8 {
        let cache = cache.clone();
        tasks.push(tokio::spawn(async move {
            cache.invalidate_tags(&[tag(&format!("t:{}", i % 2))]).await
        }));
    }
    for task in tasks {
        task.await.expect("joined").expect("invalidated");
    }
    assert_eq!(backend.snapshot().await.expect("snapshot"), start + 8);
}

#[corlith_db::test]
async fn settings_build_database_backed_caches(db: Db) {
    migrated(&db).await;
    let clock: Arc<dyn Clock> = ManualClock::fixed();
    for backend in [BackendKind::Database, BackendKind::Chain] {
        let settings = CacheSettings {
            backend,
            ..CacheSettings::default()
        };
        let cache = settings.build(Some(&db), clock.clone()).expect("built");
        let bin = cache.bin(name("s"));
        assert!(
            bin.set(
                "k",
                b"v".to_vec(),
                &SetOptions::default(),
                &bin.snapshot().await.expect("snapshot")
            )
            .await
            .expect("set")
        );
        assert!(bin.get("k").await.expect("get").is_some());
        bin.clear().await.expect("clear");
    }
}

/// An invalidation recorded inside the change's own transaction commits and rolls back
/// with it, on the database and the chain backend; a memory backend declines (its
/// after-commit invalidation cannot fail).
#[corlith_db::test]
async fn invalidations_inside_a_transaction_commit_and_roll_back_with_it(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let backends: [Arc<dyn CacheBackend>; 2] = [
        Arc::new(database(&db, &clock)),
        Arc::new(chain(&db, &clock, Duration::ZERO)),
    ];
    for backend in backends {
        let cache = Cache::new(backend, clock.clone());
        let bin = cache.bin(name("tx"));
        let t = tag("entity:content:tx");
        let snapshot = bin.snapshot().await.expect("snapshot");
        assert!(
            bin.set(
                "k",
                b"v".to_vec(),
                &SetOptions::tags([t.clone()]),
                &snapshot
            )
            .await
            .expect("set")
        );
        // Rolled back: nothing happened.
        let mut tx = db.begin_write().await.expect("tx");
        assert!(
            cache
                .invalidate_in(&mut tx, std::slice::from_ref(&t))
                .await
                .expect("recorded")
        );
        tx.rollback().await.expect("rollback");
        assert!(bin.get("k").await.expect("get").is_some());
        // Committed: the entry is invalid, also for a cache that never heard of it.
        let mut tx = db.begin_write().await.expect("tx");
        assert!(cache.invalidate_in(&mut tx, &[]).await.expect("no tags"));
        cache
            .invalidate_in(&mut tx, std::slice::from_ref(&t))
            .await
            .expect("recorded");
        tx.commit().await.expect("commit");
        assert_eq!(bin.get("k").await.expect("get"), None);
        let other = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
        assert_eq!(other.bin(name("tx")).get("k").await.expect("get"), None);
        bin.clear().await.expect("clear");
    }
    let memory = Cache::new(
        Arc::new(corlith_cache::MemoryBackend::new(
            MemoryLimits::default(),
            clock.clone(),
        )),
        clock.clone(),
    );
    let mut tx = db.begin_write().await.expect("tx");
    assert!(
        !memory
            .invalidate_in(&mut tx, &[tag("x")])
            .await
            .expect("declined")
    );
    tx.rollback().await.expect("rollback");
}

/// `invalidate_all` drops every entry on every instance, whatever its tags.
#[corlith_db::test]
async fn invalidate_all_drops_everything_everywhere(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let a = Cache::new(Arc::new(chain(&db, &clock, Duration::ZERO)), clock.clone());
    let b = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let (bin_a, bin_b) = (a.bin(name("all")), b.bin(name("all")));
    for (bin, key) in [(&bin_a, "a"), (&bin_b, "b")] {
        let snapshot = bin.snapshot().await.expect("snapshot");
        assert!(
            bin.set(key, b"v".to_vec(), &SetOptions::tags([tag("t")]), &snapshot)
                .await
                .expect("set")
        );
        assert!(bin.get(key).await.expect("get").is_some());
    }
    a.invalidate_all().await.expect("invalidate all");
    for bin in [&bin_a, &bin_b] {
        for key in ["a", "b"] {
            assert_eq!(bin.get(key).await.expect("get"), None, "{key}");
        }
    }
    // Entries computed afterwards are valid again.
    b.invalidate_all().await.expect("invalidate all");
    let snapshot = bin_a.snapshot().await.expect("snapshot");
    assert!(
        bin_a
            .set("c", b"v".to_vec(), &SetOptions::default(), &snapshot)
            .await
            .expect("set")
    );
    assert!(bin_a.get("c").await.expect("get").is_some());
    assert!(bin_b.get("c").await.expect("get").is_some());
}

/// Twenty-ninth review, found by the cache harness at the default sync interval: a value
/// computed on one instance *within* the window — from another value its memory tier still
/// serves after another instance invalidated it (which the bound allows) — must not outlive the
/// window. Stamped with the database's sequence at the time, it stayed valid: a page rendered
/// from the stale site settings, card settings or menu kept showing them (a field made private,
/// bylines turned off) on every instance until its lifetime ended or the next change. Stamped with the
/// sequence the memory tier's view was synced at, it is invalid once that view has moved past
/// the invalidation.
#[corlith_db::test]
async fn a_value_computed_from_a_stale_memory_read_does_not_outlive_the_window(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let interval = Duration::from_secs(5);
    let a = Cache::new(Arc::new(chain(&db, &clock, interval)), clock.clone());
    let b = Cache::new(Arc::new(chain(&db, &clock, interval)), clock.clone());
    let (inner_a, outer_a) = (a.bin(name("kernel")), a.bin(name("pages")));
    let settings = tag("config:card.settings");
    // What the database holds.
    let stored = std::sync::Mutex::new("public");
    let read_inner = || async {
        inner_a
            .get_or_compute_json("settings", || async {
                let now = (*stored.lock().expect("not poisoned")).to_owned();
                Ok(Computed::value(now, vec![settings.clone()]))
            })
            .await
            .expect("inner")
    };
    assert_eq!(read_inner().await.as_deref(), Some("public"));
    // B changes the settings at T.
    clock.advance(Duration::from_secs(1));
    *stored.lock().expect("not poisoned") = "private";
    b.invalidate_tags(std::slice::from_ref(&settings))
        .await
        .expect("invalidate");
    // Within the window A still serves the old settings from memory (the documented bound),
    // and a page rendered now is built from them…
    clock.advance(Duration::from_secs(1));
    let stale = read_inner().await;
    assert_eq!(stale.as_deref(), Some("public"));
    let page = || async {
        outer_a
            .get_or_compute_json("page", || async {
                let inner = read_inner().await.unwrap_or_default();
                Ok(Computed::value(
                    format!("page showing {inner}"),
                    vec![settings.clone()],
                ))
            })
            .await
            .expect("outer")
    };
    assert_eq!(page().await.as_deref(), Some("page showing public"));
    // …but once the window has passed, neither the settings nor the page built from them is
    // served, on A or through the database tier on B.
    clock.advance(interval);
    let outer_b = b.bin(name("pages"));
    assert_eq!(
        outer_b.get_json::<String>("page").await.expect("get"),
        None,
        "the stale page is served through the database tier"
    );
    assert_eq!(page().await.as_deref(), Some("page showing private"));
}

/// Thirtieth review W1: a sync reads the sequence, then the tags whose version moved since its
/// cursor. A tag has one row holding its newest version, so a tag invalidated at `S` and again
/// (at `S + 1`) between the two reads was read as "newer than `S`" and left out when the tag
/// read stopped at `S`: the instance took `S` as its view without the invalidation at `S` and
/// kept serving the tag's entries from memory for another interval — for as long as each sync
/// fell between two invalidations of a hot tag. Driven here exactly: the second invalidation
/// runs between the sync's two reads.
#[corlith_db::test]
async fn a_sync_between_two_invalidations_of_a_tag_sees_them(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let interval = Duration::from_secs(5);
    let back = database(&db, &clock);
    let pause = back.clone();
    let a = Cache::new(
        Arc::new(ChainBackend::new(
            MemoryLimits::default(),
            back,
            interval,
            clock.clone(),
        )),
        clock.clone(),
    );
    let b = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let c = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let menu = tag("config:menu.main");
    let bin = a.bin(name("kernel"));
    let value = std::sync::Mutex::new("old link");
    let read = || async {
        bin.get_or_compute_json("menus", || async {
            let now = (*value.lock().expect("not poisoned")).to_owned();
            Ok(Computed::value(now, vec![menu.clone()]))
        })
        .await
        .expect("read")
    };
    assert_eq!(read().await.as_deref(), Some("old link"));
    // B invalidates the menu; C invalidates it again while A's next sync is between its reads.
    *value.lock().expect("not poisoned") = "new link";
    b.invalidate_tags(std::slice::from_ref(&menu))
        .await
        .expect("invalidate");
    let again = menu.clone();
    pause.between_sync_reads(Box::new(move || {
        Box::pin(async move {
            c.invalidate_tags(&[again]).await.expect("invalidate again");
        })
    }));
    clock.advance(interval);
    assert_eq!(
        read().await.as_deref(),
        Some("new link"),
        "the sync that began after both invalidations still serves the old menu from memory"
    );
}

/// Thirtieth review W2: when the last sync is measured on the wall clock, a system clock stepped
/// back (an NTP correction, a restored virtual machine) suspends syncing until the clock catches
/// up, and the memory tier serves invalidated entries for as long. Measured on the monotonic
/// reading, a sync is due once the interval has passed, whatever the wall clock did.
#[corlith_db::test]
async fn a_wall_clock_stepped_back_does_not_suspend_syncing(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let interval = Duration::from_secs(5);
    let a = Cache::new(Arc::new(chain(&db, &clock, interval)), clock.clone());
    let b = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    let settings = tag("config:site");
    let bin = a.bin(name("kernel"));
    let value = std::sync::Mutex::new("old name");
    let read = || async {
        bin.get_or_compute_json("site", || async {
            let now = (*value.lock().expect("not poisoned")).to_owned();
            Ok(Computed::value(now, vec![settings.clone()]))
        })
        .await
        .expect("read")
    };
    assert_eq!(read().await.as_deref(), Some("old name"));
    // The system clock is corrected an hour back; then the settings change elsewhere.
    clock.set(clock.now() - chrono::TimeDelta::hours(1));
    *value.lock().expect("not poisoned") = "new name";
    b.invalidate_tags(std::slice::from_ref(&settings))
        .await
        .expect("invalidate");
    clock.advance(interval);
    assert_eq!(
        read().await.as_deref(),
        Some("new name"),
        "the memory tier stopped syncing when the wall clock stepped back"
    );
}

/// Thirtieth review W4(f): after an invalidation of its own, an instance syncs before its next
/// snapshot (its view is behind its own invalidation), so what it computes next is stamped at or
/// above that invalidation and is served from the cache — not stamped below it, invalid at once,
/// and computed again on every read until the next scheduled sync.
#[corlith_db::test]
async fn a_value_computed_after_an_own_invalidation_is_kept(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let a = Cache::new(
        Arc::new(chain(&db, &clock, Duration::from_secs(5))),
        clock.clone(),
    );
    let site = tag("config:site");
    let bin = a.bin(name("kernel"));
    let computed = std::sync::atomic::AtomicUsize::new(0);
    let read = || async {
        bin.get_or_compute_json("site", || async {
            computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Computed::value("name".to_owned(), vec![site.clone()]))
        })
        .await
        .expect("read")
    };
    read().await;
    a.invalidate_tags(std::slice::from_ref(&site))
        .await
        .expect("invalidate");
    // Within the interval: computed once after the invalidation, then served.
    for _ in 0..3 {
        read().await;
    }
    assert_eq!(
        computed.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "a value computed after the instance's own invalidation was stamped below it"
    );
    // The database tier holds it as valid too.
    let b = Cache::new(Arc::new(database(&db, &clock)), clock.clone());
    assert_eq!(
        b.bin(name("kernel"))
            .get_json::<String>("site")
            .await
            .expect("get")
            .as_deref(),
        Some("name")
    );
}

/// What each bin holds is told for both tiers of a chain, and goes when it is cleared.
#[corlith_db::test]
async fn each_bins_entries_and_bytes_are_told(db: Db) {
    migrated(&db).await;
    let clock = ManualClock::fixed();
    let cache = Cache::new(
        Arc::new(chain(&db, &clock, Duration::from_secs(1))),
        clock.clone(),
    );
    assert_eq!(cache.usage().await.expect("usage"), []);
    for (bin, keys) in [("pages", &["a", "b"][..]), ("data", &["a"][..])] {
        let bin = cache.bin(name(bin));
        for key in keys {
            let snapshot = bin.snapshot().await.expect("snapshot");
            assert!(
                bin.set(key, b"value".to_vec(), &SetOptions::default(), &snapshot)
                    .await
                    .expect("set")
            );
        }
    }
    let usage = cache.usage().await.expect("usage");
    let told: Vec<_> = usage
        .iter()
        .map(|bin| (bin.tier, bin.bin.as_str(), bin.entries))
        .collect();
    assert_eq!(
        told,
        [
            (Tier::Memory, "data", 1),
            (Tier::Memory, "pages", 2),
            (Tier::Database, "data", 1),
            (Tier::Database, "pages", 2),
        ]
    );
    assert!(usage.iter().all(|bin| bin.bytes >= 5 * bin.entries));
    for bin in ["pages", "data"] {
        cache.bin(name(bin)).clear().await.expect("cleared");
    }
    let left = cache.usage().await.expect("usage");
    assert!(left.iter().all(|bin| bin.entries == 0), "{left:?}");
}
