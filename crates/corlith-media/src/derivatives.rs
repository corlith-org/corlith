//! Image derivatives: renderings of a stored image through an [`ImageRendition`].
//!
//! A derivative is addressed by rendition and file and served only for a URL the site
//! signed ([`Derivatives::url`]): the signature covers the rendition's name and rendering
//! digest and the file id, so nobody can request a rendition that does not exist, a file the
//! site never linked to a rendition, or an old rendering. Private files' derivative URLs must
//! expire. Generation runs on the blocking pool within the media service's image
//! concurrency limit, once per derivative at a time (single flight; other requests wait),
//! a picture none can be made of is refused for a while without another try ([`REFUSED_FOR`]),
//! and the result is stored beside the original and recorded so it is reused and deleted
//! with its file.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Identifier, Result, ValidationErrors};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::files::{DerivativeRecord, FileRecord, Hold, Take, Visibility, Written};
use crate::image::{self, ImageLimits, RasterFormat};
use crate::key::StorageKey;
use crate::rendition::ImageRendition;
use crate::signing::{Signature, UrlSigner};
use crate::upload::MediaService;
use crate::work::Requester;

/// The signing purpose of derivative URLs.
pub const PURPOSE: &str = "image_rendition";

/// How often a renderer that found its rendition held by another instance (or claimed by the
/// removal job) looks again for that instance's result (thirty-fifth review AB1).
const BUSY_POLL: Duration = Duration::from_millis(100);
/// The longest pause between two looks while it waits.
const BUSY_POLL_MOST: Duration = Duration::from_secs(2);

/// How long a picture that no rendition could be made of is refused without another try: every
/// one reads the whole original, and pages ask with each visit (tenth review A7). Only for what the
/// picture itself decides: work that ran out of time is tried again by the next page
/// (seventy-seventh review BR6), within the places there are for it.
pub const REFUSED_FOR: Duration = Duration::from_secs(5 * 60);
/// The refusals remembered at most.
const MOST_REFUSED: usize = 1024;

/// The answer while another request or instance is still generating a derivative.
fn still_generating() -> Error {
    Error::storage("the image derivative is still being generated")
}

/// A file, and the rendition of it by name and digest.
type Flight = (Uuid, String);
/// Each rendition by name, with the digest of what it renders now.
type Defined = HashMap<String, (ImageRendition, String)>;
type Flights = Mutex<HashMap<Flight, Arc<tokio::sync::Mutex<()>>>>;
/// Until when each is refused, and why.
type Refused = Mutex<HashMap<Flight, (DateTime<Utc>, ValidationErrors)>>;

/// Derivative generation and URLs. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Derivatives {
    media: MediaService,
    renditions: Arc<RwLock<Arc<Defined>>>,
    signer: UrlSigner,
    flights: Arc<Flights>,
    refused: Arc<Refused>,
    wait: Duration,
    limits: ImageLimits,
}

impl Derivatives {
    /// `renditions` are validated; names must be unique.
    pub fn new(
        media: MediaService,
        renditions: Vec<ImageRendition>,
        signer: UrlSigner,
    ) -> Result<Self> {
        Ok(Self {
            media,
            renditions: Arc::new(RwLock::new(Arc::new(defined_by(renditions)?))),
            signer,
            flights: Arc::new(Mutex::new(HashMap::new())),
            refused: Arc::new(Mutex::new(HashMap::new())),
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

    /// Replace the renditions, for every clone of this: validated like those given at first.
    pub fn set_renditions(&self, renditions: Vec<ImageRendition>) -> Result<()> {
        let defined = Arc::new(defined_by(renditions)?);
        *self
            .renditions
            .write()
            .unwrap_or_else(PoisonError::into_inner) = defined;
        Ok(())
    }

    fn all(&self) -> Arc<Defined> {
        Arc::clone(
            &self
                .renditions
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    pub fn rendition(&self, name: &str) -> Option<ImageRendition> {
        self.all().get(name).map(|(rendition, _)| rendition.clone())
    }

    /// The renditions made anew when a page asks: (name, digest of its rendering now).
    pub fn defined(&self) -> Vec<(String, String)> {
        self.all()
            .iter()
            .map(|(name, (_, digest))| (name.clone(), digest.clone()))
            .collect()
    }

    fn lookup(&self, name: &str) -> Result<(ImageRendition, String)> {
        self.all()
            .get(name)
            .cloned()
            .ok_or_else(|| Error::not_found("image rendition"))
    }

    fn resource(rendition: &Identifier, digest: &str, file: Uuid) -> String {
        format!("{rendition}/{digest}/{file}")
    }

    /// The path and query of `file`'s derivative for `rendition`, below `base` (where the
    /// kernel mounts derivatives, e.g. `/files/renditions`). Private files need an expiry.
    pub fn url(
        &self,
        base: &str,
        rendition: &str,
        file: &FileRecord,
        expires: Option<DateTime<Utc>>,
    ) -> Result<String> {
        let (rendition, digest) = &self.lookup(rendition)?;
        if RasterFormat::from_mime(&file.mime).is_none() {
            return Err(Error::invalid(
                "file",
                "is not an image a rendition can be made of",
            ));
        }
        if file.visibility == Visibility::Private && expires.is_none() {
            return Err(Error::invalid(
                "expires",
                "derivative URLs of private files must expire",
            ));
        }
        let signature = self.signer.sign_at(
            PURPOSE,
            &Self::resource(&rendition.name, digest, file.id),
            expires,
            self.media.files().clock().now(),
        )?;
        Ok(format!(
            "{}/{}/{}?{}",
            base.trim_end_matches('/'),
            rendition.name,
            file.id,
            signature.query()
        ))
    }

    /// Check a request for a derivative and return it, generating it if needed.
    pub async fn resolve(
        &self,
        rendition: &str,
        file_id: Uuid,
        signature: &Signature,
    ) -> Result<(FileRecord, DerivativeRecord)> {
        let (definition, digest) = &self.lookup(rendition)?;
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
        let derivative = self.generate(rendition, &file).await?;
        Ok((file, derivative))
    }

    /// The derivative of `file` for `rendition`, generated now if it does not exist (eager
    /// generation, e.g. right after an upload). No signature is checked.
    pub async fn generate(&self, rendition: &str, file: &FileRecord) -> Result<DerivativeRecord> {
        let (definition, digest) = &self.lookup(rendition)?;
        let source = RasterFormat::from_mime(&file.mime)
            .ok_or_else(|| Error::invalid("file", "is not an image a rendition can be made of"))?;
        if let Some(existing) = self.existing(file, definition, digest).await? {
            return Ok(existing);
        }
        let flight = (file.id, format!("{}/{digest}", definition.name));
        self.not_refused(&flight)?;
        let lock = {
            let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(flights.entry(flight.clone()).or_default())
        };
        let outcome = async {
            let _guard = tokio::time::timeout(self.wait, lock.lock())
                .await
                .map_err(|_| still_generating())?;
            if let Some(existing) = self.existing(file, definition, digest).await? {
                return Ok(existing);
            }
            self.not_refused(&flight)?;
            let made = self.render(file, source, definition, digest).await;
            // The picture's own fault. What the store, a full queue or a slow moment refuses is
            // tried again.
            if let Err(Error::Validation(why)) = &made
                && !image::ran_out_of_time(why)
            {
                self.refuse(flight.clone(), why.clone());
            }
            made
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

    /// [`generate`](Self::generate), for a caller that can wait: refused because others are being
    /// made, it asks again until `patience` has passed.
    pub async fn generate_in_turn(
        &self,
        rendition: &str,
        file: &FileRecord,
        patience: Duration,
    ) -> Result<DerivativeRecord> {
        let deadline = tokio::time::Instant::now() + patience;
        let mut pause = BUSY_POLL;
        loop {
            match self.generate(rendition, file).await {
                Err(Error::Conflict(_)) if tokio::time::Instant::now() + pause < deadline => {
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(BUSY_POLL_MOST);
                }
                outcome => return outcome,
            }
        }
    }

    /// The derivative of `file` if it was made already: nothing is made for it.
    pub async fn ready(
        &self,
        rendition: &str,
        file: &FileRecord,
    ) -> Result<Option<DerivativeRecord>> {
        let (definition, digest) = &self.lookup(rendition)?;
        self.existing(file, definition, digest).await
    }

    /// What the renditions are now: another text once one is added, dropped or changed.
    pub fn fingerprint(&self) -> String {
        let mut all: Vec<String> = self
            .all()
            .iter()
            .map(|(name, (_, digest))| format!("{name}:{digest}"))
            .collect();
        all.sort();
        hex::encode(Sha256::digest(all.join("\n")))
    }

    /// The refusal of a moment ago, if there was one.
    fn not_refused(&self, flight: &Flight) -> Result<()> {
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        match refused.get(flight) {
            Some((until, why)) if *until > self.media.files().clock().now() => {
                Err(Error::Validation(why.clone()))
            }
            _ => Ok(()),
        }
    }

    fn refuse(&self, flight: Flight, why: ValidationErrors) {
        let now = self.media.files().clock().now();
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if refused.len() >= MOST_REFUSED {
            refused.retain(|_, (until, _)| *until > now);
        }
        if refused.len() < MOST_REFUSED {
            refused.insert(flight, (now + REFUSED_FOR, why));
        }
    }

    async fn existing(
        &self,
        file: &FileRecord,
        rendition: &ImageRendition,
        digest: &str,
    ) -> Result<Option<DerivativeRecord>> {
        let Some(record) = self
            .media
            .files()
            .derivative(file.id, &rendition.name, digest)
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
        rendition: &ImageRendition,
        digest: &str,
    ) -> Result<DerivativeRecord> {
        let storage = self.media.storage_of(file)?;
        let staging = tempfile::Builder::new()
            .prefix("corlith-rendition-")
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
        let (job_rendition, job_input, job_output) =
            (rendition.clone(), input.clone(), output.clone());
        let info = self
            .media
            .image_job(Requester::Derivatives, &limits, move || {
                image::derive(&job_input, &job_output, source, &job_rendition, &limits)
            })
            .await?;
        let key =
            StorageKey::derivative(&rendition.name, digest, file.id, info.format.extension())?;
        let files = self.media.files();
        // Held before anything is written, and not written at all once the file is gone
        // (thirty-third review Z2; thirty-fourth review AA2): a rendition racing its file's
        // deletion leaves no bytes behind, even if this process stops half way.
        let hold = Hold::rendition(file.id, &file.backend, &key);
        // Another instance writing the same rendition, or the removal job deleting an earlier
        // copy, holds the object (thirty-fifth review AB1): wait for its result, or for the
        // object to be free, within the rendition wait.
        // While it waits it polls with plain reads, backing off, and takes the hold (a write
        // transaction that locks the file's row) only once the object looks free (thirty-sixth
        // review AC4).
        let deadline = tokio::time::Instant::now() + self.wait;
        let (mut pause, mut free) = (BUSY_POLL, true);
        loop {
            if free && files.hold_write(&hold).await? == Take::Taken {
                break;
            }
            if let Some(existing) = self.existing(file, rendition, digest).await? {
                return Ok(existing);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(still_generating());
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(BUSY_POLL_MOST);
            free = files.looks_free(&hold).await?;
        }
        let written = files
            .held(&hold, async {
                let reader = tokio::fs::File::open(&output)
                    .await
                    .map_err(|error| Error::storage(format!("derivative: {error}")))?;
                storage.put(&key, Box::pin(reader)).await
            })
            .await;
        let record = written.map(|meta| DerivativeRecord {
            backend: file.backend.clone(),
            storage_key: key.clone(),
            mime: info.format.mime().to_owned(),
            size: meta.size,
            created_at: self.media.files().now(),
        });
        let outcome = match &record {
            Ok(record) => {
                files
                    .confirm_write(&hold, Some((&rendition.name, digest, record)))
                    .await?
            }
            Err(_) => Written::HoldLost,
        };
        if outcome == Written::Confirmed {
            return record;
        }
        // The write failed, the file was deleted meanwhile, or the hold was taken: the object
        // is given up and removed here; what the store does not confirm, the removal job
        // retries.
        let pending = files
            .give_up_write(&hold, false, self.media.storages())
            .await?
            .pending;
        if pending > 0 {
            tracing::warn!(
                file = %file.id,
                pending,
                "a rendition given up is not removed yet; the removal job retries it"
            );
        }
        match (record, outcome) {
            (Err(error), _) => Err(error),
            (Ok(_), Written::FileGone) => Err(Error::not_found("file")),
            (Ok(_), _) => Err(Error::storage(
                "the image derivative took too long to store (its hold lapsed); try again",
            )),
        }
    }
}

/// The renditions checked, by name; names must be unique.
fn defined_by(renditions: Vec<ImageRendition>) -> Result<Defined> {
    let mut by_name = HashMap::new();
    for rendition in renditions {
        rendition.validate()?;
        let digest = rendition.digest()?;
        let name = rendition.name.to_string();
        if by_name.insert(name.clone(), (rendition, digest)).is_some() {
            return Err(Error::config(format!(
                "image rendition `{name}` is defined twice"
            )));
        }
    }
    Ok(by_name)
}
