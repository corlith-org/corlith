//! The upload pipeline.
//!
//! In order, nothing stored until every check passed:
//!
//! 1. the body is streamed to a private temporary directory, counting bytes (the size
//!    limit is enforced while streaming) and hashing;
//! 2. the type is sniffed from the bytes ([`sniff`](crate::sniff)); it must be supported
//!    and allowed, match the declared type (if one was given) and the file-name
//!    extension; dangerous content is refused outright; SVG must pass the SVG check;
//! 3. the scanner and the `file.scan` hook run ([`scan`](crate::scan));
//! 4. images: dimensions, container structure (frames) and the working set are checked
//!    before decoding (bomb limits, then the policy's maximum), then the image is
//!    normalised (metadata stripped, orientation applied, animation flattened unless
//!    kept), all within the image work limits ([`work`](crate::work));
//! 5. duplicates of the same signed-in owner with the same visibility are reused or
//!    refused, by policy (never across owners or visibility, never for anonymous
//!    uploads);
//! 6. the record is inserted under the quotas, then the bytes are stored under a key
//!    derived from the new file's id (never from the file name).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use corlith_core::{Error, HookBus, Result, Text, msg};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::files::{FileRecord, FileStatus, FileStore, Hold, Quotas, Visibility, Written};
use crate::image::{Animation, ImageLimits, RasterFormat};
use crate::key::StorageKey;
use crate::scan::{self, ScanSubject, Scanner};
use crate::sniff::{self, SNIFF_BYTES, Sniffed};
use crate::storage::{Storage, StorageRegistry};
use crate::work::{ClientKey, ImageWork, ImageWorkLimits, Requester};
use crate::{filename, image, svg};

/// What to do when the same owner uploads the same content again, with the same
/// visibility. Anonymous uploads are never treated as duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatePolicy {
    /// Store it again.
    Allow,
    /// Return the existing file instead.
    #[default]
    Reuse,
    /// Refuse the upload.
    Reject,
}

/// Rules for one kind of upload (a field's settings narrow them further).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UploadPolicy {
    pub max_bytes: u64,
    /// MIME types accepted; a subset of [`sniff::SUPPORTED`].
    pub allowed_types: Vec<String>,
    pub image: ImageLimits,
    /// Largest displayed image, besides the bomb limits in `image`.
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// Re-encode images to drop EXIF (with GPS), XMP and comments and to apply the
    /// orientation. On by default; off keeps the uploaded bytes exactly.
    pub strip_metadata: bool,
    pub duplicates: DuplicatePolicy,
}

impl Default for UploadPolicy {
    fn default() -> Self {
        Self {
            max_bytes: 20 * 1024 * 1024,
            allowed_types: [
                "image/jpeg",
                "image/png",
                "image/gif",
                "image/webp",
                "application/pdf",
                "text/plain",
            ]
            .map(str::to_owned)
            .to_vec(),
            image: ImageLimits::default(),
            max_width: None,
            max_height: None,
            strip_metadata: true,
            duplicates: DuplicatePolicy::default(),
        }
    }
}

impl UploadPolicy {
    /// Refuse a policy that allows unsupported types or nothing at all.
    pub fn validate(&self) -> Result<()> {
        if self.max_bytes == 0 {
            return Err(Error::config(
                "an upload policy must allow at least one byte",
            ));
        }
        if self.allowed_types.is_empty() {
            return Err(Error::config(
                "an upload policy must allow at least one type",
            ));
        }
        if let Some(unsupported) = self
            .allowed_types
            .iter()
            .find(|mime| sniff::supported(mime).is_none())
        {
            return Err(Error::config(format!(
                "`{unsupported}` cannot be allowed for uploads"
            )));
        }
        Ok(())
    }

    fn allows(&self, mime: &str) -> bool {
        self.allowed_types
            .iter()
            .any(|allowed| sniff::canonical(allowed) == mime)
    }
}

/// Who uploads what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRequest {
    /// As sent by the client; only sanitized for display, never used as a path.
    pub filename: String,
    /// The client's `Content-Type`, if any.
    pub declared_type: Option<String>,
    pub owner_id: Option<Uuid>,
    /// Who is uploading, for an anonymous upload: the peer address's key
    /// ([`ClientKey::from_ip`]), so one anonymous client cannot take every image slot meant
    /// for anonymous uploads. `ClientKey::Unknown` puts the upload with every other
    /// client whose address is not known.
    pub client: ClientKey,
    pub visibility: Visibility,
}

/// The stored file, and whether it is an earlier upload reused as a duplicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub file: FileRecord,
    pub duplicate: bool,
}

/// Uploads, storage and records together. Cheap to clone.
#[derive(Debug, Clone)]
pub struct MediaService {
    files: FileStore,
    storages: StorageRegistry,
    public_backend: String,
    private_backend: String,
    quotas: Quotas,
    scanner: Option<Arc<dyn Scanner>>,
    hooks: Option<Arc<HookBus>>,
    temp_dir: PathBuf,
    image_work: ImageWork,
}

fn invalid(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid("file", message)
}

/// Longest an upload body may send nothing (tenth review A9): a client that trickles or
/// stalls cannot hold its upload slot for longer.
pub const UPLOAD_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// The slowest whole-body rate an upload may average, in bytes per second, past
/// [`UPLOAD_IDLE_TIMEOUT`] (the overall deadline: [`upload_deadline`]).
pub const UPLOAD_MIN_RATE: u64 = 128 * 1024;

/// `8 MB`, `7.9 MB`, `512 KB`, `100 bytes` (powers of 1024, as browsers report file sizes), never
/// more than it is: a file of the size a limit is said to have fits.
pub fn human_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    let tenths = (bytes % MIB) * 10 / MIB;
    match bytes {
        MIB.. if tenths == 0 => format!("{} MB", bytes / MIB),
        MIB.. => format!("{}.{tenths} MB", bytes / MIB),
        KIB.. => format!("{} KB", bytes / KIB),
        _ => format!("{bytes} bytes"),
    }
}

/// How long receiving a body of at most `max_bytes` may take in all: the idle timeout plus
/// `max_bytes` at [`UPLOAD_MIN_RATE`].
pub fn upload_deadline(max_bytes: u64) -> std::time::Duration {
    UPLOAD_IDLE_TIMEOUT + std::time::Duration::from_secs(max_bytes / UPLOAD_MIN_RATE)
}

/// The English wording of [`upload_too_slow`]: what an upload that ran out of time is told.
pub const UPLOAD_TOO_SLOW: &str = "upload was too slow and was stopped; try again";

/// The message of [`UPLOAD_TOO_SLOW`], shown in the viewer's language.
pub fn upload_too_slow() -> corlith_core::Message {
    msg!("media-upload-too-slow")
}

/// A largest width or height for a message: the number, or "any" where there is no limit.
fn limit(max: Option<u32>) -> String {
    max.map_or_else(
        || Text::from(msg!("media-upload-any-size")).current(),
        |max| max.to_string(),
    )
}

fn io(error: std::io::Error) -> Error {
    Error::storage(format!("upload: {error}"))
}

impl MediaService {
    /// Uploads go to `backend` (which must be in `storages`) for public and private files
    /// alike until [`with_private_backend`](Self::with_private_backend) says otherwise.
    pub fn new(files: FileStore, storages: StorageRegistry, backend: &str) -> Result<Self> {
        storages.get(backend)?;
        Ok(Self {
            files,
            storages,
            public_backend: backend.to_owned(),
            private_backend: backend.to_owned(),
            quotas: Quotas::default(),
            scanner: None,
            hooks: None,
            temp_dir: std::env::temp_dir(),
            image_work: ImageWork::default(),
        })
    }

    pub fn with_private_backend(mut self, backend: &str) -> Result<Self> {
        self.storages.get(backend)?;
        self.private_backend = backend.to_owned();
        Ok(self)
    }

    pub fn with_quotas(mut self, quotas: Quotas) -> Self {
        self.quotas = quotas;
        self
    }

    pub fn with_scanner(mut self, scanner: Arc<dyn Scanner>) -> Self {
        self.scanner = Some(scanner);
        self
    }

    pub fn with_hooks(mut self, hooks: Arc<HookBus>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    /// Where uploads are staged (default: the system temporary directory). Keep it on
    /// the server's own disk and out of any web root.
    pub fn with_temp_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.temp_dir = dir.into();
        self
    }

    /// How many image jobs (uploads and derivatives together) run at once; the other
    /// limits keep their values.
    pub fn with_image_concurrency(self, running: usize) -> Self {
        let limits = ImageWorkLimits {
            running,
            ..self.image_work.limits()
        };
        self.with_image_work(limits)
    }

    /// All the image work limits (see [`work`](crate::work)).
    pub fn with_image_work(mut self, limits: ImageWorkLimits) -> Self {
        self.image_work = ImageWork::new(limits);
        self
    }

    /// The shared image work limiter.
    pub fn image_work(&self) -> &ImageWork {
        &self.image_work
    }

    pub fn files(&self) -> &FileStore {
        &self.files
    }

    pub fn storages(&self) -> &StorageRegistry {
        &self.storages
    }

    pub(crate) fn temp_dir(&self) -> &Path {
        &self.temp_dir
    }

    pub(crate) fn backend_for(&self, visibility: Visibility) -> &str {
        match visibility {
            Visibility::Public => &self.public_backend,
            Visibility::Private => &self.private_backend,
        }
    }

    /// The storage holding `record`'s bytes.
    pub fn storage_of(&self, record: &FileRecord) -> Result<&Arc<dyn Storage>> {
        self.storages.get(&record.backend)
    }

    /// Run an image job for `requester` on the blocking pool, within the limits, answered
    /// by `limits`' deadline (plus the watchdog's grace) at the latest.
    pub(crate) async fn image_job<T: Send + 'static>(
        &self,
        requester: Requester,
        limits: &ImageLimits,
        job: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let deadline = std::time::Duration::from_millis(limits.max_millis.max(1));
        self.image_work.run(requester, deadline, job).await
    }

    /// The backend private files go to, for bytes held outside the library.
    pub fn private_storage(&self) -> Result<(&str, &Arc<dyn Storage>)> {
        let name = self.private_backend.as_str();
        Ok((name, self.storages.get(name)?))
    }

    /// Decide what `bytes` are without storing them in the library: the type sniffed from them,
    /// which the extension of `name` must fit (office documents are archives), nothing
    /// dangerous, and every scanner content. Returns the MIME type and the file as it may be
    /// kept: a picture is held to the limits of `policy` and loses its metadata as one of the
    /// library does ([`Self::settle_picture`]).
    pub async fn examine(
        &self,
        requester: Requester,
        name: &str,
        bytes: Vec<u8>,
        policy: &UploadPolicy,
    ) -> Result<(&'static str, Vec<u8>)> {
        const OFFICE: &[&str] = &["docx", "xlsx", "pptx", "odt", "ods", "odp"];
        let extension = filename::extension(name)
            .ok_or_else(|| invalid(msg!("media-upload-extension-missing")))?;
        if bytes.is_empty() {
            return Err(invalid(msg!("media-upload-empty")));
        }
        let file_type = match sniff::sniff(&bytes[..bytes.len().min(SNIFF_BYTES)]) {
            Sniffed::Known(file_type) => file_type,
            Sniffed::Dangerous(what) => return Err(invalid(sniff::refusal(what))),
            Sniffed::Unknown => return Err(invalid(msg!("media-upload-type-unknown"))),
        };
        let fits = file_type.extensions.contains(&extension.as_str())
            || (file_type.mime == "application/zip" && OFFICE.contains(&extension.as_str()));
        if !fits {
            return Err(invalid(msg!(
                "media-upload-extension-mismatch",
                extension = extension.as_str(),
                mime = file_type.mime
            )));
        }
        if file_type.mime == "image/svg+xml" {
            if bytes.len() > svg::MAX_SVG_BYTES {
                return Err(invalid(msg!("media-upload-svg-too-large")));
            }
            if let Some(problem) = svg::problem(&bytes) {
                return Err(invalid(svg::refusal(problem)));
            }
        }
        let staging = tempfile::Builder::new()
            .prefix("corlith-upload-")
            .tempdir_in(&self.temp_dir)
            .map_err(io)?;
        let path = staging.path().join("upload");
        tokio::fs::write(&path, &bytes).await.map_err(io)?;
        let display = filename::sanitize(name);
        let subject = ScanSubject {
            path: &path,
            mime: file_type.mime,
            size: bytes.len() as u64,
            sha256: &hex::encode(Sha256::digest(&bytes)),
            filename: &display,
        };
        scan::run(self.scanner.as_deref(), self.hooks.as_deref(), &subject).await?;
        let Some(format) = RasterFormat::from_mime(file_type.mime).filter(|_| file_type.raster)
        else {
            return Ok((file_type.mime, bytes));
        };
        let output = staging.path().join("normalized");
        let (_, rewritten) = self
            .settle_picture(requester, &path, &output, format, policy)
            .await?;
        if rewritten {
            let bytes = tokio::fs::read(&output).await.map_err(io)?;
            return Ok((file_type.mime, bytes));
        }
        Ok((file_type.mime, bytes))
    }

    /// Hold the picture at `received` to the limits of `policy` and, if its metadata (the place
    /// it was taken at) or its animation is not to be kept, write it to `output` without them.
    /// Returns its size and whether it was written.
    async fn settle_picture(
        &self,
        requester: Requester,
        received: &Path,
        output: &Path,
        format: RasterFormat,
        policy: &UploadPolicy,
    ) -> Result<((u32, u32), bool)> {
        let limits = policy.image;
        let input = received.to_owned();
        let info = self
            .image_job(requester, &limits, move || {
                image::inspect(&input, format, &limits)
            })
            .await?;
        if policy.max_width.is_some_and(|max| info.width > max)
            || policy.max_height.is_some_and(|max| info.height > max)
        {
            return Err(invalid(msg!(
                "media-upload-too-large-pixels",
                width = info.width,
                height = info.height,
                max_width = limit(policy.max_width),
                max_height = limit(policy.max_height)
            )));
        }
        // An animation that is not to be kept is flattened even when metadata may stay:
        // keeping its bytes would keep every frame.
        let flatten = info.animated && limits.animation != Animation::Keep;
        if !policy.strip_metadata && !flatten {
            return Ok(((info.width, info.height), false));
        }
        let (input, target) = (received.to_owned(), output.to_owned());
        let info = self
            .image_job(requester, &limits, move || {
                image::normalize(&input, &target, format, &limits)
            })
            .await?;
        Ok(((info.width, info.height), true))
    }

    /// Validate and store an upload. See the [module docs](self) for the order of checks.
    pub async fn upload(
        &self,
        request: &UploadRequest,
        body: impl AsyncRead + Send + Unpin,
        policy: &UploadPolicy,
    ) -> Result<Upload> {
        policy.validate()?;
        let requester = Requester::uploader(request.owner_id, request.client);
        let display = filename::sanitize(&request.filename);
        let extension = filename::extension(&request.filename)
            .ok_or_else(|| invalid(msg!("media-upload-extension-missing")))?;
        let staging = tempfile::Builder::new()
            .prefix("corlith-upload-")
            .tempdir_in(&self.temp_dir)
            .map_err(io)?;
        let received = staging.path().join("upload");
        let (size, sha256, head) = receive(body, &received, policy.max_bytes).await?;
        if size == 0 {
            return Err(invalid(msg!("media-upload-empty")));
        }

        let file_type = match sniff::sniff(&head) {
            Sniffed::Known(file_type) => file_type,
            Sniffed::Dangerous(what) => {
                return Err(invalid(sniff::refusal(what)));
            }
            Sniffed::Unknown => return Err(invalid(msg!("media-upload-type-unknown"))),
        };
        if !policy.allows(file_type.mime) {
            return Err(invalid(msg!(
                "media-upload-type-not-allowed",
                mime = file_type.mime
            )));
        }
        if let Some(declared) = &request.declared_type {
            let declared = sniff::canonical(declared);
            if declared != "application/octet-stream" && declared != file_type.mime {
                return Err(invalid(msg!(
                    "media-upload-type-mismatch",
                    mime = file_type.mime,
                    declared = declared.as_str()
                )));
            }
        }
        if !file_type.extensions.contains(&extension.as_str()) {
            return Err(invalid(msg!(
                "media-upload-extension-mismatch",
                extension = extension.as_str(),
                mime = file_type.mime
            )));
        }
        if file_type.mime == "image/svg+xml" {
            if size > svg::MAX_SVG_BYTES as u64 {
                return Err(invalid(msg!("media-upload-svg-too-large")));
            }
            let document = tokio::fs::read(&received).await.map_err(io)?;
            if let Some(problem) = svg::problem(&document) {
                return Err(invalid(svg::refusal(problem)));
            }
        }

        scan::run(
            self.scanner.as_deref(),
            self.hooks.as_deref(),
            &ScanSubject {
                path: &received,
                mime: file_type.mime,
                size,
                sha256: &sha256,
                filename: &display,
            },
        )
        .await?;

        let (mut stored, mut size, mut sha256) = (received.clone(), size, sha256);
        let mut dimensions = None;
        if let Some(format) = RasterFormat::from_mime(file_type.mime).filter(|_| file_type.raster) {
            let output = staging.path().join("normalized");
            let (settled, rewritten) = self
                .settle_picture(requester, &received, &output, format, policy)
                .await?;
            dimensions = Some(settled);
            if rewritten {
                (size, sha256) = hash_file(&output).await?;
                stored = output;
            }
        }

        // Only the uploader's own earlier file of the same visibility can be a duplicate:
        // anonymous uploaders are not one principal, and another owner's or another
        // visibility's record must never be returned, changed or revealed (the response
        // for content someone else uploaded is that of new content).
        let duplicate = match (policy.duplicates, request.owner_id) {
            (DuplicatePolicy::Allow, _) | (_, None) => None,
            (_, Some(owner)) => {
                self.files
                    .find_duplicate(&sha256, owner, request.visibility)
                    .await?
            }
        };
        if let Some(existing) = duplicate {
            if policy.duplicates == DuplicatePolicy::Reject {
                return Err(invalid("was already uploaded"));
            }
            return Ok(Upload {
                file: existing,
                duplicate: true,
            });
        }

        let id = Uuid::now_v7();
        let now = self.files.now();
        let record = FileRecord {
            id,
            backend: self.backend_for(request.visibility).to_owned(),
            storage_key: StorageKey::original(id),
            size,
            sha256,
            mime: file_type.mime.to_owned(),
            filename: display,
            owner_id: request.owner_id,
            visibility: request.visibility,
            status: FileStatus::Temporary,
            width: dimensions.map(|(w, _)| w),
            height: dimensions.map(|(_, h)| h),
            created_at: now,
            updated_at: now,
        };
        // The original is held in the transaction that inserts its row, before its bytes are
        // written (thirty-fourth review AA1): a deletion or erasure meanwhile waits for this
        // write, and the bytes are removed here if the file is gone once they have landed.
        let hold = Hold::new(id, &record.backend, &record.storage_key);
        self.files.insert(&record, &hold, &self.quotas).await?;
        let storage = self.storage_of(&record)?;
        let put = self
            .files
            .held(&hold, async {
                let file = tokio::fs::File::open(&stored).await.map_err(io)?;
                storage.put(&record.storage_key, Box::pin(file)).await
            })
            .await;
        let failed = match put {
            Ok(_) => match self.files.confirm_write(&hold, None).await? {
                Written::Confirmed => {
                    return Ok(Upload {
                        file: record,
                        duplicate: false,
                    });
                }
                Written::FileGone => Error::not_found("file"),
                Written::HoldLost => Error::storage("the upload took too long to store; try again"),
            },
            Err(error) => error,
        };
        // Release the record and its quota and remove whatever was written, as a deletion
        // (never an erasure: AA3) and only while nothing names the row (thirty-fifth review
        // AB2); what the store does not confirm, the removal job retries.
        match self.files.give_up_write(&hold, true, &self.storages).await {
            Ok(given_up) if given_up.kept => {
                tracing::warn!(file = %id, "an upload that did not complete is named by something: its row is kept without its bytes");
                Err(Error::storage(format!(
                    "the upload did not complete ({failed}); something already names its file \
                     {id}, so the file is kept and its stored bytes are missing"
                )))
            }
            Ok(_) => Err(failed),
            Err(error) => {
                tracing::warn!(file = %id, %error, "an upload that did not complete was not cleaned up yet");
                Err(failed)
            }
        }
    }
}

/// Stream `body` into a new file at `path`: `(size, sha256 hex, first bytes)`. Fails as
/// soon as more than `max_bytes` arrive.
async fn receive(
    mut body: impl AsyncRead + Unpin,
    path: &Path,
    max_bytes: u64,
) -> Result<(u64, String, Vec<u8>)> {
    let mut file = tokio::fs::File::create(path).await.map_err(io)?;
    let mut hash = Sha256::new();
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    let mut size: u64 = 0;
    let mut buffer = vec![0_u8; 64 * 1024];
    let deadline = tokio::time::Instant::now() + upload_deadline(max_bytes);
    loop {
        // Each read waits at most the idle timeout, and never past the overall deadline.
        let wait = deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .min(UPLOAD_IDLE_TIMEOUT);
        let read = tokio::time::timeout(wait, body.read(&mut buffer))
            .await
            .map_err(|_| invalid(upload_too_slow()))?
            .map_err(|_| invalid(msg!("media-upload-interrupted")))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > max_bytes {
            return Err(invalid(msg!(
                "media-upload-too-large",
                limit = human_size(max_bytes)
            )));
        }
        let chunk = &buffer[..read];
        hash.update(chunk);
        if head.len() < SNIFF_BYTES {
            let take = (SNIFF_BYTES - head.len()).min(read);
            head.extend_from_slice(&chunk[..take]);
        }
        file.write_all(chunk).await.map_err(io)?;
    }
    file.flush().await.map_err(io)?;
    Ok((size, hex::encode(hash.finalize()), head))
}

/// `(size, sha256 hex)` of a file, streamed.
async fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut file = tokio::fs::File::open(path).await.map_err(io)?;
    let mut hash = Sha256::new();
    let mut size: u64 = 0;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).await.map_err(io)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hash.update(&buffer[..read]);
    }
    Ok((size, hex::encode(hash.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_said_as_people_read_it_and_never_too_large() {
        assert_eq!(human_size(8 * 1024 * 1024), "8 MB");
        assert_eq!(human_size(8 * 1024 * 1024 - 16 * 1024), "7.9 MB");
        assert_eq!(human_size(1536 * 1024), "1.5 MB");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(100), "100 bytes");
    }

    #[test]
    fn policies_are_checked() {
        assert!(UploadPolicy::default().validate().is_ok());
        let html = UploadPolicy {
            allowed_types: vec!["text/html".to_owned()],
            ..UploadPolicy::default()
        };
        assert!(matches!(html.validate(), Err(Error::Config(_))));
        let exe = UploadPolicy {
            allowed_types: vec!["application/x-msdownload".to_owned()],
            ..UploadPolicy::default()
        };
        assert!(exe.validate().is_err());
        let none = UploadPolicy {
            allowed_types: Vec::new(),
            ..UploadPolicy::default()
        };
        assert!(none.validate().is_err());
        let zero = UploadPolicy {
            max_bytes: 0,
            ..UploadPolicy::default()
        };
        assert!(zero.validate().is_err());
        let alias = UploadPolicy {
            allowed_types: vec!["image/JPG".to_owned()],
            ..UploadPolicy::default()
        };
        assert!(alias.validate().is_ok());
        assert!(alias.allows("image/jpeg"));
    }
}
