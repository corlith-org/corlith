//! Thirty-third review Z2: deleting a file — an erasure, a deletion through the library, a
//! garbage collection — is durable. The transaction that deletes the row records every stored
//! object (the original and each rendition) for removal; the objects are removed then and,
//! whatever fails, by later runs, which clear a record only once the store confirms the
//! object gone. Each test runs on the filesystem backend and on the S3-compatible object
//! store (the compose `objectstore` service; `TEST_S3_ENDPOINT` overrides it), on the backend
//! `TEST_DATABASE_URL` selects.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use common::*;
use corlith_cache::Clock;
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_media::{
    ByteRange, ByteReader, Derivatives, FINAL_PASS_AFTER, FileRecord, FileStore, HOLD_LEASE,
    ImageLimits, ImageRendition, MediaService, ObjectMeta, Operation, REMOVAL_CLAIM_LEASE,
    REMOVAL_RETRY_FIRST, RENDITION_HOLD_LEASE, S3Settings, S3Storage, Storage, StorageKey,
    StorageRegistry, UrlSigner,
};
use tokio::sync::Notify;
use uuid::Uuid;

/// A held store call: whether it is held after the call (deletions only), the notice that it
/// was reached, and the gate that releases it.
type Gate = (bool, Arc<Notify>, Arc<Notify>);

/// A detached deletion's notices: that it was reached, the gate that releases it, that it
/// completed, and that its caller stopped it (dropped it before it completed).
type Detached = (Arc<Notify>, Arc<Notify>, Arc<Notify>, Arc<Notify>);

/// Says `stopped` when dropped before it was disarmed: a caller that stopped a call.
struct Stopped(Option<Arc<Notify>>);

impl Drop for Stopped {
    fn drop(&mut self) {
        if let Some(stopped) = self.0.take() {
            stopped.notify_one();
        }
    }
}

/// Deletions succeed.
const WORKS: u8 = 0;
/// Deletions fail (a permission error, a timeout).
const FAILS: u8 = 1;
/// Deletions never return (the process is about to stop).
const HANGS: u8 = 2;

/// A store whose deletions can be made to fail or hang, and whose next write can be held.
#[derive(Debug)]
struct Faulty {
    inner: Arc<dyn Storage>,
    delete: AtomicU8,
    /// While set: the next `put` says it was reached, then waits to be released.
    hold: std::sync::Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
    /// While set: the next `put` writes its bytes, then says so and never returns (its writer
    /// stops there: the test drops it).
    stop_after_put: std::sync::Mutex<Option<Arc<Notify>>>,
    /// While set: the next `put` fails after writing nothing.
    fail_put: std::sync::atomic::AtomicBool,
    /// While set: the next `delete` (which always reaches the store) says it was reached and
    /// waits to be released, before (`false`) or after (`true`) it deletes.
    hold_delete: std::sync::Mutex<Option<Gate>>,
    /// While set: the next `delete` says it was reached and runs on in a task of its own, which
    /// waits to be released, deletes and says so — a deletion that carries on after its caller
    /// stopped waiting for it (a local unlink on the blocking pool, a request already sent).
    detached_delete: std::sync::Mutex<Option<Detached>>,
}

impl Faulty {
    fn new(inner: Arc<dyn Storage>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            delete: AtomicU8::new(WORKS),
            hold: std::sync::Mutex::new(None),
            stop_after_put: std::sync::Mutex::new(None),
            fail_put: std::sync::atomic::AtomicBool::new(false),
            hold_delete: std::sync::Mutex::new(None),
            detached_delete: std::sync::Mutex::new(None),
        })
    }

    /// Detach the next deletion: returns (reached, release, done, stopped).
    fn detach_next_delete(&self) -> Detached {
        let gate = (
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
        );
        *self.detached_delete.lock().expect("lock") = Some(gate.clone());
        gate
    }

    fn deletions(&self, mode: u8) {
        self.delete.store(mode, Ordering::SeqCst);
    }

    /// Hold the next deletion, before or `after` it deletes: returns (reached, release).
    fn hold_next_delete(&self, after: bool) -> (Arc<Notify>, Arc<Notify>) {
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.hold_delete.lock().expect("lock") =
            Some((after, Arc::clone(&reached), Arc::clone(&release)));
        (reached, release)
    }

    /// Hold the next write: returns (reached, release).
    fn hold_next_put(&self) -> (Arc<Notify>, Arc<Notify>) {
        let gate = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.hold.lock().expect("lock") = Some(gate.clone());
        gate
    }

    /// Stop the next write's writer once its bytes have landed: returns the notice that they
    /// have.
    fn stop_after_next_put(&self) -> Arc<Notify> {
        let landed = Arc::new(Notify::new());
        *self.stop_after_put.lock().expect("lock") = Some(Arc::clone(&landed));
        landed
    }
}

#[async_trait]
impl Storage for Faulty {
    async fn put(&self, key: &StorageKey, body: ByteReader) -> Result<ObjectMeta> {
        let gate = self.hold.lock().expect("lock").take();
        if let Some((reached, release)) = gate {
            reached.notify_one();
            release.notified().await;
        }
        if self.fail_put.swap(false, Ordering::SeqCst) {
            return Err(corlith_core::Error::storage("the store refused the write"));
        }
        let stop = self.stop_after_put.lock().expect("lock").take();
        let written = self.inner.put(key, body).await;
        if let Some(landed) = stop {
            landed.notify_one();
            std::future::pending::<()>().await;
        }
        written
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        self.inner.get(key, range).await
    }

    async fn delete(&self, key: &StorageKey) -> Result<()> {
        let detached = self.detached_delete.lock().expect("lock").take();
        if let Some((reached, release, done, stopped)) = detached {
            let (inner, key) = (Arc::clone(&self.inner), key.clone());
            let deletion = tokio::spawn(async move {
                release.notified().await;
                let deleted = inner.delete(&key).await;
                done.notify_one();
                deleted
            });
            let mut stopped = Stopped(Some(stopped));
            reached.notify_one();
            let deleted = deletion.await.expect("joined");
            stopped.0 = None;
            return deleted;
        }
        let gate = self.hold_delete.lock().expect("lock").take();
        if let Some((after, reached, release)) = gate {
            if !after {
                reached.notify_one();
                release.notified().await;
            }
            let deleted = self.inner.delete(key).await;
            if after {
                reached.notify_one();
                release.notified().await;
            }
            return deleted;
        }
        match self.delete.load(Ordering::SeqCst) {
            WORKS => self.inner.delete(key).await,
            FAILS => Err(corlith_core::Error::storage(
                "the store refused the deletion",
            )),
            _ => std::future::pending().await,
        }
    }

    async fn metadata(&self, key: &StorageKey) -> Result<Option<ObjectMeta>> {
        self.inner.metadata(key).await
    }
}

#[derive(Debug, Clone, Copy)]
enum Backend {
    Filesystem,
    ObjectStore,
}

const BACKENDS: [Backend; 2] = [Backend::Filesystem, Backend::ObjectStore];

fn s3_endpoint() -> String {
    std::env::var("TEST_S3_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:39009".to_owned())
}

/// An upload's row while its bytes are in flight.
struct InFlight {
    id: Uuid,
    storage_key: StorageKey,
}

/// A media service on `backend` (behind [`Faulty`]), with renditions.
struct Bench {
    env: Env,
    name: &'static str,
    plain: Arc<dyn Storage>,
    faulty: Arc<Faulty>,
    storages: StorageRegistry,
    files: FileStore,
    media: MediaService,
    derivatives: Derivatives,
}

async fn bench(db: Db, backend: Backend) -> Bench {
    let env = env(db).await;
    let (name, plain): (&'static str, Arc<dyn Storage>) = match backend {
        Backend::Filesystem => ("local", Arc::clone(&env.local) as Arc<dyn Storage>),
        Backend::ObjectStore => {
            let storage = S3Storage::new(&S3Settings {
                endpoint: s3_endpoint(),
                region: "us-east-1".to_owned(),
                bucket: "corlith".to_owned(),
                access_key_id: "corlith".to_owned(),
                secret_access_key: "corlith-secret".to_owned(),
                virtual_hosted_style: false,
                allow_http: true,
                prefix: format!("test-{}", Uuid::new_v4().simple()),
                timeout_secs: 10,
            })
            .expect("configured");
            if let Err(error) = storage.exists(&StorageKey::original(Uuid::now_v7())).await {
                panic!(
                    "the object store at {} is not reachable ({error}); run `docker compose up -d objectstore`",
                    s3_endpoint()
                );
            }
            ("s3", Arc::new(storage) as Arc<dyn Storage>)
        }
    };
    let faulty = Faulty::new(Arc::clone(&plain));
    let storages = StorageRegistry::new()
        .with(name, Arc::clone(&faulty) as Arc<dyn Storage>)
        .expect("registered");
    let files = env.files.clone();
    let media = MediaService::new(files.clone(), storages.clone(), name)
        .expect("service")
        .with_temp_dir(env.staging());
    let thumb = ImageRendition::new(
        Identifier::new("thumb").expect("valid"),
        vec![Operation::ScaleAndCrop {
            width: 4,
            height: 4,
        }],
    );
    let derivatives = Derivatives::new(
        media.clone(),
        vec![thumb],
        UrlSigner::new(&KEY).expect("key"),
    )
    .expect("renditions");
    Bench {
        env,
        name,
        plain,
        faulty,
        storages,
        files,
        media,
        derivatives,
    }
}

impl Bench {
    /// An uploaded image and its rendition: its stored objects.
    async fn image(&self, shade: u32) -> (FileRecord, Vec<StorageKey>) {
        let file = self
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(8 + shade, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let rendition = self
            .derivatives
            .generate("thumb", &file)
            .await
            .expect("a rendition");
        let keys = vec![file.storage_key.clone(), rendition.storage_key];
        for key in &keys {
            assert!(self.stored(key).await, "{} {key:?} is stored", self.name);
        }
        (file, keys)
    }

    async fn stored(&self, key: &StorageKey) -> bool {
        self.plain.exists(key).await.expect("checked")
    }

    /// Time passes: on this instance's clock and on the database's, which holds and removals
    /// are measured on.
    fn later(&self, by: Duration) {
        self.env.clock.advance(by);
        self.files.advance_database_clock(by);
    }
}

/// Tenth review A7: a picture a rendition is refused of was read whole, and tried in the one place
/// for renditions, by every request for it.
#[corlith_db::test]
async fn a7_a_refused_rendition_is_not_tried_again_for_a_while(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, _) = bench.image(1).await;
    let limits = ImageLimits {
        max_pixels: 1,
        ..ImageLimits::default()
    };
    let strict = Derivatives::new(
        bench.media.clone(),
        vec![ImageRendition::new(
            Identifier::new("tiny").expect("valid"),
            vec![Operation::ScaleAndCrop {
                width: 2,
                height: 2,
            }],
        )],
        UrlSigner::new(&KEY).expect("key"),
    )
    .expect("renditions")
    .with_limits(limits);
    let first = strict.generate("tiny", &file).await.expect_err("too large");
    assert!(matches!(first, Error::Validation(_)), "{first:?}");
    // Whoever reads the original from now on finds it gone.
    bench.plain.delete(&file.storage_key).await.expect("gone");
    let again = strict.generate("tiny", &file).await.expect_err("refused");
    assert!(
        matches!(again, Error::Validation(_)),
        "the original was read again: {again:?}"
    );
    bench.later(corlith_media::derivatives::REFUSED_FOR + Duration::from_secs(1));
    let later = strict.generate("tiny", &file).await.expect_err("tried");
    assert!(!matches!(later, Error::Validation(_)), "{later:?}");
}

/// Seventy-seventh review BR6: a rendition that ran out of time is not the picture's fault, so the
/// next page tries again. What no budget would allow is.
#[corlith_db::test]
async fn br6_a_slow_moment_is_not_remembered(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let rendition = || {
        let scale = Operation::ScaleAndCrop {
            width: 2,
            height: 2,
        };
        ImageRendition::new(Identifier::new("tiny").expect("valid"), vec![scale])
    };
    let with = |limits: ImageLimits| {
        let signer = UrlSigner::new(&KEY).expect("key");
        Derivatives::new(bench.media.clone(), vec![rendition()], signer)
            .expect("renditions")
            .with_limits(limits)
    };
    for (what, limits, remembered) in [
        // Every step costs next to nothing, and the time is over before the first.
        (
            "time",
            ImageLimits {
                max_millis: 1,
                throughput_percent: u32::MAX,
                ..ImageLimits::default()
            },
            false,
        ),
        // The model says that this picture takes longer than the whole budget, which is long enough
        // to come to that.
        (
            "cost",
            ImageLimits {
                max_millis: 2_000,
                throughput_percent: 1,
                ..ImageLimits::default()
            },
            true,
        ),
    ] {
        // Large enough that a millisecond is never enough for it.
        let file = bench
            .media
            .upload(
                &request("large.png", None, Some(Uuid::now_v7())),
                &png(2_000, 400)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let derivatives = with(limits);
        let first = derivatives.generate("tiny", &file).await;
        let first = first.expect_err(what);
        assert!(matches!(first, Error::Validation(_)), "{what}: {first:?}");
        // Whoever reads the original from now on finds it gone.
        bench.plain.delete(&file.storage_key).await.expect("gone");
        let again = derivatives.generate("tiny", &file).await.expect_err(what);
        assert_eq!(
            matches!(again, Error::Validation(_)),
            remembered,
            "{what}: {again:?}"
        );
    }
}

/// Z2 (exploit): an erasure whose store fails to delete. Before, the row was committed gone,
/// the failures were logged and dropped, and nothing anywhere recorded the objects left
/// behind. Now each object is recorded for removal with the row, the deletion reports them
/// pending, a run while the store still fails keeps them, and a run after it recovers removes
/// them and reports the erasure complete.
#[corlith_db::test]
async fn z2_a_failing_store_leaves_a_pending_removal_that_a_later_run_clears(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let (file, keys) = bench.image(u32::from(backend as u8)).await;
        bench.faulty.deletions(FAILS);
        let deleted = bench
            .files
            .delete(file.id, &bench.storages)
            .await
            .expect("the row is deleted")
            .expect("it existed");
        assert_eq!((deleted.objects, deleted.pending), (2, 2), "{backend:?}");
        for key in &keys {
            assert!(bench.stored(key).await, "{backend:?}: the store failed");
        }
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            2
        );
        // Not due before the retry wait; then due, and failing again.
        let early = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!((early.removed, early.failed), (0, 0), "{backend:?}");
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        let failing = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!((failing.removed, failing.failed), (0, 2), "{backend:?}");
        assert!(failing.erased.is_empty());
        // The second failure waits twice as long.
        bench.faulty.deletions(WORKS);
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        let too_early = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(too_early.removed, 0, "{backend:?}: backing off");
        bench.later(REMOVAL_RETRY_FIRST * 2);
        let recovered = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(recovered.removed, 2, "{backend:?}");
        for key in &keys {
            assert!(!bench.stored(key).await, "{backend:?}: {key:?} is gone");
        }
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            0,
            "{backend:?}: nothing waits to be removed but the last pass"
        );
        // Complete only after the last pass over its keys (thirty-fifth review AB3).
        assert!(recovered.erased.is_empty(), "{backend:?}: {recovered:?}");
        bench.later(FINAL_PASS_AFTER + Duration::from_secs(1));
        let last = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(last.erased, vec![file.id], "{backend:?}");
        // Reported again until the completion is recorded and cleared.
        assert_eq!(
            bench
                .files
                .remove_pending(&bench.storages, 100)
                .await
                .expect("ran")
                .erased,
            vec![file.id]
        );
        bench.files.clear_erased(&[file.id]).await.expect("cleared");
        assert!(
            bench
                .files
                .remove_pending(&bench.storages, 100)
                .await
                .expect("ran")
                .erased
                .is_empty()
        );
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            0
        );
    }
}

/// Z2: the process stops between the commit that deleted the row and the removal of the
/// objects (the deletion never returns; the task is dropped). After a restart — a new store
/// on the same database and objects — the removal job finds the record and removes them: the
/// object whose deletion was cut off once the stopped run's claim has lapsed
/// ([`REMOVAL_CLAIM_LEASE`]; thirty-fifth review AB1).
#[corlith_db::test]
async fn z2_a_stop_between_the_row_and_the_bytes_is_recovered_after_a_restart(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let (file, keys) = bench.image(10 + u32::from(backend as u8)).await;
        bench.faulty.deletions(HANGS);
        let stopped = tokio::time::timeout(
            Duration::from_secs(3),
            bench.files.delete(file.id, &bench.storages),
        )
        .await;
        assert!(stopped.is_err(), "{backend:?}: the deletion was cut off");
        assert!(
            bench.files.find(&[file.id]).await.expect("read").is_empty(),
            "{backend:?}: the row is gone"
        );
        for key in &keys {
            assert!(bench.stored(key).await, "{backend:?}: not removed yet");
        }
        // A new process: a new store and registry on the same database and objects.
        let restarted = FileStore::new(
            bench.env.db.clone(),
            Arc::clone(&bench.env.clock) as Arc<dyn Clock>,
        );
        let storages = StorageRegistry::new()
            .with(bench.name, Arc::clone(&bench.plain))
            .expect("registered");
        let early = restarted.remove_pending(&storages, 100).await.expect("ran");
        assert_eq!(
            early.removed, 1,
            "{backend:?}: the object the stopped run claimed waits for its claim to lapse"
        );
        restarted.advance_database_clock(REMOVAL_CLAIM_LEASE + Duration::from_secs(1));
        let report = restarted.remove_pending(&storages, 100).await.expect("ran");
        assert_eq!(report.removed, 1, "{backend:?}");
        for key in &keys {
            assert!(!bench.stored(key).await, "{backend:?}: {key:?} removed");
        }
        restarted.advance_database_clock(FINAL_PASS_AFTER + Duration::from_secs(1));
        let last = restarted.remove_pending(&storages, 100).await.expect("ran");
        assert_eq!(last.erased, vec![file.id]);
        restarted.clear_erased(&[file.id]).await.expect("cleared");
    }
}

/// Z2 (exploit): a rendition is being written while its file is deleted, and the store
/// refuses the renderer's clean-up. Before, the renderer's `let _ = delete` dropped the
/// failure: the rendition's bytes stayed, recorded nowhere. Now it was recorded for removal
/// before it was written; the deletion turns that into a removal due now, which a later run
/// completes.
#[corlith_db::test]
async fn z2_a_rendition_racing_its_files_deletion_leaves_no_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(20 + u32::from(backend as u8), 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let (reached, release) = bench.faulty.hold_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        bench
            .files
            .delete(file.id, &bench.storages)
            .await
            .expect("deleted")
            .expect("it existed");
        bench.faulty.deletions(FAILS);
        release.notify_one();
        let rendered = rendering.await.expect("joined");
        assert!(
            matches!(rendered, Err(corlith_core::Error::NotFound(_))),
            "{backend:?}: {rendered:?}"
        );
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            1,
            "{backend:?}: the rendition's bytes are recorded for removal"
        );
        bench.faulty.deletions(WORKS);
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.removed, 1, "{backend:?}");
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            0
        );
        let rendition = StorageKey::derivative(
            &Identifier::new("thumb").expect("valid"),
            &bench
                .derivatives
                .rendition("thumb")
                .expect("defined")
                .digest()
                .expect("digest"),
            file.id,
            "png",
        )
        .expect("key");
        assert!(!bench.stored(&rendition).await, "{backend:?}");
    }
}

impl Bench {
    /// The row an upload of `owner`'s inserted, read from the table itself (the library does
    /// not list a file whose bytes are still in flight: thirty-fifth review AB2).
    async fn row_of(&self, owner: Uuid) -> InFlight {
        use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
        let (id,): (Uuid,) = self
            .env
            .db
            .fetch_one(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("owner_id").eq(owner))
                    .order_by("id", Order::Desc)
                    .limit(1)
                    .to_owned(),
            )
            .await
            .expect("the row is there");
        InFlight {
            id,
            storage_key: StorageKey::original(id),
        }
    }

    /// Whether file `id`'s row exists (whatever its state).
    async fn row_exists(&self, id: Uuid) -> bool {
        use corlith_db::sea_query::{Expr, ExprTrait, Query};
        self.env
            .db
            .fetch_optional::<(Uuid,)>(
                &Query::select()
                    .column("id")
                    .from("files")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .expect("read")
            .is_some()
    }

    /// Start uploading a new image of `owner`'s and hold its write in the store: the upload's
    /// task and the row it inserted, and the gate that lets the write go on.
    async fn held_upload(
        &self,
        owner: Uuid,
        shade: u32,
    ) -> (
        tokio::task::JoinHandle<Result<corlith_media::Upload>>,
        InFlight,
        Arc<Notify>,
    ) {
        let (reached, release) = self.faulty.hold_next_put();
        let uploading = {
            let media = self.media.clone();
            tokio::spawn(async move {
                media
                    .upload(
                        &request("photo.png", None, Some(owner)),
                        &png(40 + shade, 9)[..],
                        &images_only(),
                    )
                    .await
            })
        };
        reached.notified().await;
        let row = self.row_of(owner).await;
        (uploading, row, release)
    }

    async fn usage_of(&self, owner: Uuid) -> (u64, u64) {
        let usage = self.files.usage(Some(owner)).await.expect("read");
        (usage.files, usage.bytes)
    }
}

/// Thirty-fourth review AA1 (exploit): the uploader deletes their own file from the library
/// while its bytes are being written (the row is visible, the write is held in the store).
/// Before, the deletion recorded the original for removal, found it missing ("missing counts
/// as gone") and cleared the record; the write then landed under a key no row and no removal
/// record names, counted in no quota. Now the original is held before it is written: the
/// deletion's removal waits for the write, and the upload removes its own bytes once it sees
/// its file gone.
#[corlith_db::test]
async fn aa1_an_upload_deleted_while_its_bytes_are_written_leaves_no_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let (uploading, row, release) = bench.held_upload(owner, backend as u32).await;
        assert!(
            bench
                .files
                .delete_unreferenced(row.id, &bench.storages)
                .await
                .expect("the owner may delete it"),
            "{backend:?}: deleted"
        );
        release.notify_one();
        let uploaded = uploading.await.expect("joined");
        assert!(
            !bench.stored(&row.storage_key).await,
            "{backend:?}: the bytes of a deleted upload are not left behind"
        );
        assert!(
            matches!(uploaded, Err(corlith_core::Error::NotFound(_))),
            "{backend:?}: the upload reports its file gone: {uploaded:?}"
        );
        assert_eq!(bench.usage_of(owner).await, (0, 0), "{backend:?}");
        assert_eq!(
            bench.files.pending_removals(row.id).await.expect("read"),
            0,
            "{backend:?}: nothing is left to remove"
        );
    }
}

/// AA1 (exploit): an administrator erases a file whose bytes are still being written. Before,
/// the erasure completed at once (nothing pending) and was reported erased — the audit's
/// `erased` — and the bytes arrived afterwards. Now the original is pending while its write is
/// held, the erasure is not reported complete until the bytes are gone, and the upload removes
/// them.
#[corlith_db::test]
async fn aa1_an_erasure_during_an_upload_is_complete_only_once_its_bytes_are_gone(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let (uploading, row, release) = bench.held_upload(owner, 3 + backend as u32).await;
        let deleted = bench
            .files
            .delete(row.id, &bench.storages)
            .await
            .expect("erased")
            .expect("it existed");
        let early = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            early.erased.is_empty(),
            "{backend:?}: not erased while its bytes are in flight"
        );
        assert_eq!(
            (deleted.objects, deleted.pending),
            (1, 1),
            "{backend:?}: the original is still being written"
        );
        release.notify_one();
        let uploaded = uploading.await.expect("joined");
        assert!(
            matches!(uploaded, Err(corlith_core::Error::NotFound(_))),
            "{backend:?}: {uploaded:?}"
        );
        assert!(!bench.stored(&row.storage_key).await, "{backend:?}");
        // Complete after the last pass over its key (thirty-fifth review AB3).
        bench.later(FINAL_PASS_AFTER + Duration::from_secs(1));
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.erased, vec![row.id], "{backend:?}: now complete");
        bench.files.clear_erased(&[row.id]).await.expect("cleared");
        assert_eq!(bench.usage_of(owner).await, (0, 0), "{backend:?}");
    }
}

/// AA1 (abuse): an uploader who loops upload-and-delete-while-writing neither grows the store
/// nor escapes the quota: every object written is gone, and the quota counts nothing.
#[corlith_db::test]
async fn aa1_looping_upload_and_delete_does_not_grow_the_store(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let mut keys = Vec::new();
        for round in 0..5 {
            let (uploading, row, release) = bench
                .held_upload(owner, 10 + round * 2 + backend as u32)
                .await;
            bench
                .files
                .delete_unreferenced(row.id, &bench.storages)
                .await
                .expect("deleted");
            release.notify_one();
            let _ = uploading.await.expect("joined");
            keys.push((row.id, row.storage_key));
        }
        for (id, key) in &keys {
            assert!(!bench.stored(key).await, "{backend:?}: {key:?} is gone");
            assert_eq!(
                bench.files.pending_removals(*id).await.expect("read"),
                0,
                "{backend:?}: nothing waits to be removed"
            );
        }
        assert_eq!(bench.usage_of(owner).await, (0, 0), "{backend:?}");
    }
}

/// The key of the `thumb` rendition of `file` (a PNG).
fn thumb_key(bench: &Bench, file: &FileRecord) -> StorageKey {
    StorageKey::derivative(
        &Identifier::new("thumb").expect("valid"),
        &bench
            .derivatives
            .rendition("thumb")
            .expect("defined")
            .digest()
            .expect("digest"),
        file.id,
        "png",
    )
    .expect("key")
}

/// Thirty-fourth review AA2 a (exploit): a recorded rendition whose bytes went missing is
/// rendered again, and the file is erased while that write is held. Before, the erasure's
/// record replaced the renderer's hold, found the object missing and completed: `erased` was
/// reported, and the bytes landed afterwards with no record. Now the erasure's record keeps the
/// hold: the erasure is not complete until the renderer, finding its file gone, removes them.
#[corlith_db::test]
async fn aa2_a_regenerated_rendition_racing_an_erasure_leaves_no_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let (file, keys) = bench.image(50 + backend as u32).await;
        bench
            .plain
            .delete(&keys[1])
            .await
            .expect("the bytes are lost");
        let (reached, release) = bench.faulty.hold_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        bench
            .files
            .delete(file.id, &bench.storages)
            .await
            .expect("erased")
            .expect("it existed");
        let early = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            early.erased.is_empty(),
            "{backend:?}: not erased while a rendition is being written"
        );
        release.notify_one();
        let rendered = rendering.await.expect("joined");
        assert!(
            !bench.stored(&keys[1]).await,
            "{backend:?}: the rendition's bytes do not outlive the file"
        );
        assert!(
            matches!(rendered, Err(corlith_core::Error::NotFound(_))),
            "{backend:?}: {rendered:?}"
        );
        // Complete after the last pass over its keys (thirty-fifth review AB3).
        bench.later(FINAL_PASS_AFTER + Duration::from_secs(1));
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.erased, vec![file.id], "{backend:?}: now complete");
        bench.files.clear_erased(&[file.id]).await.expect("cleared");
    }
}

/// AA2 b (exploit): a renderer stalls past its lease; the removal job takes the hold, and the
/// file is then erased. Before, the late write landed with no record (the lost rendition's
/// `UPDATE` found none) and stayed. Now the renderer, finding its hold taken and its file gone,
/// records its own object for removal and removes it.
#[corlith_db::test]
async fn aa2_a_renderer_resuming_after_its_lease_with_its_file_erased_leaves_no_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(60 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let key = thumb_key(&bench, &file);
        let (reached, release) = bench.faulty.hold_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        // The lease (an hour) is over: the job takes the hold.
        bench.files.stall_writers(true);
        bench.later(Duration::from_secs(3601));
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        bench
            .files
            .delete(file.id, &bench.storages)
            .await
            .expect("erased")
            .expect("it existed");
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        bench
            .files
            .clear_erased(&report.erased)
            .await
            .expect("cleared");
        release.notify_one();
        let rendered = rendering.await.expect("joined");
        assert!(
            !bench.stored(&key).await,
            "{backend:?}: a late write does not outlive its file"
        );
        assert!(rendered.is_err(), "{backend:?}: {rendered:?}");
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(
            bench.files.pending_removals(file.id).await.expect("read"),
            0,
            "{backend:?}"
        );
    }
}

/// AA2: the removal job never removes an object whose writer's lease still runs, whatever
/// recorded it; the write is then confirmed and the rendition served from its bytes.
#[corlith_db::test]
async fn aa2_a_live_hold_is_never_removed_under_its_writer(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(70 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let (reached, release) = bench.faulty.hold_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        // Within the rendition's lease (thirty-sixth review AC4: shorter than an upload's).
        let within = RENDITION_HOLD_LEASE - Duration::from_secs(60);
        bench.later(within);
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!((report.removed, report.failed), (0, 0), "{backend:?}");
        release.notify_one();
        let rendition = rendering.await.expect("joined").expect("rendered");
        assert!(bench.stored(&rendition.storage_key).await, "{backend:?}");
        bench.later(within);
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            bench.stored(&rendition.storage_key).await,
            "{backend:?}: kept"
        );
    }
}

/// A rendition write held in the store and a removal run started once its lease is over:
/// the bench, the file, the rendition's key, the renderer, the removal run, and the gates.
struct LeaseRace {
    file: FileRecord,
    key: StorageKey,
    rendering: tokio::task::JoinHandle<Result<corlith_media::DerivativeRecord>>,
    removing: tokio::task::JoinHandle<Result<corlith_media::RemovalReport>>,
    release_put: Arc<Notify>,
    release_delete: Arc<Notify>,
}

async fn lease_race(bench: &Bench, shade: u32, delete_after: bool) -> LeaseRace {
    let file = bench
        .media
        .upload(
            &request("photo.png", None, Some(Uuid::now_v7())),
            &png(shade, 8)[..],
            &images_only(),
        )
        .await
        .expect("uploaded")
        .file;
    let key = thumb_key(bench, &file);
    let (put_reached, release_put) = bench.faulty.hold_next_put();
    let rendering = {
        let (derivatives, file) = (bench.derivatives.clone(), file.clone());
        tokio::spawn(async move { derivatives.generate("thumb", &file).await })
    };
    put_reached.notified().await;
    bench.files.stall_writers(true);
    bench.later(Duration::from_secs(3601));
    let (delete_reached, release_delete) = bench.faulty.hold_next_delete(delete_after);
    let removing = {
        let (files, storages) = (bench.files.clone(), bench.storages.clone());
        tokio::spawn(async move { files.remove_pending(&storages, 100).await })
    };
    delete_reached.notified().await;
    LeaseRace {
        file,
        key,
        rendering,
        removing,
        release_put,
        release_delete,
    }
}

/// Thirty-fourth review AA7: the removal job takes a rendition's hold once its lease is over
/// and is about to delete the object when the stalled renderer's write lands. Before, the job
/// checked ownership without a lock and the renderer recorded the rendition regardless, so the
/// job deleted a recorded rendition's bytes. Now the renderer confirms only while the hold is
/// its own: it gives the object up instead, and no rendition is ever recorded without bytes.
#[corlith_db::test]
async fn aa7_a_renderer_whose_hold_was_taken_never_records_a_rendition_without_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let race = lease_race(&bench, 90 + backend as u32, false).await;
        race.release_put.notify_one();
        let rendered = race.rendering.await.expect("joined");
        race.release_delete.notify_one();
        race.removing.await.expect("joined").expect("ran");
        let recorded = bench
            .files
            .derivative(
                race.file.id,
                &Identifier::new("thumb").expect("valid"),
                &bench
                    .derivatives
                    .rendition("thumb")
                    .expect("defined")
                    .digest()
                    .expect("digest"),
            )
            .await
            .expect("read");
        assert!(
            recorded.is_none() || bench.stored(&race.key).await,
            "{backend:?}: a recorded rendition has its bytes ({rendered:?})"
        );
        assert!(rendered.is_err(), "{backend:?}: the renderer lost its hold");
    }
}

/// AA7: the removal job deletes the object (still missing), and before it marks the record
/// removed, the stalled renderer's write lands and is given up, but the store refuses the
/// renderer's own removal. Before, the job marked the record removed whatever happened in
/// between, and the bytes stayed with no pending record. Now it marks it only while the hold
/// is still its own: the record stays due and a later run removes the bytes.
#[corlith_db::test]
async fn aa7_a_removal_never_marks_gone_an_object_given_up_after_it_deleted(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let race = lease_race(&bench, 100 + backend as u32, true).await;
        bench.faulty.deletions(FAILS);
        race.release_put.notify_one();
        let rendered = race.rendering.await.expect("joined");
        assert!(rendered.is_err(), "{backend:?}");
        assert!(
            bench.stored(&race.key).await,
            "{backend:?}: not removed yet"
        );
        race.release_delete.notify_one();
        race.removing.await.expect("joined").expect("ran");
        bench.faulty.deletions(WORKS);
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            !bench.stored(&race.key).await,
            "{backend:?}: the bytes given up are removed"
        );
        assert_eq!(
            bench
                .files
                .pending_removals(race.file.id)
                .await
                .expect("read"),
            0,
            "{backend:?}"
        );
    }
}

/// Thirty-fifth review AB1's "give-up during a live claim", tested on its own (thirty-sixth
/// review): the removal job claims a lapsed renderer's rendition and deletes it (nothing there
/// yet); before it records the object gone, the renderer's write lands and is given up. The
/// give-up marks the record to be removed again once the claim ends, and the job, seeing that,
/// leaves it due instead of removed: the very next run removes the late bytes. If either half
/// were missing, the record would be marked removed and the bytes would stay until its last
/// pass, two hours later.
#[corlith_db::test]
async fn a_give_up_during_a_live_claim_leaves_the_object_due_at_once(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let race = lease_race(&bench, 104 + backend as u32, true).await;
        race.release_put.notify_one();
        assert!(
            race.rendering.await.expect("joined").is_err(),
            "{backend:?}: the renderer lost its hold"
        );
        assert!(
            bench.stored(&race.key).await,
            "{backend:?}: its bytes landed after the job's deletion"
        );
        race.release_delete.notify_one();
        race.removing.await.expect("joined").expect("ran");
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            !bench.stored(&race.key).await,
            "{backend:?}: the next run removes the late bytes, without waiting for a last pass"
        );
    }
}

/// Thirty-sixth review AC1 (exploit): the removal job's deletion of a rendition does not answer
/// within its wait, but is not stopped by the job no longer waiting (a hung unlink completes
/// later; a request already sent is carried out). Before, the job released its claim at once, a
/// renderer took the key and recorded the rendition, and the late deletion then removed its
/// bytes. Now the claim stays until the deletion has ended: the renderer waits, and the rendition
/// it records keeps its bytes.
#[corlith_db::test]
async fn ac1_a_deletion_that_outlives_its_wait_never_removes_a_rendition_written_after(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(150 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        // A render whose write fails, and whose clean-up the store refuses: its record stays,
        // due again after the retry wait.
        bench.faulty.fail_put.store(true, Ordering::SeqCst);
        bench.faulty.deletions(FAILS);
        assert!(bench.derivatives.generate("thumb", &file).await.is_err());
        bench.faulty.deletions(WORKS);
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        bench.files.wait_for_deletions(Duration::from_millis(300));
        let (reached, release, done, _) = bench.faulty.detach_next_delete();
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(
            report.failed, 1,
            "{backend:?}: the deletion did not answer in time"
        );
        reached.notified().await;
        let derivatives = bench.derivatives.clone().with_wait(Duration::from_secs(1));
        let first = derivatives.generate("thumb", &file).await;
        // The late deletion completes.
        release.notify_one();
        done.notified().await;
        let rendition = match first {
            Ok(rendition) => rendition,
            Err(_) => {
                // The claim ends with the deletion: the renderer gets the key then.
                let mut rendered = derivatives.generate("thumb", &file).await;
                for _ in 0..50 {
                    if rendered.is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    rendered = derivatives.generate("thumb", &file).await;
                }
                rendered.expect("rendered once the deletion ended")
            }
        };
        assert!(
            recorded_thumb(&bench, &file).await.is_some(),
            "{backend:?}: recorded"
        );
        assert!(
            bench.stored(&rendition.storage_key).await,
            "{backend:?}: a recorded rendition keeps its bytes"
        );
    }
}

/// A rendition whose removal is due, for a removal run: (file, its rendition's key). Its render
/// failed and its clean-up was refused, so its record stays, due after the retry wait.
async fn due_rendition(bench: &Bench, shade: u32) -> FileRecord {
    let file = bench
        .media
        .upload(
            &request("photo.png", None, Some(Uuid::now_v7())),
            &png(shade, 8)[..],
            &images_only(),
        )
        .await
        .expect("uploaded")
        .file;
    bench.faulty.fail_put.store(true, Ordering::SeqCst);
    bench.faulty.deletions(FAILS);
    assert!(bench.derivatives.generate("thumb", &file).await.is_err());
    bench.faulty.deletions(WORKS);
    file
}

/// Waits for `notice`, at most `within`: whether it came.
async fn within(notice: &Notify, within: Duration) -> bool {
    tokio::time::timeout(within, notice.notified())
        .await
        .is_ok()
}

/// Thirty-seventh review AD12 (exploit): a deletion the removal job stopped waiting for runs on
/// under a claim it renews. When the renewals fail — the database does not answer — the claim
/// would run out while the deletion still runs, and a writer could take the key under it. Now the
/// deletion is stopped before its claim can lapse (with a quarter of the lease to spare), and the
/// claim is left to run out, not released. Before, it ran on, its renewals failing, for as long
/// as the store took.
#[corlith_db::test]
async fn ad12_a_deletion_whose_claim_cannot_be_renewed_is_stopped_before_it_lapses(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let _file = due_rendition(&bench, 170 + backend as u32).await;
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        bench.files.wait_for_deletions(Duration::from_millis(200));
        bench.files.bound_detached_deletions(
            Duration::from_millis(1200),
            Duration::from_secs(3600),
            4,
        );
        bench.files.fail_claim_renewals(true);
        let (reached, _release, done, stopped) = bench.faulty.detach_next_delete();
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.failed, 1, "{backend:?}: it did not answer in time");
        reached.notified().await;
        assert_eq!(
            bench.files.detached_deletions(),
            1,
            "{backend:?}: it runs on"
        );
        assert!(
            within(&stopped, Duration::from_secs(10)).await,
            "{backend:?}: the deletion was stopped before its claim lapsed"
        );
        assert_eq!(bench.files.detached_deletions(), 0, "{backend:?}");
        assert!(
            !within(&done, Duration::from_millis(100)).await,
            "{backend:?}: it never completed"
        );
        bench.files.fail_claim_renewals(false);
    }
}

/// Thirty-eighth review AE7 (exploit): the same, but the renewal does not fail — it never
/// returns (the database took the statement and does not answer). Before, the loop was parked in
/// that await: the lapse check, the limit and the deletion's own end went unobserved, the claim ran
/// out and the deletion ran on past it. Now a renewal that has not answered by the time the claim
/// would have a quarter of its lease left counts as failed, and the deletion is stopped then.
#[corlith_db::test]
async fn ae7_a_deletion_whose_claim_renewal_hangs_is_stopped_before_it_lapses(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let _file = due_rendition(&bench, 175 + backend as u32).await;
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        bench.files.wait_for_deletions(Duration::from_millis(200));
        bench.files.bound_detached_deletions(
            Duration::from_millis(1200),
            Duration::from_secs(3600),
            4,
        );
        bench.files.hang_claim_renewals(true);
        let (reached, _release, done, stopped) = bench.faulty.detach_next_delete();
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.failed, 1, "{backend:?}: it did not answer in time");
        reached.notified().await;
        assert_eq!(
            bench.files.detached_deletions(),
            1,
            "{backend:?}: it runs on"
        );
        assert!(
            within(&stopped, Duration::from_secs(10)).await,
            "{backend:?}: the deletion was stopped before its claim lapsed, its renewal hanging"
        );
        assert_eq!(bench.files.detached_deletions(), 0, "{backend:?}");
        assert!(
            !within(&done, Duration::from_millis(100)).await,
            "{backend:?}: it never completed"
        );
        bench.files.hang_claim_renewals(false);
    }
}

/// Thirty-eighth review AE7, the residual: a deletion stopped while it ran is not recalled — the
/// store may still carry it out once its claim has run out and a renderer has written the
/// rendition again under a new hold. Nothing but time bounds that, so the key is looked at again
/// after the old claim's end: the missing bytes are reported (and logged), and the rendition is
/// rendered again on its next request. Before, nothing looked, and nothing said it.
#[corlith_db::test]
async fn ae7_a_late_deletion_landing_on_a_fresh_rendition_is_found_and_reported(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = due_rendition(&bench, 200 + backend as u32).await;
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        bench.files.wait_for_deletions(Duration::from_millis(200));
        bench.files.bound_detached_deletions(
            Duration::from_millis(3000),
            Duration::from_secs(3600),
            4,
        );
        bench.files.fail_claim_renewals(true);
        let (reached, release, done, stopped) = bench.faulty.detach_next_delete();
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(report.failed, 1, "{backend:?}: it did not answer in time");
        reached.notified().await;
        assert!(
            within(&stopped, Duration::from_secs(10)).await,
            "{backend:?}: stopped, its claim left to run out"
        );
        bench.files.fail_claim_renewals(false);
        // The claim runs out; a renderer writes the rendition again under a hold of its own.
        bench.later(REMOVAL_CLAIM_LEASE + Duration::from_secs(1));
        let fresh = bench
            .derivatives
            .generate("thumb", &file)
            .await
            .expect("rendered again");
        assert!(bench.stored(&fresh.storage_key).await, "{backend:?}");
        // The stopped deletion lands now, on the fresh bytes.
        release.notify_one();
        assert!(within(&done, Duration::from_secs(10)).await, "{backend:?}");
        assert!(
            !bench.stored(&fresh.storage_key).await,
            "{backend:?}: removed late"
        );
        let lost = format!("{}:{}", bench.name, fresh.storage_key.as_str());
        let mut reported = Vec::new();
        for _ in 0..100 {
            reported.extend(
                bench
                    .files
                    .remove_pending(&bench.storages, 100)
                    .await
                    .expect("ran")
                    .lost,
            );
            if reported.contains(&lost) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            reported,
            [lost],
            "{backend:?}: found missing and reported once"
        );
        let again = bench
            .derivatives
            .generate("thumb", &file)
            .await
            .expect("rendered on its next request");
        assert!(bench.stored(&again.storage_key).await, "{backend:?}");
    }
}

/// Thirty-seventh review AD12: a deletion that never answers is not waited for, nor its claim
/// renewed, for ever: after its limit it is stopped and its claim left to run out.
#[corlith_db::test]
async fn ad12_a_deletion_that_never_ends_is_stopped_after_its_limit(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let _file = due_rendition(&bench, 180).await;
    bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    bench.files.wait_for_deletions(Duration::from_millis(200));
    bench
        .files
        .bound_detached_deletions(Duration::from_secs(300), Duration::from_millis(800), 4);
    let (reached, _release, done, stopped) = bench.faulty.detach_next_delete();
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.failed, 1);
    reached.notified().await;
    assert!(
        within(&stopped, Duration::from_secs(10)).await,
        "stopped after its limit"
    );
    assert_eq!(bench.files.detached_deletions(), 0);
    assert!(!within(&done, Duration::from_millis(100)).await);
    // Its claim was left to run out: the record is not due again before it has.
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(
        (report.removed, report.failed),
        (0, 0),
        "still claimed: {report:?}"
    );
}

/// Thirty-seventh review AD12: a hung store does not gather one running deletion and one claim
/// renewal per due object without bound: past the cap, a deletion that does not answer is
/// stopped at once and its claim left to run out.
#[corlith_db::test]
async fn ad12_detached_deletions_are_capped(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let _one = due_rendition(&bench, 190).await;
    let _two = due_rendition(&bench, 191).await;
    bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    bench.files.wait_for_deletions(Duration::from_millis(200));
    bench
        .files
        .bound_detached_deletions(Duration::from_secs(300), Duration::from_secs(3600), 1);
    // Every deletion hangs: the first is detached, the second finds the cap reached.
    bench.faulty.deletions(HANGS);
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.failed, 2, "{report:?}");
    assert_eq!(
        bench.files.detached_deletions(),
        1,
        "one runs on; the other was stopped"
    );
    bench.faulty.deletions(WORKS);
}

/// Thirty-fourth review AA3 (exploit): an upload whose write fails cleans up after itself.
/// Before, the clean-up was an erasure (`purge`): the next removal run reported the file
/// erased — an audited erasure nobody asked for. Now it is an ordinary deletion.
#[corlith_db::test]
async fn aa3_a_failed_uploads_clean_up_is_not_an_erasure(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        bench.faulty.fail_put.store(true, Ordering::SeqCst);
        let uploaded = bench
            .media
            .upload(
                &request("photo.png", None, Some(owner)),
                &png(80 + backend as u32, 8)[..],
                &images_only(),
            )
            .await;
        assert!(uploaded.is_err(), "{backend:?}: the write failed");
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            report.erased.is_empty(),
            "{backend:?}: nothing was erased: {report:?}"
        );
        assert_eq!(bench.usage_of(owner).await, (0, 0), "{backend:?}");
        assert!(
            bench
                .files
                .list(Some(owner), 0, 10)
                .await
                .expect("listed")
                .files
                .is_empty(),
            "{backend:?}: no row is left"
        );
    }
}

/// Z2: a removal the store keeps refusing is listed as stuck once it is older than asked.
#[corlith_db::test]
async fn z2_a_removal_that_keeps_failing_is_listed_as_stuck(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, _) = bench.image(30).await;
    bench.faulty.deletions(FAILS);
    bench
        .files
        .delete(file.id, &bench.storages)
        .await
        .expect("deleted")
        .expect("it existed");
    let hour = Duration::from_secs(3600);
    let (listed, total) = bench.files.stuck_removals(hour, 10).await.expect("read");
    assert!(listed.is_empty() && total == 0, "not stuck yet");
    bench.later(hour + Duration::from_secs(1));
    let (listed, total) = bench.files.stuck_removals(hour, 1).await.expect("read");
    assert_eq!(total, 2);
    assert_eq!(listed.len(), 1, "at most the limit");
    assert_eq!(listed[0].file_id, file.id);
    assert_eq!(listed[0].cause, "purge");
}

/// Thirty-fourth review AA9: a deletion says what named the file as it was deleted, read in the
/// deleting transaction after its row was locked (the audit's `completed` record carries it),
/// not what a read before it saw.
#[corlith_db::test]
async fn aa9_a_deletion_says_what_named_the_file_as_it_was_deleted(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, _) = bench.image(110).await;
    let mut tx = bench.env.db.begin_write().await.expect("began");
    bench
        .files
        .record_held_in(&mut tx, "config:logo", &[file.id])
        .await
        .expect("recorded");
    tx.commit().await.expect("committed");
    let deleted = bench
        .files
        .delete(file.id, &bench.storages)
        .await
        .expect("erased")
        .expect("it existed");
    let named_by: Vec<(&str, &str)> = deleted
        .named_by
        .iter()
        .map(|reference| {
            (
                reference.entity_type.as_str(),
                reference.field_name.as_str(),
            )
        })
        .collect();
    assert_eq!(named_by, vec![("~config", corlith_media::KEPT)]);
}

/// The `thumb` rendition of `file` as recorded, if it is.
async fn recorded_thumb(
    bench: &Bench,
    file: &FileRecord,
) -> Option<corlith_media::DerivativeRecord> {
    bench
        .files
        .derivative(
            file.id,
            &Identifier::new("thumb").expect("valid"),
            &bench
                .derivatives
                .rendition("thumb")
                .expect("defined")
                .digest()
                .expect("digest"),
        )
        .await
        .expect("read")
}

/// Thirty-fifth review AB1 a (exploit): the removal job has taken a rendition's record (left due
/// by an earlier render whose removal the store refused) and is deleting its object when a
/// renderer asks for the rendition again. Before, the renderer's hold overwrote the job's claim,
/// it wrote and recorded the rendition, and the job's deletion then landed on the recorded
/// rendition's bytes. Now a hold is taken only where no live hold or claim is: the renderer waits
/// for the job, then writes, and the rendition it records has its bytes.
#[corlith_db::test]
async fn ab1_a_renderer_never_takes_an_object_the_removal_job_is_deleting(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(120 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        // A render whose write fails, and whose clean-up the store refuses: its record stays,
        // due again after the retry wait.
        bench.faulty.fail_put.store(true, Ordering::SeqCst);
        bench.faulty.deletions(FAILS);
        assert!(bench.derivatives.generate("thumb", &file).await.is_err());
        bench.faulty.deletions(WORKS);
        bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
        // The job claims the record and is about to delete the object.
        let (delete_reached, release_delete) = bench.faulty.hold_next_delete(false);
        let removing = {
            let (files, storages) = (bench.files.clone(), bench.storages.clone());
            tokio::spawn(async move { files.remove_pending(&storages, 100).await })
        };
        delete_reached.notified().await;
        let mut rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        // The renderer either finishes at once (it took the object from under the job) or
        // waits for the job.
        let early = tokio::time::timeout(Duration::from_secs(2), &mut rendering).await;
        release_delete.notify_one();
        removing.await.expect("joined").expect("ran");
        let rendered = match early {
            Ok(joined) => joined.expect("joined"),
            Err(_) => rendering.await.expect("joined"),
        };
        let rendition = rendered.expect("rendered");
        assert!(
            recorded_thumb(&bench, &file).await.is_some(),
            "{backend:?}: recorded"
        );
        assert!(
            bench.stored(&rendition.storage_key).await,
            "{backend:?}: a recorded rendition has its bytes"
        );
    }
}

/// AB1 b (exploit): two instances render the same new rendition at once (two visitors behind a
/// load balancer). Before, the second's hold overwrote the first's, and the first, finding its
/// hold gone, gave the object up: it failed (and its give-up cleared whatever hold was there).
/// Now the second waits for the first and reuses its result: both succeed.
#[corlith_db::test]
async fn ab1_two_instances_rendering_one_rendition_at_once_both_succeed(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(130 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        // Another instance: its own single flight, the same database and store.
        let other = Derivatives::new(
            bench.media.clone(),
            vec![ImageRendition::new(
                Identifier::new("thumb").expect("valid"),
                vec![Operation::ScaleAndCrop {
                    width: 4,
                    height: 4,
                }],
            )],
            UrlSigner::new(&KEY).expect("key"),
        )
        .expect("renditions");
        let (reached, release) = bench.faulty.hold_next_put();
        let first = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        let mut second = {
            let file = file.clone();
            tokio::spawn(async move { other.generate("thumb", &file).await })
        };
        let early = tokio::time::timeout(Duration::from_secs(2), &mut second).await;
        release.notify_one();
        let first = first.await.expect("joined");
        let second = match early {
            Ok(joined) => joined.expect("joined"),
            Err(_) => second.await.expect("joined"),
        };
        assert!(
            first.is_ok() && second.is_ok(),
            "{backend:?}: {first:?} {second:?}"
        );
        let recorded = recorded_thumb(&bench, &file).await.expect("recorded");
        assert!(bench.stored(&recorded.storage_key).await, "{backend:?}");
    }
}

/// Thirty-fifth review AB2 (exploit): while an upload's bytes are in flight, its row was listed
/// in the library and returned as the duplicate of the same content, so a save could name it;
/// the upload's write then failed and its clean-up deleted the row whatever named it, with no
/// record of a deletion. Now the row is not usable until its write is confirmed — not listed,
/// not a duplicate, not nameable — and an abandoned upload's row goes only while nothing names
/// it.
#[corlith_db::test]
async fn ab2_an_upload_in_flight_cannot_be_named_and_then_silently_removed(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let shade = 140 + backend as u32;
        let (uploading, row, release) = bench.held_upload(owner, shade).await;
        // The library, and the same content uploaded again (a retry after a timeout).
        let listed = bench.files.list(Some(owner), 0, 10).await.expect("listed");
        let again = bench
            .media
            .upload(
                &request("photo.png", None, Some(owner)),
                &png(40 + shade, 9)[..],
                &images_only(),
            )
            .await
            .expect("uploaded again");
        // A holder names the in-flight file (the id was in the duplicate answer).
        let mut tx = bench.env.db.begin_write().await.expect("began");
        bench
            .files
            .record_held_in(&mut tx, "config:cover", &[row.id])
            .await
            .expect("recorded");
        tx.commit().await.expect("committed");
        let named = !bench
            .files
            .references(row.id)
            .await
            .expect("read")
            .is_empty();
        // The first upload's write fails.
        bench.faulty.fail_put.store(true, Ordering::SeqCst);
        release.notify_one();
        assert!(uploading.await.expect("joined").is_err(), "{backend:?}");
        assert!(
            listed.files.iter().all(|file| file.id != row.id),
            "{backend:?}: an upload in flight is listed"
        );
        assert!(
            !again.duplicate && again.file.id != row.id,
            "{backend:?}: an upload in flight is answered as the duplicate"
        );
        assert!(
            !named || bench.row_exists(row.id).await,
            "{backend:?}: a file something names was removed with no deletion asked for"
        );
    }
}

/// Thirty-fifth review AB3 (exploit): a renderer stalls past its lease, its file is erased, the
/// erasure is reported complete, and then the renderer's late write lands and its process stops
/// before it can give the object up. Before, nothing named those bytes: no row and no record.
/// Now an erasure keeps each object's record until no writer's lease can still run and deletes
/// the object once more then, before the erasure is reported complete.
#[corlith_db::test]
async fn ab3_bytes_a_writer_lands_after_an_erasure_and_then_dies_are_removed(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(150 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let key = thumb_key(&bench, &file);
        let (reached, release) = bench.faulty.hold_next_put();
        let landed = bench.faulty.stop_after_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        // The renderer stalls past its lease; the file is erased meanwhile.
        bench.files.stall_writers(true);
        bench.later(Duration::from_secs(3601));
        bench
            .files
            .delete(file.id, &bench.storages)
            .await
            .expect("erased")
            .expect("it existed");
        let first = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        bench
            .files
            .clear_erased(&first.erased)
            .await
            .expect("cleared");
        // The late write lands, and its writer stops for good.
        release.notify_one();
        landed.notified().await;
        rendering.abort();
        assert!(
            bench.stored(&key).await,
            "{backend:?}: the late bytes landed"
        );
        // Long enough that no writer's lease can still run.
        bench.later(Duration::from_secs(2 * 3600 + 1));
        let last = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            !bench.stored(&key).await,
            "{backend:?}: bytes a dead writer landed after the erasure stay"
        );
        assert!(
            first.erased.is_empty() && last.erased == vec![file.id],
            "{backend:?}: the erasure is reported complete only after the last pass: {first:?} {last:?}"
        );
        bench
            .files
            .clear_erased(&last.erased)
            .await
            .expect("cleared");
    }
}

/// Thirty-fifth review AB7 (exploit): leases were measured on each instance's own clock, so an
/// instance whose clock runs ahead saw every hold as expired: its removal job took the holds of
/// writes still running, and those uploads failed. Leases are now measured on the database's
/// clock: an instance two hours ahead takes nothing.
#[corlith_db::test]
async fn ab7_an_instance_whose_clock_runs_ahead_takes_no_live_hold(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let (uploading, row, release) = bench.held_upload(owner, 160 + backend as u32).await;
        // Only this instance's clock moves: the database's does not.
        bench.env.clock.advance(Duration::from_secs(2 * 3600));
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        release.notify_one();
        let uploaded = uploading.await.expect("joined");
        assert!(
            uploaded.is_ok(),
            "{backend:?}: a write under its lease failed: {uploaded:?}"
        );
        assert!(bench.stored(&row.storage_key).await, "{backend:?}");
    }
}

impl Bench {
    /// The end of the lease recorded for the object at `key`, if it is held.
    async fn held_until(&self, key: &StorageKey) -> Option<corlith_db::Timestamp> {
        use corlith_db::sea_query::{Expr, ExprTrait, Query};
        self.env
            .db
            .fetch_optional::<(Option<corlith_db::Timestamp>,)>(
                &Query::select()
                    .column("held_until")
                    .from("file_removals")
                    .and_where(Expr::col("storage_key").eq(key.as_str()))
                    .to_owned(),
            )
            .await
            .expect("read")
            .and_then(|(until,)| until)
    }

    /// Wait (a few seconds at most) until the lease of the object at `key` ends after `after`.
    async fn renewed_past(&self, key: &StorageKey, after: Option<corlith_db::Timestamp>) -> bool {
        for _ in 0..100 {
            if self.held_until(key).await > after {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// Whether a removal record of the object at `key` exists.
    async fn recorded_for_removal(&self, key: &StorageKey) -> bool {
        use corlith_db::sea_query::{Expr, ExprTrait, Query};
        self.env
            .db
            .fetch_optional::<(String,)>(
                &Query::select()
                    .column("storage_key")
                    .from("file_removals")
                    .and_where(Expr::col("storage_key").eq(key.as_str()))
                    .to_owned(),
            )
            .await
            .expect("read")
            .is_some()
    }
}

/// Thirty-fifth review (untested before): a write renews its lease while it runs. The renewal
/// ticks on the injected clock, so the test moves time past several quarters of the lease and
/// past the lease itself: the hold is renewed each time, the removal job takes nothing, and the
/// rendition is recorded with its bytes. (Without the renewal, the job takes the hold and the
/// render fails.)
#[corlith_db::test]
async fn a_write_renews_its_lease_while_it_runs(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let file = bench
            .media
            .upload(
                &request("photo.png", None, Some(Uuid::now_v7())),
                &png(170 + backend as u32, 8)[..],
                &images_only(),
            )
            .await
            .expect("uploaded")
            .file;
        let key = thumb_key(&bench, &file);
        let (reached, release) = bench.faulty.hold_next_put();
        let rendering = {
            let (derivatives, file) = (bench.derivatives.clone(), file.clone());
            tokio::spawn(async move { derivatives.generate("thumb", &file).await })
        };
        reached.notified().await;
        for _ in 0..3 {
            let before = bench.held_until(&key).await;
            assert!(before.is_some(), "{backend:?}: held");
            bench.later(Duration::from_secs(40 * 60));
            assert!(
                bench.renewed_past(&key, before).await,
                "{backend:?}: the lease was not renewed"
            );
            let report = bench
                .files
                .remove_pending(&bench.storages, 100)
                .await
                .expect("ran");
            assert_eq!((report.removed, report.failed), (0, 0), "{backend:?}");
        }
        release.notify_one();
        let rendition = rendering.await.expect("joined").expect("rendered");
        assert!(bench.stored(&rendition.storage_key).await, "{backend:?}");
    }
}

/// Thirty-fifth review (untested before): the removal job's "a file's row names the object:
/// keep it". An upload's hold lapses while its row exists (its writer is stalled); the job drops
/// the record and keeps the object. The writer, resuming, finds its hold gone and abandons the
/// upload: nothing names the row, so it goes with its bytes, and nothing is left counted.
#[corlith_db::test]
async fn a_lapsed_uploads_hold_is_dropped_while_its_row_exists(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let (uploading, row, release) = bench.held_upload(owner, 180 + backend as u32).await;
        bench.files.stall_writers(true);
        bench.later(HOLD_LEASE + Duration::from_secs(1));
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!(
            (report.removed, report.failed),
            (1, 0),
            "{backend:?}: kept counts as done"
        );
        assert!(
            !bench.recorded_for_removal(&row.storage_key).await,
            "{backend:?}: the record is dropped, not claimed"
        );
        assert!(
            bench.row_exists(row.id).await,
            "{backend:?}: the row is kept"
        );
        release.notify_one();
        let uploaded = uploading.await.expect("joined");
        assert!(uploaded.is_err(), "{backend:?}: the hold was lost");
        assert!(!bench.row_exists(row.id).await, "{backend:?}");
        assert!(!bench.stored(&row.storage_key).await, "{backend:?}");
        assert_eq!(bench.usage_of(owner).await, (0, 0), "{backend:?}");
    }
}

/// The same rule where it matters most: a record of a stored original's key that an earlier
/// release left behind (thirty-fifth review AB8) is dropped by the removal job, and the
/// original's bytes stay. (Without the check of the file's row, the job deletes them.)
#[corlith_db::test]
async fn a_stale_record_of_a_stored_original_never_removes_its_bytes(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let (file, _) = bench.image(190 + backend as u32).await;
        bench
            .env
            .db
            .execute(
                &corlith_db::sea_query::Query::insert()
                    .into_table("file_removals")
                    .columns([
                        "backend",
                        "storage_key",
                        "file_id",
                        "cause",
                        "attempts",
                        "requested_at",
                        "next_attempt_at",
                    ])
                    .values_panic([
                        bench.name.into(),
                        file.storage_key.as_str().into(),
                        file.id.into(),
                        "collect".into(),
                        0_i32.into(),
                        corlith_db::Timestamp::saturating(
                            chrono::Utc::now() - chrono::TimeDelta::hours(3),
                        )
                        .into(),
                        corlith_db::Timestamp::saturating(
                            chrono::Utc::now() - chrono::TimeDelta::hours(2),
                        )
                        .into(),
                    ])
                    .to_owned(),
            )
            .await
            .expect("a stale record");
        bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert!(
            bench.stored(&file.storage_key).await,
            "{backend:?}: a stored original's bytes were removed"
        );
        assert!(!bench.recorded_for_removal(&file.storage_key).await);
    }
}

/// AB2: an upload that did not complete, whose row something names (here a reference an earlier
/// release recorded while the row was in flight), keeps its row — usable, its bytes missing —
/// and says so in its error; it is never removed silently.
#[corlith_db::test]
async fn ab2_an_abandoned_upload_something_names_keeps_its_row(db: Db) {
    for backend in BACKENDS {
        let bench = bench(db.clone(), backend).await;
        let owner = Uuid::now_v7();
        let (uploading, row, release) = bench.held_upload(owner, 200 + backend as u32).await;
        bench
            .env
            .db
            .execute(
                &corlith_db::sea_query::Query::insert()
                    .into_table("file_references")
                    .columns(["file_id", "entity_id", "entity_type", "field_name"])
                    .values_panic([
                        row.id.into(),
                        Uuid::now_v7().into(),
                        "~config".into(),
                        corlith_media::KEPT.into(),
                    ])
                    .to_owned(),
            )
            .await
            .expect("a reference");
        bench.faulty.fail_put.store(true, Ordering::SeqCst);
        release.notify_one();
        let uploaded = uploading.await.expect("joined");
        let error = uploaded.expect_err("the write failed").to_string();
        assert!(
            error.contains("something already names its file") && error.contains("missing"),
            "{backend:?}: {error}"
        );
        let kept = bench.files.get(row.id).await.expect("kept, and usable");
        assert_eq!(kept.id, row.id);
        assert_eq!(bench.files.references(row.id).await.expect("read").len(), 1);
        assert!(!bench.stored(&row.storage_key).await, "{backend:?}");
    }
}

/// A deletion of `file`'s rendition that the removal job stopped while it ran, held from
/// landing until the returned gate is opened: (released, done). The claim was left to run out
/// and a renderer has written the rendition again under a hold of its own; the database's clock
/// has moved on by the returned duration.
async fn stopped_deletion_under_a_fresh_rendition(
    bench: &Bench,
    file: &FileRecord,
) -> (StorageKey, Arc<Notify>, Arc<Notify>, Duration) {
    let mut moved = REMOVAL_RETRY_FIRST + Duration::from_secs(1);
    bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    bench.files.wait_for_deletions(Duration::from_millis(200));
    bench
        .files
        .bound_detached_deletions(Duration::from_millis(3000), Duration::from_secs(3600), 4);
    bench.files.fail_claim_renewals(true);
    let (reached, release, done, stopped) = bench.faulty.detach_next_delete();
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.failed, 1, "it did not answer in time");
    reached.notified().await;
    assert!(within(&stopped, Duration::from_secs(10)).await, "stopped");
    bench.files.fail_claim_renewals(false);
    moved += REMOVAL_CLAIM_LEASE + Duration::from_secs(1);
    bench.later(REMOVAL_CLAIM_LEASE + Duration::from_secs(1));
    let fresh = bench
        .derivatives
        .generate("thumb", file)
        .await
        .expect("rendered again");
    assert!(bench.stored(&fresh.storage_key).await);
    (fresh.storage_key, release, done, moved)
}

/// Thirty-ninth review AF8 (exploit): the look at a key after a stopped deletion was a task of
/// the process, and what it found was kept in its memory: a restart — what an operator does when
/// the store hangs — dropped both, and a late deletion's damage was found only when a visitor's
/// request failed. The look is recorded in the database when the deletion is stopped, and the
/// removal job of any instance, after a restart too, takes it and reports what is missing.
#[corlith_db::test]
async fn af8_the_look_after_a_stopped_deletion_survives_a_restart(db: Db) {
    let bench = bench(db.clone(), Backend::Filesystem).await;
    let file = due_rendition(&bench, 230).await;
    let (key, release, done, moved) = stopped_deletion_under_a_fresh_rendition(&bench, &file).await;
    release.notify_one();
    assert!(within(&done, Duration::from_secs(10)).await);
    assert!(!bench.stored(&key).await, "removed late");
    // The process restarts: a new store of files on the same database, which knows nothing the
    // old one held in memory.
    let restarted = FileStore::new(db, Arc::clone(&bench.env.clock) as Arc<dyn Clock>);
    restarted.advance_database_clock(moved + Duration::from_secs(3700));
    let lost = format!("{}:{}", bench.name, key.as_str());
    let report = restarted
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.lost, [lost], "found missing after the restart");
    // A rendition found missing is rendered again: its record is gone, its next request
    // renders it.
    let again = bench
        .derivatives
        .generate("thumb", &file)
        .await
        .expect("rendered on its next request");
    assert!(bench.stored(&again.storage_key).await);
    // Reported once.
    let report = restarted
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert!(report.lost.is_empty(), "{report:?}");
}

/// Thirty-ninth review AF8 (exploit): the look after a stopped deletion ended for good at the
/// first answer that found the object in place, so a deletion that landed after that look was
/// never seen. It is repeated until its limit.
#[corlith_db::test]
async fn af8_the_look_after_a_stopped_deletion_is_repeated_until_its_limit(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let file = due_rendition(&bench, 231).await;
    let (key, release, done, _) = stopped_deletion_under_a_fresh_rendition(&bench, &file).await;
    // A first look, while the deletion has not landed: nothing is missing.
    tokio::time::sleep(Duration::from_secs(4)).await;
    bench.later(Duration::from_secs(10));
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert!(report.lost.is_empty(), "nothing missing yet: {report:?}");
    // It lands now.
    release.notify_one();
    assert!(within(&done, Duration::from_secs(10)).await);
    assert!(!bench.stored(&key).await, "removed late");
    let lost = format!("{}:{}", bench.name, key.as_str());
    let mut reported = Vec::new();
    for _ in 0..50 {
        bench.later(REMOVAL_CLAIM_LEASE);
        reported.extend(
            bench
                .files
                .remove_pending(&bench.storages, 100)
                .await
                .expect("ran")
                .lost,
        );
        if !reported.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(reported, [lost], "found by a later look");
}
/// Thirty-ninth review AF8: an original a look finds missing is kept on record — its file's row
/// still names it, and only an operator can do something about it — and listed until the file is
/// deleted, for the check command, the health endpoint and the dashboard
/// (`FileStore::lost_originals`).
#[corlith_db::test]
async fn af8_a_lost_original_stays_listed_until_its_file_goes(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, _) = bench.image(232).await;
    bench
        .files
        .look_again_at(&file.backend, file.storage_key.as_str(), file.id)
        .await
        .expect("recorded");
    bench
        .plain
        .delete(&file.storage_key)
        .await
        .expect("the bytes are gone");
    bench.later(HOLD_LEASE);
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    let lost = format!("{}:{}", bench.name, file.storage_key.as_str());
    assert_eq!(report.lost, [lost]);
    for _ in 0..2 {
        let (listed, total) = bench.files.lost_originals(10).await.expect("listed");
        assert_eq!(total, 1);
        assert_eq!(listed[0].file_id, file.id);
        bench.later(HOLD_LEASE);
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        // When it was last looked at is no look that is due.
        assert_eq!(report.lost, [] as [String; 0], "reported once");
    }
    bench
        .files
        .delete(file.id, &bench.storages)
        .await
        .expect("deleted");
    bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    let (_, total) = bench.files.lost_originals(10).await.expect("listed");
    assert_eq!(total, 0, "gone with its file");
}

/// An original's bytes, read whole.
async fn bytes_of(bench: &Bench, key: &corlith_media::StorageKey) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut reader = bench.plain.get(key, None).await.expect("read");
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await.expect("bytes");
    bytes
}

/// An original found missing: its file, its bytes as they were, and what the job reported.
async fn lost_original(bench: &Bench, shade: u32) -> (FileRecord, Vec<u8>) {
    let (file, _) = bench.image(shade).await;
    let bytes = bytes_of(bench, &file.storage_key).await;
    bench
        .files
        .look_again_at(&file.backend, file.storage_key.as_str(), file.id)
        .await
        .expect("recorded");
    bench
        .plain
        .delete(&file.storage_key)
        .await
        .expect("the bytes are gone");
    bench.later(HOLD_LEASE);
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(
        report.lost,
        [format!("{}:{}", bench.name, file.storage_key.as_str())]
    );
    assert_eq!(bench.files.lost_originals(10).await.expect("listed").1, 1);
    (file, bytes)
}

/// Forty-first review AH8 (exploit): the check command tells the operator to restore a lost
/// original from a backup — and once restored, the original stayed listed as lost, and the health
/// warning stayed, until the file was deleted. A lost original is looked at again, and cleared
/// when its bytes are back; while they are not, it stays listed.
#[corlith_db::test]
async fn ah8_a_restored_original_is_no_longer_listed_as_lost(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, bytes) = lost_original(&bench, 234).await;
    // Not restored yet: still listed after another run.
    bench.later(HOLD_LEASE);
    bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(bench.files.lost_originals(10).await.expect("listed").1, 1);
    // Restored from a backup.
    bench
        .plain
        .put(
            &file.storage_key,
            Box::pin(std::io::Cursor::new(bytes)) as ByteReader,
        )
        .await
        .expect("restored");
    bench.later(HOLD_LEASE);
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert!(report.lost.is_empty(), "{report:?}");
    assert_eq!(
        bench.files.lost_originals(10).await.expect("listed").1,
        0,
        "cleared once its bytes are back"
    );
}

/// Forty-first review AH8 (exploit): a key already found lost was never looked at again — a new
/// look at it was written over the old row and left it lost, so the removal job skipped it. A
/// new look clears the old finding and is taken.
#[corlith_db::test]
async fn ah8_a_key_found_lost_is_looked_at_again(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (file, _) = lost_original(&bench, 235).await;
    bench
        .files
        .look_again_at(&file.backend, file.storage_key.as_str(), file.id)
        .await
        .expect("recorded again");
    let pending = bench.files.pending_looks().await.expect("looks");
    assert_eq!(
        pending.len(),
        1,
        "the new look is pending, not swallowed by the old finding: {pending:?}"
    );
}

/// Forty-first review AH8 (exploit): when the look at a key could not be recorded before its
/// deletion was left to run on (the database failed at that moment), the deletion ran on
/// regardless and nothing anywhere would look at the key after it. A deletion now never runs on
/// without its look: it is stopped, and its look is written as soon as the database answers.
#[corlith_db::test]
async fn ah8_a_deletion_does_not_run_on_without_its_look(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let _file = due_rendition(&bench, 236).await;
    bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    bench.files.wait_for_deletions(Duration::from_millis(200));
    bench
        .files
        .bound_detached_deletions(Duration::from_secs(4), Duration::from_secs(3600), 4);
    bench.files.fail_next_looks(1);
    let (reached, _release, _done, stopped) = bench.faulty.detach_next_delete();
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.failed, 1, "it did not answer in time");
    reached.notified().await;
    assert!(
        within(&stopped, Duration::from_secs(10)).await,
        "stopped: it may not run on with no look recorded"
    );
    let mut recorded = false;
    for _ in 0..100 {
        if !bench.files.pending_looks().await.expect("looks").is_empty() {
            recorded = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(recorded, "the look is written once the database answers");
}

/// Thirty-ninth review AF8 (exploit): the look was arranged only when the deletion was stopped,
/// by this process — a process that died while the deletion still ran left nothing to look
/// with. The look is recorded in the database as the deletion is left to run on, before
/// anything else, due once the claim has surely ended; a deletion that then ends of itself
/// takes it back.
#[corlith_db::test]
async fn af8_a_deletion_left_to_run_on_is_recorded_for_a_look_at_once(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let _file = due_rendition(&bench, 233).await;
    bench.later(REMOVAL_RETRY_FIRST + Duration::from_secs(1));
    bench.files.wait_for_deletions(Duration::from_millis(200));
    bench
        .files
        .bound_detached_deletions(Duration::from_secs(300), Duration::from_secs(3600), 4);
    let (reached, release, done, _stopped) = bench.faulty.detach_next_delete();
    let report = bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(report.failed, 1, "it did not answer in time");
    reached.notified().await;
    let looks = bench.files.pending_looks().await.expect("looks");
    assert_eq!(
        looks.len(),
        1,
        "recorded while the deletion still runs: {looks:?}"
    );
    assert!(
        looks[0].0.starts_with(&format!("{}:", bench.name)),
        "{looks:?}"
    );
    // It ends of itself: nothing of it can land later, and the look is taken back.
    release.notify_one();
    assert!(within(&done, Duration::from_secs(10)).await);
    let mut cleared = false;
    for _ in 0..50 {
        if bench.files.pending_looks().await.expect("looks").is_empty() {
            cleared = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(cleared, "a deletion that ended needs no look");
}

/// Forty-second review AI11: the look at lost originals took the oldest of them on every run,
/// so with more lost than one run takes, a restored one behind them stayed listed for good.
#[corlith_db::test]
async fn ai11_every_lost_original_is_examined_in_its_turn(db: Db) {
    let bench = bench(db, Backend::Filesystem).await;
    let (_, _) = lost_original(&bench, 236).await;
    let (second, _) = bench.image(237).await;
    let bytes = bytes_of(&bench, &second.storage_key).await;
    bench
        .files
        .look_again_at(&second.backend, second.storage_key.as_str(), second.id)
        .await
        .expect("recorded");
    bench
        .plain
        .delete(&second.storage_key)
        .await
        .expect("the bytes are gone");
    bench.later(HOLD_LEASE);
    bench
        .files
        .remove_pending(&bench.storages, 100)
        .await
        .expect("ran");
    assert_eq!(bench.files.lost_originals(10).await.expect("listed").1, 2);
    bench
        .plain
        .put(
            &second.storage_key,
            Box::pin(std::io::Cursor::new(bytes)) as ByteReader,
        )
        .await
        .expect("restored");
    // One at a time: the second run reaches the second file.
    for _ in 0..2 {
        bench.later(HOLD_LEASE);
        bench
            .files
            .remove_pending(&bench.storages, 1)
            .await
            .expect("ran");
    }
    assert_eq!(bench.files.lost_originals(10).await.expect("listed").1, 1);
}
