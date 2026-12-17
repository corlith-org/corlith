# corlith-media

Uploads, file storage, signed URLs, image normalisation and derivatives with bounded memory
and time. See `docs/ARCHITECTURE.md`, "Files and media".

## What the kernel must do

The kernel's `media` module (`crates/corlith-kernel/src/media.rs`) does it for uploads by
trusted roles; each point names where, and the test that shows it.

1. Set `UploadRequest::client` to `ClientKey::from_ip(peer)` for every upload (resolve
   the real peer behind a trusted proxy first); `ClientKey::Unknown` puts the upload with
   every other address-less anonymous upload.
   *Done:* the admin's upload route passes `corlith_kernel::client::request_client_ip`, and
   the same key takes the upload slot (`UploadSlots`); a forwarded header from a peer that is
   not a trusted proxy is ignored
   (`corlith-admin/tests/media.rs` `y5_upload_slots_are_keyed_on_the_resolved_client`).
2. Run every image job through `MediaService` (it uses the shared `ImageWork`); never call
   `image::normalize`/`derive` directly on a request path outside it.
   *Done:* uploads through `MediaService::upload`, renditions through `Derivatives::generate` (the
   `media.derive` job) and signed derivative requests.
3. Keep `ImageWorkLimits` defaults unless measured; whatever is configured, `ImageWork`
   restores the shape (no requester or class can take every slot).
   *Done:* `[media] image_work` defaults to `ImageWorkLimits::default()`.
4. Measure codec throughput on the production build and set
   `ImageLimits::throughput_percent` accordingly (the default, 100, is the test build's
   speed and over-estimates release builds); report `ImageWork::abandoned()` in health
   checks (non-zero means a job outran the cost model).
   *Partly:* `/healthz` reports abandoned jobs (`media: N image job(s) outran their
   deadline`); measuring throughput at start is an open item (`docs/ROADMAP.md`).
5. Derive the URL signing key from `app.secret_key`; apply `corlith_media::SCHEMA`;
   register `FileField::all()` and `hooks::register`; classify `file.scan` as a veto
   hook; schedule `FileStore::collect_garbage`.
   *Done, with one change:* `app.secret_key` is not used by Corlith (nothing is signed with a
   site-wide key), so the signing key is random, made once per site under the authority
   gate's lock and kept in the kernel's key/value store, never in configuration. Schema,
   field types, hooks, the `file.scan` veto classification (`corlith-kernel/tests/media.rs`
   `file_scan_is_a_veto_hook`) and the hourly `media.collect_garbage` schedule are in place.
6. Bind anonymous uploads to a session-scoped owner before exposing anonymous upload
   routes.
   *Not applicable yet:* there are no anonymous upload routes; uploading needs `media.upload`,
   which `anonymous` and `authenticated` can never hold (eighth review: no-go for anonymous
   and self-registered uploaders).

## Admission

`UploadSlots` (`src/admission.rs`) bounds uploads in progress per account, per client
address and site-wide, with slots reserved for uploaders the caller trusts (eighth review
Y5); `MediaSettings::build` keeps `per_client` below the signed-in class of `ImageWork`.
Take a slot before reading an upload's body and hold it until the upload is stored or
refused.
