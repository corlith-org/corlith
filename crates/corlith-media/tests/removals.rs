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
use corlith_core::{Identifier, Result};
use corlith_db::Db;
use corlith_media::{
    ByteRange, ByteReader, Derivatives, FileRecord, FileStore, ImageRendition, MediaService,
    ObjectMeta, Operation, REMOVAL_RETRY_FIRST, S3Settings, S3Storage, Storage, StorageKey,
    StorageRegistry, UrlSigner,
};
use tokio::sync::Notify;
use uuid::Uuid;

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
}

impl Faulty {
    fn new(inner: Arc<dyn Storage>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            delete: AtomicU8::new(WORKS),
            hold: std::sync::Mutex::new(None),
        })
    }

    fn deletions(&self, mode: u8) {
        self.delete.store(mode, Ordering::SeqCst);
    }

    /// Hold the next write: returns (reached, release).
    fn hold_next_put(&self) -> (Arc<Notify>, Arc<Notify>) {
        let gate = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self.hold.lock().expect("lock") = Some(gate.clone());
        gate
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
        self.inner.put(key, body).await
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        self.inner.get(key, range).await
    }

    async fn delete(&self, key: &StorageKey) -> Result<()> {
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

    /// The retry wait passes.
    fn later(&self, by: Duration) {
        self.env.clock.advance(by);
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
        assert_eq!(recovered.erased, vec![file.id], "{backend:?}");
        for key in &keys {
            assert!(!bench.stored(key).await, "{backend:?}: {key:?} is gone");
        }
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
/// on the same database and objects — the removal job finds the record and removes them.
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
        let report = restarted.remove_pending(&storages, 100).await.expect("ran");
        assert_eq!(report.removed, 2, "{backend:?}");
        assert_eq!(report.erased, vec![file.id]);
        for key in &keys {
            assert!(!bench.stored(key).await, "{backend:?}: {key:?} removed");
        }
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
