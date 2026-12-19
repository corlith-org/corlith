//! Media configuration and service construction, for the kernel.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use corlith_cache::Clock;
use corlith_core::{Error, Result};
use corlith_db::Db;
use serde::{Deserialize, Serialize};

use crate::admission::{UploadSlotLimits, UploadSlots};
use crate::derivatives::Derivatives;
use crate::files::{FileStore, Quotas};
use crate::rendition::ImageRendition;
use crate::serve::{FileServer, ServeOptions};
use crate::signing::UrlSigner;
use crate::storage::{LocalStorage, S3Settings, S3Storage, StorageRegistry};
use crate::upload::{MediaService, UploadPolicy};
use crate::work::ImageWorkLimits;

/// `[media]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MediaSettings {
    /// Root of the `local` backend (outside any web root). `None`: no local backend.
    pub local_root: Option<PathBuf>,
    /// The `s3` backend, if any.
    pub s3: Option<S3Settings>,
    /// Backend for new public files (`local` or `s3`).
    pub public_backend: String,
    /// Backend for new private files.
    pub private_backend: String,
    /// Where uploads are staged; `None` is the system temporary directory.
    pub temp_dir: Option<PathBuf>,
    pub upload: UploadPolicy,
    pub quotas: Quotas,
    /// Limits on concurrent image work (uploads and derivatives).
    pub image_work: ImageWorkLimits,
    /// Uploads in progress per account, per client address and site-wide.
    pub uploads: UploadSlotLimits,
    pub renditions: Vec<ImageRendition>,
    pub serve: ServeOptions,
    /// How long an unreferenced temporary file is kept before garbage collection, seconds (at
    /// least [`MIN_GC_GRACE_SECS`]).
    pub gc_grace_secs: u64,
    /// Longest a signed URL (private file or derivative) may be valid, seconds.
    pub signed_url_max_secs: u64,
}

impl Default for MediaSettings {
    fn default() -> Self {
        Self {
            local_root: Some(PathBuf::from("storage/files")),
            s3: None,
            public_backend: "local".to_owned(),
            private_backend: "local".to_owned(),
            temp_dir: None,
            upload: UploadPolicy::default(),
            quotas: Quotas::default(),
            image_work: ImageWorkLimits::default(),
            uploads: UploadSlotLimits::default(),
            signed_url_max_secs: 7 * 24 * 3600,
            renditions: Vec::new(),
            serve: ServeOptions::default(),
            gc_grace_secs: 6 * 3600,
        }
    }
}

/// The shortest grace period a site may configure (thirty-second review Y2): a file a save
/// claimed, or a pass found named, is never collected before the save or the pass has recorded
/// it, and a recording lost to a failure has the next hourly run to be made again.
pub const MIN_GC_GRACE_SECS: u64 = 3600;

/// Everything the kernel mounts and registers.
#[derive(Debug, Clone)]
pub struct Media {
    pub service: MediaService,
    pub derivatives: Derivatives,
    pub server: FileServer,
    /// Uploads in progress (take a slot before reading an upload's body).
    pub slots: UploadSlots,
}

impl MediaSettings {
    pub fn gc_grace(&self) -> Duration {
        Duration::from_secs(self.gc_grace_secs)
    }

    /// The configured backends.
    pub fn storages(&self) -> Result<StorageRegistry> {
        let mut registry = StorageRegistry::new();
        if let Some(root) = &self.local_root {
            registry = registry.with("local", Arc::new(LocalStorage::new(root)?))?;
        }
        if let Some(s3) = &self.s3 {
            registry = registry.with("s3", Arc::new(S3Storage::new(s3)?))?;
        }
        Ok(registry)
    }

    /// Build the services. `signing_key` (at least 32 bytes) signs private-file and
    /// derivative URLs; derive it from the site secret. `db` must have
    /// [`SCHEMA`](crate::SCHEMA) applied.
    pub fn build(&self, db: Db, clock: Arc<dyn Clock>, signing_key: &[u8]) -> Result<Media> {
        self.upload.validate()?;
        if self.image_work.running == 0 || self.image_work.per_requester == 0 {
            return Err(Error::config(
                "media.image_work.running and per_requester must be at least 1",
            ));
        }
        if self.signed_url_max_secs == 0 {
            return Err(Error::config(
                "media.signed_url_max_secs must be at least 1",
            ));
        }
        let signer = UrlSigner::new(signing_key)?
            .with_max_lifetime(Duration::from_secs(self.signed_url_max_secs));
        let mut service = MediaService::new(
            FileStore::new(db, clock),
            self.storages()?,
            &self.public_backend,
        )?
        .with_private_backend(&self.private_backend)?
        .with_quotas(self.quotas)
        .with_image_work(self.image_work);
        if let Some(dir) = &self.temp_dir {
            service = service.with_temp_dir(dir.clone());
        }
        let derivatives =
            Derivatives::new(service.clone(), self.renditions.clone(), signer.clone())?
                .with_limits(self.upload.image);
        let server = FileServer::new(service.clone(), signer, self.serve);
        // One client never holds every image slot of signed-in uploaders either.
        let users = service.image_work().limits().users;
        let slots = UploadSlots::new(
            self.uploads
                .shaped()
                .with_client_cap(users.saturating_sub(1)),
        );
        Ok(Media {
            service,
            derivatives,
            server,
            slots,
        })
    }
}
