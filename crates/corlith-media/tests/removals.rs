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

/// A held store call: whether it is held after the call (deletions only), the notice that it
/// was reached, and the gate that releases it.
type Gate = (bool, Arc<Notify>, Arc<Notify>);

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
    /// While set: the next `put` fails after writing nothing.
    fail_put: std::sync::atomic::AtomicBool,
    /// While set: the next `delete` (which always reaches the store) says it was reached and
    /// waits to be released, before (`false`) or after (`true`) it deletes.
    hold_delete: std::sync::Mutex<Option<Gate>>,
}

impl Faulty {
    fn new(inner: Arc<dyn Storage>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            delete: AtomicU8::new(WORKS),
            hold: std::sync::Mutex::new(None),
            fail_put: std::sync::atomic::AtomicBool::new(false),
            hold_delete: std::sync::Mutex::new(None),
        })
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
        self.inner.put(key, body).await
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        self.inner.get(key, range).await
    }

    async fn delete(&self, key: &StorageKey) -> Result<()> {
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

impl Bench {
    /// Start uploading a new image of `owner`'s and hold its write in the store: the upload's
    /// task and the row it inserted (visible in the library while its bytes are in flight), and
    /// the gate that lets the write go on.
    async fn held_upload(
        &self,
        owner: Uuid,
        shade: u32,
    ) -> (
        tokio::task::JoinHandle<Result<corlith_media::Upload>>,
        FileRecord,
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
        let listed = self.files.list(Some(owner), 0, 10).await.expect("listed");
        let row = listed.files.into_iter().next().expect("the row is listed");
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
        bench.later(Duration::from_secs(3000));
        let report = bench
            .files
            .remove_pending(&bench.storages, 100)
            .await
            .expect("ran");
        assert_eq!((report.removed, report.failed), (0, 0), "{backend:?}");
        release.notify_one();
        let rendition = rendering.await.expect("joined").expect("rendered");
        assert!(bench.stored(&rendition.storage_key).await, "{backend:?}");
        bench.later(Duration::from_secs(3000));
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
