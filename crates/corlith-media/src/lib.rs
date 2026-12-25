//! Files and media.
//!
//! * **Storage** ([`storage`]): the streaming [`Storage`] trait with a local filesystem
//!   backend ([`LocalStorage`]: generated keys only, atomic writes, non-executable files)
//!   and an S3-compatible one ([`S3Storage`]: path-style or virtual-host style).
//! * **Uploads** ([`MediaService::upload`]): size limits while streaming, type sniffing
//!   against an allow-list, the declared type and the extension, refusal of dangerous
//!   content, SVG checks, display-name sanitising, quotas, duplicate detection and a scan
//!   hook point ([`scan`]).
//! * **Images** ([`image`]): header checks against decompression bombs, metadata
//!   stripping (EXIF/GPS) and orientation normalising, and **derivatives**
//!   ([`Derivatives`]) through named [`ImageRendition`]s behind signed URLs, with a concurrency
//!   limit and single flight.
//! * **Records** ([`FileStore`]): the `files` table on every database, usage tracking from
//!   entity hooks ([`hooks`]) and every other holder ([`named`]: what a value names), and
//!   garbage collection of temporary files nothing names.
//! * **Fields** ([`FileField`]): the `file` and `image` field types.
//! * **Serving** ([`FileServer`]): stored type only, `nosniff`, sandboxing CSP,
//!   attachment unless inline-safe, ranges, ETags, cache headers; private files only via
//!   signed, expiring URLs ([`UrlSigner`]) or an access-checked route.
//! * **Admission** ([`UploadSlots`]): uploads in progress per account, per client address
//!   and site-wide, with slots reserved for uploaders the caller trusts.
//!
//! Time is injectable through [`corlith_cache::Clock`].

pub mod admission;
pub mod derivatives;
pub mod field;
pub mod filename;
pub mod files;
pub mod hooks;
pub mod image;
pub mod key;
pub mod named;
pub mod rendition;
pub mod scan;
mod schema;
pub mod serve;
mod settings;
pub mod signing;
pub mod sniff;
pub mod storage;
pub mod svg;
pub mod upload;
pub mod work;

pub use crate::admission::{UploadSlot, UploadSlotLimits, UploadSlots};
pub use crate::derivatives::Derivatives;
pub use crate::field::{FileField, FileFieldSettings};
pub use crate::files::{
    CITED, DETACHED_DELETION_LIMIT, DRAFT, Decision, Deleted, DerivativeRecord, EntityFiles,
    FINAL_PASS_AFTER, FilePage, FileRecord, FileReference, FileStatus, FileStore, GcReport,
    HOLD_LEASE, KEEPS_ONLY, KEPT, LostObject, MAX_DETACHED_DELETIONS, NAMED, Outstanding,
    PendingRemoval, Quotas, RECENT_CLAIM, REMOVAL_CLAIM_LEASE, REMOVAL_DELETE_TIMEOUT,
    REMOVAL_RETRY_FIRST, REMOVAL_RETRY_MOST, RENDITION_HOLD_LEASE, REVISION, REVISION_HOLDER,
    RemovalCause, RemovalReport, UNDECIDED, Usage, Visibility, holder_id, holder_type,
};
pub use crate::image::{Animation, ImageInfo, ImageLimits, RasterFormat};
pub use crate::key::StorageKey;
pub use crate::named::{
    Markup, MarkupUrls, file_in_url, holds_formatted_text, ids_in, named_files,
};
pub use crate::rendition::{Anchor, ImageRendition, Operation};
pub use crate::scan::{HOOK_SCAN, ScanSubject, ScanVerdict, Scanner};
pub use crate::schema::SCHEMA;
pub use crate::serve::{DEFAULT_PUBLIC_MAX_AGE, FileServer, ServeOptions, Telling, etag_matches};
pub use crate::settings::{MIN_GC_GRACE_SECS, Media, MediaSettings};
pub use crate::signing::{Signature, UrlSigner};
pub use crate::storage::{
    ByteRange, ByteReader, LocalStorage, ObjectMeta, S3Settings, S3Storage, Storage,
    StorageRegistry,
};
pub use crate::upload::{
    DuplicatePolicy, MediaService, Upload, UploadPolicy, UploadRequest, human_size,
};
pub use crate::work::{ClientKey, ImageWork, ImageWorkLimits, Requester, WATCHDOG_GRACE};

/// Provider name for this crate's migrations and hook registrations.
pub const PROVIDER: &str = "media";
