//! The logic of Corlith's web API (`/api/v1/…`), without HTTP or storage.
//!
//! The kernel's `api` module (`corlith_kernel::api`) mounts the routes and runs every read
//! and write through the same services as the admin interface (entity access, the authority
//! gate, text formats, media, paths). This crate holds what can be decided without them:
//!
//! * [`operations`]: the table of operations — method, path, parameters, request and
//!   response shapes, possible errors. The kernel builds its router from this table, and
//!   [`openapi::document`] builds `GET /api/v1/openapi.json` from it, so a route cannot exist
//!   without being documented, nor be documented without existing.
//! * [`error`]: the error envelope `{"error": {"code", "message", "fields"?}}` with stable
//!   [`Code`]s, and the mapping from [`corlith_core::Error`].
//! * [`body`]: strict JSON request bodies (size checked by the caller, nesting depth bounded
//!   before parsing, unknown members refused).
//! * [`query`]: list parameters (`limit`, `cursor`, `order`, `select`, `expand`,
//!   `where.<field>.<op>`, and [`LANGUAGE_PARAM`] on every operation), bounded and typed
//!   against the content type's fields, turned into an [`corlith_entity::EntityQuery`];
//!   [`cursor`]: opaque page cursors bound to the query (its language included).
//! * [`shape`]: what items, content types, revisions, users and tokens look like.
//! * [`token`]: API token text, its keyed digest and the narrowing of a token's owner to the
//!   token's scope ([`token::effective_principal`]).
//! * [`limits`]: per-key token buckets; [`cors`]: the origin allow-list; [`etag`]: entity
//!   tags of item revisions.

pub mod body;
pub mod cors;
pub mod cursor;
pub mod error;
pub mod etag;
pub mod input;
pub mod limits;
pub mod openapi;
pub mod operations;
pub mod query;
pub mod shape;
pub mod token;

pub use crate::error::{ApiError, Code};
pub use crate::operations::{OPERATIONS, Operation, OperationId};

/// The path every route of the API lives under.
pub const PREFIX: &str = "/api";
/// The current version's base path.
pub const BASE: &str = "/api/v1";
/// The version named in the OpenAPI document.
pub const VERSION: &str = "1.0.0";
/// The query parameter every operation takes to choose the request's language (a configured,
/// enabled language's code). The kernel resolves it, with `Accept-Language`, before the
/// operation runs and hands every operation exactly one `language` pair holding the language
/// it resolved, so each list cursor is bound to the language it was made in.
pub const LANGUAGE_PARAM: &str = "language";
