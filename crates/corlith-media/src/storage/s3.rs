//! S3-compatible object storage (Amazon S3, MinIO, Garage, Ceph, Versity, R2, …) through
//! the Apache Arrow `object_store` crate.
//!
//! Path-style (`https://host/bucket/key`) and virtual-host style
//! (`https://bucket.host/key`) addressing are both supported. Uploads stream through a
//! bounded buffer: small objects are one `PUT`, larger ones a multipart upload, which S3
//! publishes atomically on completion. Plain `http://` endpoints must be allowed
//! explicitly.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Result};
use futures::TryStreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::buffered::BufWriter;
use object_store::client::HttpConnector;
use object_store::path::Path as ObjectPath;
use object_store::{ClientOptions, GetOptions, GetRange, ObjectStore, ObjectStoreExt, RetryConfig};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::io::StreamReader;

use super::{ByteRange, ByteReader, ObjectMeta, Storage};
use crate::key::StorageKey;

/// Bytes buffered before an upload switches to multipart (S3's minimum part is 5 MiB).
const BUFFER: usize = 8 * 1024 * 1024;

/// Connection settings for an S3-compatible service.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3Settings {
    /// e.g. `https://s3.eu-west-1.amazonaws.com` or `http://127.0.0.1:9000`. For virtual
    /// host style, the endpoint includes the bucket (`https://bucket.host`).
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Address the bucket as a host name instead of the first path segment.
    #[serde(default)]
    pub virtual_hosted_style: bool,
    /// Allow a plain `http://` endpoint (a local test server, a private network).
    #[serde(default)]
    pub allow_http: bool,
    /// Prefix for every key, e.g. `site-a/` (lower-case segments).
    #[serde(default)]
    pub prefix: String,
    /// Per-request timeout, seconds.
    #[serde(default = "S3Settings::default_timeout")]
    pub timeout_secs: u64,
}

impl S3Settings {
    fn default_timeout() -> u64 {
        30
    }
}

impl std::fmt::Debug for S3Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Settings")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("virtual_hosted_style", &self.virtual_hosted_style)
            .field("allow_http", &self.allow_http)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// See the [module docs](self).
#[derive(Debug, Clone)]
pub struct S3Storage {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

fn s3_error(error: object_store::Error) -> Error {
    match error {
        object_store::Error::NotFound { .. } => Error::not_found("file"),
        other => Error::storage(format!("object storage: {other}")),
    }
}

impl S3Storage {
    pub fn new(settings: &S3Settings) -> Result<Self> {
        Self::build(settings, None::<object_store::client::ReqwestConnector>)
    }

    /// [`new`](Self::new) with a custom HTTP transport (e.g. a client that resolves a
    /// test host name to a local address).
    pub fn with_connector(settings: &S3Settings, connector: impl HttpConnector) -> Result<Self> {
        Self::build(settings, Some(connector))
    }

    fn build(settings: &S3Settings, connector: Option<impl HttpConnector>) -> Result<Self> {
        let endpoint = settings.endpoint.trim_end_matches('/');
        let insecure = endpoint.starts_with("http://");
        if !insecure && !endpoint.starts_with("https://") {
            return Err(Error::config(
                "the object storage endpoint must be an http(s) URL",
            ));
        }
        if insecure && !settings.allow_http {
            return Err(Error::config(
                "the object storage endpoint is plain http; set allow_http to use it",
            ));
        }
        let prefix = settings.prefix.trim_matches('/').to_owned();
        if !prefix.is_empty() {
            StorageKey::parse(&prefix)
                .map_err(|_| Error::config("the object storage prefix must be a valid key"))?;
        }
        let mut builder = AmazonS3Builder::new()
            .with_endpoint(endpoint)
            .with_region(&settings.region)
            .with_bucket_name(&settings.bucket)
            .with_access_key_id(&settings.access_key_id)
            .with_secret_access_key(&settings.secret_access_key)
            .with_virtual_hosted_style_request(settings.virtual_hosted_style)
            .with_allow_http(settings.allow_http)
            // Set as a whole, so it must carry `allow_http` itself (the builder's own
            // setter lives in the options this replaces).
            .with_client_options(
                ClientOptions::new()
                    .with_timeout(Duration::from_secs(settings.timeout_secs.max(1)))
                    .with_allow_http(settings.allow_http),
            )
            .with_retry(RetryConfig {
                max_retries: 2,
                retry_timeout: Duration::from_secs(settings.timeout_secs.max(1)),
                ..RetryConfig::default()
            });
        if let Some(connector) = connector {
            builder = builder.with_http_connector(connector);
        }
        let store: AmazonS3 = builder
            .build()
            .map_err(|error| Error::config(format!("object storage: {error}")))?;
        Ok(Self {
            store: Arc::new(store),
            prefix,
        })
    }

    fn path(&self, key: &StorageKey) -> ObjectPath {
        if self.prefix.is_empty() {
            ObjectPath::from(key.as_str())
        } else {
            ObjectPath::from(format!("{}/{}", self.prefix, key.as_str()))
        }
    }
}

#[async_trait]
impl Storage for S3Storage {
    async fn put(&self, key: &StorageKey, mut body: ByteReader) -> Result<ObjectMeta> {
        let mut writer = BufWriter::with_capacity(Arc::clone(&self.store), self.path(key), BUFFER);
        let copied = tokio::io::copy(&mut body, &mut writer).await;
        let size = match copied {
            Ok(size) => size,
            Err(error) => {
                // Abandon a started multipart upload so no part is left behind.
                let _ = writer.abort().await;
                return Err(Error::storage(format!("object storage: {error}")));
            }
        };
        writer
            .shutdown()
            .await
            .map_err(|error| Error::storage(format!("object storage: {error}")))?;
        Ok(ObjectMeta {
            size,
            modified: None,
        })
    }

    async fn get(&self, key: &StorageKey, range: Option<ByteRange>) -> Result<ByteReader> {
        if range.is_some_and(|range| range.is_empty()) {
            // S3 refuses empty ranges; an empty read needs no request beyond existence.
            self.store.head(&self.path(key)).await.map_err(s3_error)?;
            return Ok(Box::pin(tokio::io::empty()));
        }
        let options = GetOptions {
            range: range.map(|r| GetRange::Bounded(r.start..r.end)),
            ..GetOptions::default()
        };
        let result = self
            .store
            .get_opts(&self.path(key), options)
            .await
            .map_err(s3_error)?;
        let stream = result
            .into_stream()
            .map_err(|error| std::io::Error::other(error.to_string()));
        Ok(Box::pin(StreamReader::new(stream)))
    }

    async fn delete(&self, key: &StorageKey) -> Result<()> {
        match self.store.delete(&self.path(key)).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(s3_error(error)),
        }
    }

    async fn metadata(&self, key: &StorageKey) -> Result<Option<ObjectMeta>> {
        match self.store.head(&self.path(key)).await {
            Ok(meta) => Ok(Some(ObjectMeta {
                size: meta.size,
                modified: Some(meta.last_modified),
            })),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(s3_error(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> S3Settings {
        S3Settings {
            endpoint: "https://s3.example.com".to_owned(),
            region: "us-east-1".to_owned(),
            bucket: "b".to_owned(),
            access_key_id: "AKID".to_owned(),
            secret_access_key: "very-secret".to_owned(),
            virtual_hosted_style: false,
            allow_http: false,
            prefix: String::new(),
            timeout_secs: 30,
        }
    }

    #[test]
    fn settings_are_checked_and_secrets_never_printed() {
        assert!(S3Storage::new(&settings()).is_ok());
        let debug = format!("{:?}", settings());
        assert!(!debug.contains("very-secret") && !debug.contains("AKID"));
        let http = S3Settings {
            endpoint: "http://127.0.0.1:9000".to_owned(),
            ..settings()
        };
        assert!(matches!(S3Storage::new(&http), Err(Error::Config(_))));
        assert!(
            S3Storage::new(&S3Settings {
                allow_http: true,
                ..http
            })
            .is_ok()
        );
        let ftp = S3Settings {
            endpoint: "ftp://x".to_owned(),
            ..settings()
        };
        assert!(S3Storage::new(&ftp).is_err());
        let bad_prefix = S3Settings {
            prefix: "../x".to_owned(),
            ..settings()
        };
        assert!(S3Storage::new(&bad_prefix).is_err());
        let prefixed = S3Storage::new(&S3Settings {
            prefix: "/site-a/".to_owned(),
            ..settings()
        })
        .expect("valid");
        let key = StorageKey::parse("files/ab/c").expect("valid");
        assert_eq!(prefixed.path(&key).as_ref(), "site-a/files/ab/c");
        let parsed: S3Settings = serde_json::from_value(serde_json::json!({
            "endpoint": "https://x", "region": "r", "bucket": "b",
            "access_key_id": "a", "secret_access_key": "s"
        }))
        .expect("parses");
        assert_eq!(parsed.timeout_secs, 30);
        assert!(!parsed.virtual_hosted_style);
    }
}
