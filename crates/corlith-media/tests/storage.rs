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

#[cfg(unix)]
#[tokio::test]
async fn local_storage_refuses_directories_linked_outside_the_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside");
    let storage = LocalStorage::new(dir.path().join("root")).expect("root");
    std::os::unix::fs::symlink(outside.path(), storage.root().join("files")).expect("link");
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
