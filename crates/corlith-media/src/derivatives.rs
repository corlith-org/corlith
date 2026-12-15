//! Image derivatives: renderings of a stored image through an [`ImageStyle`].
//!
//! A derivative is addressed by style and file and served only for a URL the site
//! signed ([`Derivatives::url`]): the signature covers the style's name and rendering
//! digest and the file id, so nobody can request a style that does not exist, a file the
//! site never linked to a style, or an old rendering. Private files' derivative URLs must
//! expire. Generation runs on the blocking pool within the media service's image
//! concurrency limit, once per derivative at a time (single flight; other requests wait),
//! and the result is stored beside the original and recorded so it is reused and deleted
//! with its file.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, MachineName, Result};
use uuid::Uuid;

use crate::files::{DerivativeRecord, FileRecord, Visibility};
use crate::image::{self, ImageLimits, RasterFormat};
use crate::key::StorageKey;
use crate::signing::{Signature, UrlSigner};
use crate::style::ImageStyle;
use crate::upload::MediaService;
use crate::work::Requester;

/// The signing purpose of derivative URLs.
pub const PURPOSE: &str = "image_style";

type Flights = Mutex<HashMap<(Uuid, String), Arc<tokio::sync::Mutex<()>>>>;

/// Derivative generation and URLs. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Derivatives {
    media: MediaService,
    styles: Arc<HashMap<String, (ImageStyle, String)>>,
    signer: UrlSigner,
    flights: Arc<Flights>,
    wait: Duration,
    limits: ImageLimits,
}

impl Derivatives {
    /// `styles` are validated; names must be unique.
    pub fn new(media: MediaService, styles: Vec<ImageStyle>, signer: UrlSigner) -> Result<Self> {
        let mut by_name = HashMap::new();
        for style in styles {
            style.validate()?;
            let digest = style.digest()?;
            let name = style.name.to_string();
            if by_name.insert(name.clone(), (style, digest)).is_some() {
                return Err(Error::config(format!(
                    "image style `{name}` is defined twice"
                )));
            }
        }
        Ok(Self {
            media,
            styles: Arc::new(by_name),
            signer,
            flights: Arc::new(Mutex::new(HashMap::new())),
            wait: Duration::from_secs(30),
            limits: ImageLimits::default(),
        })
    }

    /// How long a request waits for another generating the same derivative.
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// Decoding limits for source images (default [`ImageLimits::default`]).
    pub fn with_limits(mut self, limits: ImageLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn style(&self, name: &str) -> Option<&ImageStyle> {
        self.styles.get(name).map(|(style, _)| style)
    }

    fn lookup(&self, name: &str) -> Result<&(ImageStyle, String)> {
        self.styles
            .get(name)
            .ok_or_else(|| Error::not_found("image style"))
    }

    fn resource(style: &MachineName, digest: &str, file: Uuid) -> String {
        format!("{style}/{digest}/{file}")
    }

    /// The path and query of `file`'s derivative for `style`, below `base` (where the
    /// kernel mounts derivatives, e.g. `/files/styles`). Private files need an expiry.
    pub fn url(
        &self,
        base: &str,
        style: &str,
        file: &FileRecord,
        expires: Option<DateTime<Utc>>,
    ) -> Result<String> {
        let (style, digest) = self.lookup(style)?;
        if RasterFormat::from_mime(&file.mime).is_none() {
            return Err(Error::invalid("file", "is not an image that can be styled"));
        }
        if file.visibility == Visibility::Private && expires.is_none() {
            return Err(Error::invalid(
                "expires",
                "derivative URLs of private files must expire",
            ));
        }
        let signature = self.signer.sign_at(
            PURPOSE,
            &Self::resource(&style.name, digest, file.id),
            expires,
            self.media.files().clock().now(),
        )?;
        Ok(format!(
            "{}/{}/{}?{}",
            base.trim_end_matches('/'),
            style.name,
            file.id,
            signature.query()
        ))
    }

    /// Check a request for a derivative and return it, generating it if needed.
    pub async fn resolve(
        &self,
        style: &str,
        file_id: Uuid,
        signature: &Signature,
    ) -> Result<(FileRecord, DerivativeRecord)> {
        let (definition, digest) = self.lookup(style)?;
        let now = self.media.files().clock().now();
        self.signer.verify(
            PURPOSE,
            &Self::resource(&definition.name, digest, file_id),
            signature,
            now,
        )?;
        let file = self.media.files().get(file_id).await?;
        if file.visibility == Visibility::Private && signature.expires.is_none() {
            return Err(Error::access_denied("invalid or expired signature"));
        }
        let derivative = self.generate(style, &file).await?;
        Ok((file, derivative))
    }

    /// The derivative of `file` for `style`, generated now if it does not exist (eager
    /// generation, e.g. right after an upload). No signature is checked.
    pub async fn generate(&self, style: &str, file: &FileRecord) -> Result<DerivativeRecord> {
        let (definition, digest) = self.lookup(style)?;
        let source = RasterFormat::from_mime(&file.mime)
            .ok_or_else(|| Error::invalid("file", "is not an image that can be styled"))?;
        if let Some(existing) = self.existing(file, definition, digest).await? {
            return Ok(existing);
        }
        let flight = (file.id, format!("{}/{digest}", definition.name));
        let lock = {
            let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(flights.entry(flight.clone()).or_default())
        };
        let outcome = async {
            let _guard = tokio::time::timeout(self.wait, lock.lock())
                .await
                .map_err(|_| Error::storage("the image derivative is still being generated"))?;
            if let Some(existing) = self.existing(file, definition, digest).await? {
                return Ok(existing);
            }
            self.render(file, source, definition, digest).await
        }
        .await;
        {
            let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
            if Arc::strong_count(&lock) <= 2 {
                flights.remove(&flight);
            }
        }
        outcome
    }

    async fn existing(
        &self,
        file: &FileRecord,
        style: &ImageStyle,
        digest: &str,
    ) -> Result<Option<DerivativeRecord>> {
        let Some(record) = self
            .media
            .files()
            .derivative(file.id, &style.name, digest)
            .await?
        else {
            return Ok(None);
        };
        let storage = self.media.storages().get(&record.backend)?;
        // A recorded derivative whose bytes went missing is generated again.
        Ok(storage.exists(&record.storage_key).await?.then_some(record))
    }

    async fn render(
        &self,
        file: &FileRecord,
        source: RasterFormat,
        style: &ImageStyle,
        digest: &str,
    ) -> Result<DerivativeRecord> {
        let storage = self.media.storage_of(file)?;
        let staging = tempfile::Builder::new()
            .prefix("corlith-style-")
            .tempdir_in(self.media.temp_dir())
            .map_err(|error| Error::storage(format!("derivative: {error}")))?;
        let input = staging.path().join("source");
        let output = staging.path().join("derivative");
        {
            let mut reader = storage.get(&file.storage_key, None).await?;
            let mut target = tokio::fs::File::create(&input)
                .await
                .map_err(|error| Error::storage(format!("derivative: {error}")))?;
            tokio::io::copy(&mut reader, &mut target)
                .await
                .map_err(|error| Error::storage(format!("derivative: {error}")))?;
        }
        let limits = self.limits;
        let (job_style, job_input, job_output) = (style.clone(), input.clone(), output.clone());
        let info = self
            .media
            .image_job(Requester::Derivatives, &limits, move || {
                image::derive(&job_input, &job_output, source, &job_style, &limits)
            })
            .await?;
        let key = StorageKey::derivative(&style.name, digest, file.id, info.format.extension())?;
        let reader = tokio::fs::File::open(&output)
            .await
            .map_err(|error| Error::storage(format!("derivative: {error}")))?;
        let meta = storage.put(&key, Box::pin(reader)).await?;
        let record = DerivativeRecord {
            backend: file.backend.clone(),
            storage_key: key,
            mime: info.format.mime().to_owned(),
            size: meta.size,
            created_at: self.media.files().now(),
        };
        if let Err(error) = self
            .media
            .files()
            .record_derivative(file.id, &style.name, digest, &record)
            .await
        {
            // The file was deleted meanwhile: do not leave its derivative behind.
            let _ = storage.delete(&record.storage_key).await;
            return Err(error);
        }
        Ok(record)
    }
}
