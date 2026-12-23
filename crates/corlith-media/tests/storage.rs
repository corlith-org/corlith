//! Storage backends: the local filesystem, and S3-compatible object storage against the
//! compose `objectstore` service (`docker compose up -d objectstore`; override the
//! endpoint with `TEST_S3_ENDPOINT`).

mod common;

use common::read_all;
use corlith_core::Error;
use corlith_media::{ByteRange, LocalStorage, S3Settings, S3Storage, Storage, StorageKey};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

fn key() -> StorageKey {
    StorageKey::original(Uuid::now_v7())
}

async fn read_range(storage: &dyn Storage, key: &StorageKey, start: u64, end: u64) -> Vec<u8> {
    let mut reader = storage
        .get(key, Some(ByteRange { start, end }))
        .await
        .expect("readable");
    let mut out = Vec::new();
    reader.read_to_end(&mut out).await.expect("read");
    out
}

/// The behaviour every backend shares.
async fn conformance(storage: &dyn Storage) {
    let key = key();
    assert!(!storage.exists(&key).await.expect("checked"));
    assert!(storage.metadata(&key).await.expect("checked").is_none());
    assert!(matches!(
        storage.get(&key, None).await,
        Err(Error::NotFound(_))
    ));
    storage
        .delete(&key)
        .await
        .expect("deleting a missing object is fine");

    // A body larger than any single buffer, streamed.
    let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let meta = storage
        .put(&key, Box::pin(std::io::Cursor::new(body.clone())))
        .await
        .expect("stored");
    assert_eq!(meta.size, body.len() as u64);
    assert!(storage.exists(&key).await.expect("checked"));
    assert_eq!(
        storage
            .metadata(&key)
            .await
            .expect("checked")
            .map(|m| m.size),
        Some(body.len() as u64)
    );
    assert_eq!(read_all(storage, &key).await, body);
    assert_eq!(read_range(storage, &key, 10, 20).await, &body[10..20]);
    assert_eq!(
        read_range(storage, &key, 299_990, 300_000).await,
        &body[299_990..]
    );
    assert!(read_range(storage, &key, 5, 5).await.is_empty());

    // Replacing an object.
    storage
        .put(&key, Box::pin(&b"short"[..]))
        .await
        .expect("replaced");
    assert_eq!(read_all(storage, &key).await, b"short");
    storage.delete(&key).await.expect("deleted");
    assert!(!storage.exists(&key).await.expect("checked"));

    // Empty objects.
    let empty = self::key();
    storage
        .put(&empty, Box::pin(&b""[..]))
        .await
        .expect("stored");
    assert_eq!(
        storage
            .metadata(&empty)
            .await
            .expect("checked")
            .map(|m| m.size),
        Some(0)
    );
    storage.delete(&empty).await.expect("deleted");
}

#[tokio::test]
async fn local_storage_conforms_and_writes_atomically() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = LocalStorage::new(dir.path().join("root")).expect("root");
    conformance(&storage).await;
    // Nothing is left in the temporary directory, and files land below the root.
    let key = key();
    storage
        .put(&key, Box::pin(&b"x"[..]))
        .await
        .expect("stored");
    let temp = storage.root().join(".tmp");
    assert_eq!(std::fs::read_dir(&temp).expect("temp dir").count(), 0);
    let path = key.path_below(storage.root());
    assert!(path.starts_with(storage.root()) && path.is_file());
    // A failing body leaves no partial file and no temporary file.
    struct Failing;
    impl tokio::io::AsyncRead for Failing {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("client went away")))
        }
    }
    let broken = self::key();
    assert!(storage.put(&broken, Box::pin(Failing)).await.is_err());
    assert!(!storage.exists(&broken).await.expect("checked"));
    assert_eq!(std::fs::read_dir(&temp).expect("temp dir").count(), 0);
    // Ranges beyond the end are refused.
    assert!(
        storage
            .get(&key, Some(ByteRange { start: 0, end: 5 }))
            .await
            .is_err()
    );
    // A directory where a file is expected is not an object.
    let dir_key = StorageKey::parse("files").expect("valid");
    assert!(storage.metadata(&dir_key).await.expect("checked").is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
        assert_eq!(mode & 0o111, 0, "never executable");
    }
}

/// Link directory `link` to `target`: a symbolic link, or on Windows a junction, which anyone
/// may make (forty-ninth review AP3).
fn link_dir(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("link");
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            // `cmd` reads what follows a forward slash as a switch.
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target)
            .output()
            .expect("cmd runs");
        assert!(made.status.success(), "{made:?}");
    }
    assert!(
        std::fs::symlink_metadata(link)
            .expect("the link")
            .is_symlink()
    );
}

/// A file made two hours ago.
fn old_file(path: &std::path::Path) {
    std::fs::write(path, "outside").expect("written");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("opened")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .expect("aged");
}

fn names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("a directory")
        .map(|entry| entry.expect("an entry").file_name().into_string())
        .collect::<Result<_, _>>()
        .expect("text");
    names.sort();
    names
}

/// A body that runs `act` when it is first read: what someone does while a write runs.
struct Meanwhile<F>(Option<F>);

impl<F: FnOnce() + Unpin> tokio::io::AsyncRead for Meanwhile<F> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if let Some(act) = self.0.take() {
            act();
            buf.put_slice(b"body");
        }
        std::task::Poll::Ready(Ok(()))
    }
}

const AN_HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

/// Forty-ninth review AP1 (exploit): with `.tmp` a link, every write's bytes were first written
/// where it led and the sweep removed old `*.part` files there. A link is refused by both,
/// wherever it leads; the store's own directory back in place, both work.
#[tokio::test]
async fn local_storage_refuses_a_linked_directory_of_temporary_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let root = dir.path().join("root");
    let storage = LocalStorage::new(&root).expect("root");
    let inside = root.join("files");
    std::fs::create_dir(&inside).expect("a directory of the store");
    let temp = root.join(".tmp");
    for target in [outside.path(), &inside] {
        std::fs::remove_dir(&temp).expect("removed");
        link_dir(target, &temp);
        // Not even listed: refused with nothing there to remove.
        assert!(storage.sweep_abandoned(AN_HOUR).await.is_err());
        old_file(&target.join("old.part"));
        assert!(storage.put(&key(), Box::pin(&b"x"[..])).await.is_err());
        assert!(storage.sweep_abandoned(AN_HOUR).await.is_err());
        let left = names_in(target);
        assert!(left.contains(&"old.part".to_owned()), "{left:?}");
        assert!(
            left.iter().filter(|name| name.ends_with(".part")).count() == 1,
            "{left:?}"
        );
        #[cfg(unix)]
        std::fs::remove_file(&temp).expect("the link is removed");
        #[cfg(windows)]
        std::fs::remove_dir(&temp).expect("the link is removed");
        std::fs::create_dir(&temp).expect("the directory again");
    }
    old_file(&temp.join("old.part"));
    storage
        .put(&key(), Box::pin(&b"x"[..]))
        .await
        .expect("stored");
    assert_eq!(storage.sweep_abandoned(AN_HOUR).await.expect("swept"), 1);
}

/// Forty-ninth review AP1: the root itself replaced by a link: nothing is made or removed where
/// it leads, the first directory of a key among it.
#[tokio::test]
async fn local_storage_makes_and_removes_nothing_through_a_linked_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let root = dir.path().join("root");
    let storage = LocalStorage::new(&root).expect("root");
    std::fs::rename(&root, dir.path().join("moved")).expect("moved");
    std::fs::create_dir(outside.path().join(".tmp")).expect("a directory");
    let old = outside.path().join(".tmp/old.part");
    old_file(&old);
    link_dir(outside.path(), &root);
    assert!(storage.put(&key(), Box::pin(&b"x"[..])).await.is_err());
    assert!(storage.sweep_abandoned(AN_HOUR).await.is_err());
    assert_eq!(names_in(outside.path()), [".tmp"]);
    assert!(old.exists(), "the file outside is kept");
}

/// Forty-ninth review AP2 (exploit): the object's directory was checked before the body was
/// received and used after it; one swapped for a link meanwhile took the file out of the root.
#[tokio::test]
async fn local_storage_checks_an_objects_directory_again_after_its_body() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let root = dir.path().join("root");
    let storage = LocalStorage::new(&root).expect("root");
    let key = StorageKey::parse("files/ab/x").expect("valid");
    let (below, target) = (root.join("files/ab"), outside.path().to_owned());
    let body = Meanwhile(Some(move || {
        std::fs::remove_dir(&below).expect("removed");
        link_dir(&target, &below);
    }));
    assert!(storage.put(&key, Box::pin(body)).await.is_err());
    assert_eq!(names_in(outside.path()), Vec::<String>::new());
    assert_eq!(names_in(&root.join(".tmp")), Vec::<String>::new());
}

/// Forty-ninth review AP2 (exploit): what is moved into place is the file the body was written
/// to: another put at its name meanwhile, inside the store or behind a link, is neither stored
/// nor (behind the link) removed.
#[tokio::test]
async fn local_storage_stores_the_file_it_wrote_and_no_other() {
    for linked in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let outside = tempfile::tempdir().expect("outside");
        let root = dir.path().join("root");
        let storage = LocalStorage::new(&root).expect("root");
        let (temp, target) = (root.join(".tmp"), outside.path().to_owned());
        let body = Meanwhile(Some(move || {
            let name = names_in(&temp).pop().expect("the write's file");
            std::fs::remove_file(temp.join(&name)).expect("removed");
            if linked {
                std::fs::remove_dir(&temp).expect("removed");
                link_dir(&target, &temp);
            }
            std::fs::write(temp.join(&name), "another").expect("another file");
        }));
        let key = key();
        assert!(storage.put(&key, Box::pin(body)).await.is_err(), "{linked}");
        assert!(!key.path_below(&root).exists(), "{linked}: not stored");
        if linked {
            assert_eq!(names_in(outside.path()).len(), 1, "the file outside stays");
        }
    }
}

#[tokio::test]
async fn local_storage_refuses_directories_linked_outside_the_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let root = dir.path().join("root");
    let storage = LocalStorage::new(&root).expect("root");
    link_dir(outside.path(), &root.join("files"));
    let key = StorageKey::parse("files/ab/x").expect("valid");
    assert!(storage.put(&key, Box::pin(&b"x"[..])).await.is_err());
    assert_eq!(std::fs::read_dir(outside.path()).expect("dir").count(), 0);
    // Nor is anything outside read, described or removed through the link.
    std::fs::create_dir(outside.path().join("ab")).expect("dir");
    let secret = outside.path().join("ab/x");
    std::fs::write(&secret, "secret").expect("a file outside");
    assert!(storage.get(&key, None).await.is_err());
    assert!(storage.metadata(&key).await.is_err());
    assert!(storage.delete(&key).await.is_err());
    assert!(secret.exists(), "the file outside is kept");
}

/// An object that is itself a link to a file outside the root is not read or described;
/// deleting it removes the link alone.
#[cfg(unix)]
#[tokio::test]
async fn local_storage_does_not_read_through_a_linked_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let secret = outside.path().join("secret");
    std::fs::write(&secret, "secret").expect("a file outside");
    let storage = LocalStorage::new(dir.path().join("root")).expect("root");
    let link = storage.root().join("files");
    std::os::unix::fs::symlink(&secret, &link).expect("link");
    let key = StorageKey::parse("files").expect("valid");
    assert!(storage.get(&key, None).await.is_err());
    assert!(storage.metadata(&key).await.is_err());
    storage.delete(&key).await.expect("the link is removed");
    assert!(std::fs::symlink_metadata(&link).is_err());
    assert!(secret.exists(), "the file outside is kept");
}

/// Thirty-fourth review AA4: a write that stopped before its rename (a crash) leaves its
/// temporary file; the sweep removes the ones untouched for longer than asked, keeps a write
/// still in progress, and leaves stored objects and other files alone.
#[tokio::test]
async fn local_storage_sweeps_the_temporary_files_of_writes_that_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let storage = LocalStorage::new(dir.path()).expect("root");
    let key = StorageKey::original(Uuid::now_v7());
    storage
        .put(&key, Box::pin(&b"kept"[..]))
        .await
        .expect("stored");
    let temp = storage.root().join(".tmp");
    let stopped = temp.join("stopped.part");
    let running = temp.join("running.part");
    let other = temp.join("note.txt");
    for path in [&stopped, &running, &other] {
        std::fs::write(path, b"partial").expect("written");
    }
    let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    for path in [&stopped, &other] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("opened")
            .set_modified(two_hours_ago)
            .expect("aged");
    }
    let registry = corlith_media::StorageRegistry::new()
        .with("local", std::sync::Arc::new(storage.clone()))
        .expect("registered");
    let (swept, failed) = registry
        .sweep_abandoned(std::time::Duration::from_secs(3600))
        .await;
    assert_eq!((swept, failed), (1, Vec::<String>::new()));
    assert!(!stopped.exists(), "the stopped write's file is gone");
    assert!(running.exists(), "a write in progress is kept");
    assert!(other.exists(), "only temporary files of writes are swept");
    assert!(storage.exists(&key).await.expect("checked"), "objects stay");
}

fn endpoint() -> String {
    std::env::var("TEST_S3_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:39009".to_owned())
}

fn s3_settings(endpoint: String, virtual_hosted_style: bool) -> S3Settings {
    S3Settings {
        endpoint,
        region: "us-east-1".to_owned(),
        bucket: "corlith".to_owned(),
        access_key_id: "corlith".to_owned(),
        secret_access_key: "corlith-secret".to_owned(),
        virtual_hosted_style,
        allow_http: true,
        prefix: format!("test-{}", Uuid::new_v4().simple()),
        timeout_secs: 10,
    }
}

#[tokio::test]
async fn s3_path_style_conforms() {
    let storage = S3Storage::new(&s3_settings(endpoint(), false)).expect("configured");
    let probe = key();
    if let Err(error) = storage.exists(&probe).await {
        panic!(
            "the object store at {} is not reachable ({error}); run `docker compose up -d objectstore`",
            endpoint()
        );
    }
    conformance(&storage).await;
    // Larger than the upload buffer: a streamed multipart upload.
    let big: Vec<u8> = (0..12 * 1024 * 1024u32).map(|i| (i % 253) as u8).collect();
    let key = key();
    let meta = storage
        .put(&key, Box::pin(std::io::Cursor::new(big.clone())))
        .await
        .expect("stored");
    assert_eq!(meta.size, big.len() as u64);
    assert_eq!(
        storage.metadata(&key).await.expect("head").map(|m| m.size),
        Some(big.len() as u64)
    );
    let start = 9 * 1024 * 1024;
    assert_eq!(
        read_range(&storage, &key, start, start + 100).await,
        &big[start as usize..start as usize + 100]
    );
    assert!(read_all(&storage, &key).await == big);
    storage.delete(&key).await.expect("deleted");
    // Wrong credentials are an error, not a miss.
    let wrong = S3Settings {
        secret_access_key: "wrong".to_owned(),
        ..s3_settings(endpoint(), false)
    };
    let wrong = S3Storage::new(&wrong).expect("configured");
    assert!(matches!(wrong.exists(&probe).await, Err(Error::Storage(_))));
}

/// Resolves `corlith.localhost` (the bucket's virtual host) to the test server.
#[derive(Debug)]
struct VirtualHost {
    port: u16,
}

impl object_store::client::HttpConnector for VirtualHost {
    fn connect(
        &self,
        _options: &object_store::ClientOptions,
    ) -> object_store::Result<object_store::client::HttpClient> {
        let client = reqwest::Client::builder()
            .resolve(
                "corlith.localhost",
                std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
            )
            .build()
            .map_err(|error| object_store::Error::Generic {
                store: "test",
                source: Box::new(error),
            })?;
        Ok(object_store::client::HttpClient::new(client))
    }
}

#[tokio::test]
async fn s3_virtual_host_style_conforms() {
    let port: u16 = endpoint()
        .rsplit(':')
        .next()
        .and_then(|port| port.trim_end_matches('/').parse().ok())
        .expect("the endpoint has a port");
    let settings = s3_settings(format!("http://corlith.localhost:{port}"), true);
    let storage = S3Storage::with_connector(&settings, VirtualHost { port }).expect("configured");
    conformance(&storage).await;
}

/// Fiftieth review AQ14: without its directory of temporary files, a write and the sweep of
/// abandoned ones answered that "the file" was not found.
#[tokio::test]
async fn a_missing_temporary_directory_is_made_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = LocalStorage::new(dir.path().join("files")).expect("storage");
    let temp = storage.root().join(".tmp");
    /// Fifty-second review AS8: as closed to others as every directory of the store.
    #[cfg(unix)]
    fn closed(dir: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir).expect("stat").permissions().mode();
        assert_eq!(mode & 0o027, 0, "{mode:o}");
    }
    #[cfg(unix)]
    closed(&temp);
    std::fs::remove_dir(&temp).expect("removed");
    let swept = storage.sweep_abandoned(std::time::Duration::ZERO).await;
    assert_eq!(swept.expect("nothing to sweep"), 0);
    let key = key();
    storage
        .put(&key, Box::pin(&b"x"[..]))
        .await
        .expect("stored");
    assert!(temp.is_dir() && storage.exists(&key).await.expect("checked"));
    #[cfg(unix)]
    for dir in [temp.clone(), storage.root().join("files")] {
        closed(&dir);
    }
    // A root that is gone is still an error, not an empty one.
    std::fs::remove_dir_all(storage.root()).expect("removed");
    let swept = storage.sweep_abandoned(std::time::Duration::ZERO).await;
    assert!(swept.is_err(), "{swept:?}");
}

/// Fifty-fifth review AV4: the directory of temporary files an earlier version made, with the mode
/// of its process, is closed to others before an upload is written there.
#[cfg(unix)]
#[tokio::test]
async fn the_directory_of_temporary_files_of_an_older_installation_is_closed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let temp = dir.path().join("files/.tmp");
    std::fs::create_dir_all(&temp).expect("made");
    std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let storage = LocalStorage::new(dir.path().join("files")).expect("storage");
    let stored = storage.put(&key(), Box::pin(&b"x"[..])).await;
    stored.expect("stored");
    let mode = std::fs::metadata(&temp).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o750, "{mode:o}");
}
