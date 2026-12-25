//! Serving stored files over HTTP.
//!
//! Every response carries the stored (sniffed) `Content-Type` only,
//! `X-Content-Type-Options: nosniff`, a sandboxing `Content-Security-Policy`, and a
//! `Content-Disposition` that is `inline` only for types on the inline allow-list
//! (raster images, audio, video, plain text) and `attachment` for everything else (PDF,
//! SVG, archives). Strong `ETag`s (the content hash) and `Last-Modified` answer
//! conditional requests with `304`; single byte ranges get `206` (`416` when
//! unsatisfiable; `If-Range` honoured). Public files are cacheable; private files are
//! `private, no-store` and are only served through a valid signature
//! ([`FileServer::serve`]) or after the caller checked access
//! ([`FileServer::serve_authorized`]).

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode, header};
use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::derivatives::Derivatives;
use crate::filename::{self, content_disposition};
use crate::files::{DerivativeRecord, FileRecord, Visibility};
use crate::key::StorageKey;
use crate::signing::{Signature, UrlSigner};
use crate::sniff;
use crate::storage::{ByteRange, Storage};
use crate::upload::MediaService;

/// The signing purpose of private file URLs.
pub const PURPOSE: &str = "file";

/// The CSP on every file response: nothing loads, scripts never run, and a document
/// opened directly is sandboxed into an opaque origin.
pub const FILE_CSP: &str = "default-src 'none'; sandbox";

/// Response caching for public files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServeOptions {
    /// `max-age` for public files, seconds: how long a browser or shared cache may answer
    /// without asking again. After it, a cache revalidates (`must-revalidate`, with the
    /// file's `ETag`: a cheap `304` while the file exists, and the deletion or erasure takes
    /// effect once it does not; thirty-third review Z3).
    pub public_max_age: u32,
}

/// The default [`ServeOptions::public_max_age`]: five minutes, after which a deleted or erased
/// public file is no longer answered from caches that obey `Cache-Control`.
pub const DEFAULT_PUBLIC_MAX_AGE: u32 = 300;

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            public_max_age: DEFAULT_PUBLIC_MAX_AGE,
        }
    }
}

/// The `Cache-Control` of a file response: never stored when private; otherwise cached for
/// `max_age` seconds and revalidated after.
fn cache_control(private: bool, max_age: u32) -> String {
    if private {
        "private, no-store".to_owned()
    } else {
        format!("public, max-age={max_age}, must-revalidate")
    }
}

/// What an answer tells of a file whose reader was checked by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Telling {
    /// Its name and when it was stored, as well.
    Everything,
    /// Its contents and type only: a neutral name, no time.
    Contents,
}

/// One thing to send.
#[derive(Debug)]
struct Target<'a> {
    storage: &'a dyn Storage,
    key: &'a StorageKey,
    mime: &'a str,
    size: u64,
    etag: String,
    last_modified: Option<DateTime<Utc>>,
    filename: String,
    private: bool,
}

/// Serves files and derivatives. Cheap to clone.
#[derive(Debug, Clone)]
pub struct FileServer {
    media: MediaService,
    signer: UrlSigner,
    options: ServeOptions,
}

impl FileServer {
    pub fn new(media: MediaService, signer: UrlSigner, options: ServeOptions) -> Self {
        Self {
            media,
            signer,
            options,
        }
    }

    fn resource(id: Uuid) -> String {
        format!("files/{id}")
    }

    /// A signed query string (`expires=…&sig=…`) granting access to a private file until
    /// `expires`, which may lie at most the signer's maximum lifetime ahead.
    pub fn signed_query(&self, file: &FileRecord, expires: DateTime<Utc>) -> Result<String> {
        Ok(self
            .signer
            .sign_at(
                PURPOSE,
                &Self::resource(file.id),
                Some(expires),
                self.media.files().clock().now(),
            )?
            .query())
    }

    /// Serve file `id` to anyone: public files always, private files only with a valid,
    /// expiring signature in `query`.
    pub async fn serve(
        &self,
        id: Uuid,
        method: &Method,
        headers: &HeaderMap,
        query: Option<&str>,
    ) -> Result<Response<Body>> {
        let record = self.media.files().get(id).await?;
        if record.visibility == Visibility::Private {
            let signature = Signature::from_query(query.unwrap_or_default())?;
            if signature.expires.is_none() {
                return Err(Error::access_denied("invalid or expired signature"));
            }
            let now = self.media.files().clock().now();
            self.signer
                .verify(PURPOSE, &Self::resource(id), &signature, now)?;
        }
        self.send_file(&record, Telling::Everything, method, headers)
            .await
    }

    /// Serve file `id` after the caller has checked the requester may see it.
    pub async fn serve_authorized(
        &self,
        id: Uuid,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Response<Body>> {
        self.serve_authorized_as(id, Telling::Everything, method, headers)
            .await
    }

    /// [`serve_authorized`](Self::serve_authorized), telling no more of the file than `telling`.
    pub async fn serve_authorized_as(
        &self,
        id: Uuid,
        telling: Telling,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Response<Body>> {
        let record = self.media.files().get(id).await?;
        self.send_file(&record, telling, method, headers).await
    }

    async fn send_file(
        &self,
        record: &FileRecord,
        telling: Telling,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Response<Body>> {
        let storage = self.media.storage_of(record)?;
        let target = Target {
            storage: storage.as_ref(),
            key: &record.storage_key,
            mime: &record.mime,
            size: record.size,
            etag: format!("\"{}\"", record.sha256),
            last_modified: (telling == Telling::Everything)
                .then(|| record.created_at.as_datetime()),
            filename: match telling {
                Telling::Everything => record.filename.clone(),
                Telling::Contents => filename::neutral(&record.mime),
            },
            private: record.visibility == Visibility::Private,
        };
        respond(&target, method, headers, &self.options).await
    }

    /// Serve a derivative for a signed derivative URL (see [`Derivatives::url`]).
    pub async fn serve_derivative(
        &self,
        derivatives: &Derivatives,
        rendition: &str,
        id: Uuid,
        method: &Method,
        headers: &HeaderMap,
        query: Option<&str>,
    ) -> Result<Response<Body>> {
        let signature = Signature::from_query(query.unwrap_or_default())?;
        let (file, derivative) = derivatives.resolve(rendition, id, &signature).await?;
        self.send_derivative(
            &file,
            &derivative,
            rendition,
            Telling::Everything,
            method,
            headers,
        )
        .await
    }

    /// Serve `file`'s derivative for `rendition` after the caller has checked the requester may
    /// see the file: no signature is asked for. Only a configured rendition is ever made.
    pub async fn serve_derivative_authorized(
        &self,
        derivatives: &Derivatives,
        rendition: &str,
        file: &FileRecord,
        telling: Telling,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Response<Body>> {
        let derivative = derivatives.generate(rendition, file).await?;
        self.send_derivative(file, &derivative, rendition, telling, method, headers)
            .await
    }

    async fn send_derivative(
        &self,
        file: &FileRecord,
        derivative: &DerivativeRecord,
        rendition: &str,
        telling: Telling,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<Response<Body>> {
        let storage = self.media.storages().get(&derivative.backend)?;
        // The derivative's own type, under the file's name.
        let filename = match telling {
            Telling::Contents => filename::neutral(&derivative.mime),
            Telling::Everything => {
                let named = file.filename.as_str();
                let stem = named.rsplit_once('.').map_or(named, |(stem, _)| stem);
                format!("{stem}.{}", filename::extension_of(&derivative.mime))
            }
        };
        let target = Target {
            storage: storage.as_ref(),
            key: &derivative.storage_key,
            mime: &derivative.mime,
            size: derivative.size,
            etag: format!("\"{}-{rendition}-{}\"", file.sha256, derivative.size),
            last_modified: (telling == Telling::Everything)
                .then(|| derivative.created_at.as_datetime()),
            filename,
            private: file.visibility == Visibility::Private,
        };
        respond(&target, method, headers, &self.options).await
    }
}

fn http_date(at: DateTime<Utc>) -> String {
    at.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

fn parse_http_date(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(value.trim())
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Whether an `If-None-Match` list matches `etag` (weak comparison, as RFC 9110 asks).
pub fn etag_matches(list: &str, etag: &str) -> bool {
    let bare = etag.trim_start_matches("W/");
    list.split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == bare)
}

/// What a `Range` header asks for.
#[derive(Debug, PartialEq, Eq)]
enum RangeRequest {
    /// No (usable) range: send everything.
    Full,
    Partial(ByteRange),
    Unsatisfiable,
}

/// Parse a single `bytes=` range against `size`. Several ranges, other units and
/// malformed headers are ignored (the full content is sent), as RFC 9110 allows.
fn parse_range(value: &str, size: u64) -> RangeRequest {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeRequest::Full;
    };
    if spec.contains(',') {
        return RangeRequest::Full;
    }
    let Some((start, end)) = spec.trim().split_once('-') else {
        return RangeRequest::Full;
    };
    let (start, end) = (start.trim(), end.trim());
    let parse = |text: &str| text.parse::<u64>().ok();
    let range = if start.is_empty() {
        // The last `end` bytes.
        let Some(suffix) = parse(end) else {
            return RangeRequest::Full;
        };
        if suffix == 0 || size == 0 {
            return RangeRequest::Unsatisfiable;
        }
        ByteRange {
            start: size.saturating_sub(suffix),
            end: size,
        }
    } else {
        let Some(first) = parse(start) else {
            return RangeRequest::Full;
        };
        let last = if end.is_empty() {
            size.saturating_sub(1)
        } else {
            match parse(end) {
                Some(last) if last >= first => last.min(size.saturating_sub(1)),
                _ => return RangeRequest::Full,
            }
        };
        if first >= size {
            return RangeRequest::Unsatisfiable;
        }
        ByteRange {
            start: first,
            end: last + 1,
        }
    };
    RangeRequest::Partial(range)
}

fn value(text: &str) -> Result<HeaderValue> {
    HeaderValue::from_str(text).map_err(|_| Error::internal("a response header is not valid"))
}

async fn respond(
    target: &Target<'_>,
    method: &Method,
    headers: &HeaderMap,
    options: &ServeOptions,
) -> Result<Response<Body>> {
    let mut response = Response::new(Body::empty());
    let out = response.headers_mut();
    // On every response, whatever its status.
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(FILE_CSP),
    );
    if method != Method::GET && method != Method::HEAD {
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        let out = response.headers_mut();
        out.insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Ok(response);
    }
    let inline = sniff::supported(target.mime).is_some_and(|t| t.inline);
    let out = response.headers_mut();
    out.insert(header::CONTENT_TYPE, value(target.mime)?);
    out.insert(
        header::CONTENT_DISPOSITION,
        value(&content_disposition(
            if inline { "inline" } else { "attachment" },
            &target.filename,
        ))?,
    );
    out.insert(header::ETAG, value(&target.etag)?);
    if let Some(at) = target.last_modified {
        out.insert(header::LAST_MODIFIED, value(&http_date(at))?);
    }
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    out.insert(
        header::CACHE_CONTROL,
        value(&cache_control(target.private, options.public_max_age))?,
    );

    let not_modified = match header_str(headers, header::IF_NONE_MATCH) {
        Some(list) => etag_matches(list, &target.etag),
        None => header_str(headers, header::IF_MODIFIED_SINCE)
            .and_then(parse_http_date)
            .zip(target.last_modified)
            .is_some_and(|(since, modified)| modified.timestamp() <= since.timestamp()),
    };
    if not_modified {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        return Ok(response);
    }

    let range_applies = match header_str(headers, header::IF_RANGE) {
        None => true,
        Some(condition) => {
            condition.trim() == target.etag
                || parse_http_date(condition)
                    .zip(target.last_modified)
                    .is_some_and(|(at, modified)| at.timestamp() == modified.timestamp())
        }
    };
    let range = match header_str(headers, header::RANGE) {
        Some(spec) if range_applies => parse_range(spec, target.size),
        _ => RangeRequest::Full,
    };
    let (status, range) = match range {
        RangeRequest::Full => (StatusCode::OK, None),
        RangeRequest::Partial(range) => (StatusCode::PARTIAL_CONTENT, Some(range)),
        RangeRequest::Unsatisfiable => {
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                value(&format!("bytes */{}", target.size))?,
            );
            return Ok(response);
        }
    };
    *response.status_mut() = status;
    let length = range.map_or(target.size, |range| range.len());
    let out = response.headers_mut();
    out.insert(header::CONTENT_LENGTH, value(&length.to_string())?);
    if let Some(range) = range {
        out.insert(
            header::CONTENT_RANGE,
            value(&format!(
                "bytes {}-{}/{}",
                range.start,
                range.end - 1,
                target.size
            ))?,
        );
    }
    if method == Method::GET {
        let reader = target.storage.get(target.key, range).await?;
        *response.body_mut() = Body::from_stream(ReaderStream::new(reader));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let partial = |start, end| RangeRequest::Partial(ByteRange { start, end });
        assert_eq!(parse_range("bytes=0-9", 100), partial(0, 10));
        assert_eq!(parse_range("bytes=90-", 100), partial(90, 100));
        assert_eq!(parse_range("bytes=-10", 100), partial(90, 100));
        assert_eq!(parse_range("bytes=-1000", 100), partial(0, 100));
        assert_eq!(parse_range("bytes=95-1000", 100), partial(95, 100));
        assert_eq!(parse_range(" bytes= 5 - 6 ", 100), partial(5, 7));
        assert_eq!(parse_range("bytes=100-", 100), RangeRequest::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 100), RangeRequest::Unsatisfiable);
        assert_eq!(parse_range("bytes=-5", 0), RangeRequest::Unsatisfiable);
        for ignored in [
            "items=0-1",
            "bytes=0-1,5-6",
            "bytes=5",
            "bytes=a-b",
            "bytes=9-1",
            "bytes=-x",
            "bytes=1-x",
        ] {
            assert_eq!(parse_range(ignored, 100), RangeRequest::Full, "{ignored}");
        }
    }

    #[test]
    fn conditional_helpers() {
        assert!(etag_matches("\"a\", \"b\"", "\"b\""));
        assert!(etag_matches("W/\"b\"", "\"b\""));
        assert!(etag_matches("*", "\"b\""));
        assert!(!etag_matches("\"c\"", "\"b\""));
        let at = DateTime::from_timestamp(1_700_000_000, 0).expect("valid");
        assert_eq!(parse_http_date(&http_date(at)), Some(at));
        assert_eq!(parse_http_date("yesterday"), None);
        assert_eq!(
            ServeOptions::default().public_max_age,
            DEFAULT_PUBLIC_MAX_AGE
        );
        assert_eq!(
            cache_control(false, 300),
            "public, max-age=300, must-revalidate"
        );
        assert_eq!(cache_control(true, 300), "private, no-store");
    }
}
