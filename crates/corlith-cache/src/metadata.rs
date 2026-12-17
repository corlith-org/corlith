//! Cache metadata for rendered output, and how it bubbles up as fragments compose.
//!
//! Every fragment of a page carries a [`CacheMetadata`]: the [`Tag`]s of the data it was
//! built from, the [`Context`]s it varies by (user, session, query string, a request
//! header…) and its [`MaxAge`]. Composing fragments [`merge`](CacheMetadata::merge)s
//! their metadata: tags and contexts are united and the shortest max-age wins, so an
//! uncacheable fragment (max-age zero) poisons the whole page.
//!
//! The metadata then decides everything downstream:
//!
//! * [`CacheMetadata::cache_key`] derives the storage key from a base key plus the
//!   *value* of every context for the current request. A context it cannot resolve makes
//!   the output uncacheable (fail closed), so a fragment that varies by user is stored
//!   under that user's key and never found by anyone else.
//! * [`CacheMetadata::http_policy`] turns it into `Cache-Control` and `Vary`: output that
//!   varies by any context whose [`Source`] is not the URL or an `Accept*` header is
//!   `private` — so a principal (user, permissions, session, cookie, `Authorization` or any
//!   other header) never reaches a shared cache, and neither does a language or theme
//!   whose source was not declared; `Vary` names every header output varies by;
//!   uncacheable output is `no-store`.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::tag::Tag;

/// How long output may be reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaxAge {
    /// Until a tag is invalidated.
    Permanent,
    /// At most this many seconds; `Seconds(0)` means "never reuse" (uncacheable).
    Seconds(u32),
}

impl MaxAge {
    pub const UNCACHEABLE: Self = Self::Seconds(0);

    /// The shorter of two max-ages.
    pub fn min(self, other: Self) -> Self {
        match (self, other) {
            (Self::Permanent, other) | (other, Self::Permanent) => other,
            (Self::Seconds(a), Self::Seconds(b)) => Self::Seconds(a.min(b)),
        }
    }

    /// The time to live, `None` for permanent.
    pub fn ttl(self) -> Option<Duration> {
        match self {
            Self::Permanent => None,
            Self::Seconds(seconds) => Some(Duration::from_secs(u64::from(seconds))),
        }
    }
}

/// Something output can vary by. The value for the current request is supplied by a
/// [`ContextValues`] implementation at key-derivation time.
///
/// Every context has a [`Source`]: where its value comes from. The source decides
/// everything a shared cache needs to know: output varying only by the URL is public and
/// needs no `Vary`; by a listed `Accept*` header, public with `Vary` on that header; by
/// anything else (a cookie, the session, the principal, any other header, or a source
/// nobody declared), private. The language and the theme can come from anywhere, so they
/// are declared with their source — `language@url`, `language@header:accept-language`,
/// `theme@cookie:theme`, `theme@session` — and a bare `language` or `theme` (source not
/// declared) is private.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Context(String);

/// Where a context's value comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// The URL (path, query, or a value the router derived from it): a shared cache keys on
    /// it already.
    Url,
    /// A request header (lower case).
    Header(String),
    /// A cookie.
    Cookie(String),
    /// The session.
    Session,
    /// The signed-in principal (user, roles, permissions).
    Principal,
    /// Not declared (a bare `language` or `theme`): treated as private.
    Undeclared,
}

impl Source {
    /// Headers whose values say nothing about who is asking.
    const PUBLIC_HEADERS: [&'static str; 3] = ["accept", "accept-encoding", "accept-language"];

    /// `url`, `session`, `header:<name>` or `cookie:<name>`, as written after `@`.
    fn parse(text: &str) -> Option<Self> {
        match text {
            "url" => Some(Self::Url),
            "session" => Some(Self::Session),
            _ => {
                if let Some(name) = text.strip_prefix("header:") {
                    valid_name(name).then(|| Self::Header(name.to_owned()))
                } else if let Some(name) = text.strip_prefix("cookie:") {
                    valid_name(name).then(|| Self::Cookie(name.to_owned()))
                } else {
                    None
                }
            }
        }
    }

    /// Output varying by a value from here may sit in a shared cache.
    pub fn is_public_safe(&self) -> bool {
        match self {
            Self::Url => true,
            Self::Header(name) => Self::PUBLIC_HEADERS.contains(&name.as_str()),
            _ => false,
        }
    }

    /// The request header a shared cache must vary on: the header itself, nothing for the
    /// URL, and `cookie` for everything else (which the response marks private anyway).
    pub fn vary_header(&self) -> Option<&str> {
        match self {
            Self::Url => None,
            Self::Header(name) => Some(name),
            _ => Some("cookie"),
        }
    }
}

/// Header and cookie names in contexts: lower-case letters, digits, `-` and `_`.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl Context {
    /// The signed-in principal (its id; anonymous visitors share one value).
    pub const USER: &'static str = "user";
    /// The principal's effective permission set (e.g. a hash of it).
    pub const USER_PERMISSIONS: &'static str = "user.permissions";
    /// The principal's roles.
    pub const USER_ROLES: &'static str = "user.roles";
    /// The session.
    pub const SESSION: &'static str = "session";
    /// The full URL.
    pub const URL: &'static str = "url";
    /// The URL path.
    pub const URL_PATH: &'static str = "url.path";
    /// The query string.
    pub const URL_QUERY: &'static str = "url.query";
    /// The interface language, source not declared (private): prefer `language@<source>`.
    pub const LANGUAGE: &'static str = "language";
    /// The active theme, source not declared (private): prefer `theme@<source>`.
    pub const THEME: &'static str = "theme";

    /// One of the fixed contexts above, `header:<name>` (a request header, lower case),
    /// `cookie:<name>`, or `language@<source>` / `theme@<source>` with a source of `url`,
    /// `session`, `header:<name>` or `cookie:<name>`.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if Self::source_of(&value).is_some() {
            Ok(Self(value))
        } else {
            Err(Error::invalid(
                "context",
                format!("`{value}` is not a known cache context"),
            ))
        }
    }

    pub fn user() -> Self {
        Self(Self::USER.to_owned())
    }

    pub fn user_permissions() -> Self {
        Self(Self::USER_PERMISSIONS.to_owned())
    }

    pub fn session() -> Self {
        Self(Self::SESSION.to_owned())
    }

    pub fn url_query() -> Self {
        Self(Self::URL_QUERY.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The source of a context written as `text`, or `None` if it is not one.
    fn source_of(text: &str) -> Option<Source> {
        match text {
            Self::USER | Self::USER_PERMISSIONS | Self::USER_ROLES => Some(Source::Principal),
            Self::SESSION => Some(Source::Session),
            Self::URL | Self::URL_PATH | Self::URL_QUERY => Some(Source::Url),
            Self::LANGUAGE | Self::THEME => Some(Source::Undeclared),
            _ => {
                if let Some((base, source)) = text.split_once('@') {
                    return [Self::LANGUAGE, Self::THEME]
                        .contains(&base)
                        .then(|| Source::parse(source))
                        .flatten();
                }
                if let Some(name) = text.strip_prefix("header:") {
                    valid_name(name).then(|| Source::Header(name.to_owned()))
                } else if let Some(name) = text.strip_prefix("cookie:") {
                    valid_name(name).then(|| Source::Cookie(name.to_owned()))
                } else {
                    None
                }
            }
        }
    }

    /// Where this context's value comes from.
    pub fn source(&self) -> Source {
        Self::source_of(&self.0).unwrap_or(Source::Undeclared)
    }

    /// Whether output varying by this may be held by a shared cache: only when its value
    /// comes from the URL or from `Accept`, `Accept-Encoding` or `Accept-Language`. Anything
    /// that may vary by credentials, session, user or permissions — `user*`, `session`, every
    /// cookie, `header:authorization` and any other header — and anything whose source is
    /// not declared is not.
    pub fn is_public_safe(&self) -> bool {
        self.source().is_public_safe()
    }

    /// Whether output varying by this may differ between principals, so that no shared
    /// cache may hold it (the complement of [`is_public_safe`](Self::is_public_safe)).
    pub fn is_private(&self) -> bool {
        !self.is_public_safe()
    }

    /// The request header a shared cache must vary on for this context, if any (see
    /// [`Source::vary_header`]).
    pub fn vary_header(&self) -> Option<String> {
        self.source().vary_header().map(str::to_owned)
    }
}

impl fmt::Display for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for Context {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        Self::new(value)
    }
}

impl From<Context> for String {
    fn from(context: Context) -> Self {
        context.0
    }
}

/// Resolves contexts to their values for the current request. Return `None` for a
/// context you cannot answer: the output then is not cached at all.
pub trait ContextValues: Sync {
    fn value(&self, context: &Context) -> Option<String>;
}

/// No context has a value: anything varying by a context is not cached.
impl ContextValues for () {
    fn value(&self, _context: &Context) -> Option<String> {
        None
    }
}

/// [`ContextValues`] from a fixed list of `(context, value)`, mainly for tests and simple
/// callers.
impl<const N: usize> ContextValues for [(&str, &str); N] {
    fn value(&self, context: &Context) -> Option<String> {
        self.iter()
            .find(|(name, _)| *name == context.as_str())
            .map(|(_, value)| (*value).to_owned())
    }
}

/// Cacheability of one piece of output. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheMetadata {
    pub tags: BTreeSet<Tag>,
    pub contexts: BTreeSet<Context>,
    pub max_age: MaxAge,
}

impl Default for CacheMetadata {
    fn default() -> Self {
        Self::new()
    }
}

/// `Cache-Control` and `Vary` for a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCachePolicy {
    pub cache_control: String,
    /// Header names, lower case, sorted, without duplicates.
    pub vary: Vec<String>,
}

impl CacheMetadata {
    /// Cacheable forever, varying by nothing, tagged with nothing.
    pub fn new() -> Self {
        Self {
            tags: BTreeSet::new(),
            contexts: BTreeSet::new(),
            max_age: MaxAge::Permanent,
        }
    }

    /// Never cacheable; merged into anything, makes it uncacheable too.
    pub fn uncacheable() -> Self {
        Self {
            max_age: MaxAge::UNCACHEABLE,
            ..Self::new()
        }
    }

    pub fn with_tag(mut self, tag: Tag) -> Self {
        self.tags.insert(tag);
        self
    }

    pub fn with_tags(mut self, tags: impl IntoIterator<Item = Tag>) -> Self {
        self.tags.extend(tags);
        self
    }

    pub fn with_context(mut self, context: Context) -> Self {
        self.contexts.insert(context);
        self
    }

    pub fn with_max_age(mut self, max_age: MaxAge) -> Self {
        self.max_age = self.max_age.min(max_age);
        self
    }

    /// Fold a child fragment's metadata into this one: union of tags and contexts, the
    /// shorter max-age.
    pub fn merge(&mut self, other: &Self) {
        self.tags.extend(other.tags.iter().cloned());
        self.contexts.extend(other.contexts.iter().cloned());
        self.max_age = self.max_age.min(other.max_age);
    }

    /// [`merge`](Self::merge), by value.
    pub fn merged(mut self, other: &Self) -> Self {
        self.merge(other);
        self
    }

    pub fn is_cacheable(&self) -> bool {
        self.max_age != MaxAge::UNCACHEABLE
    }

    /// Whether the output differs between principals.
    pub fn is_private(&self) -> bool {
        self.contexts.iter().any(Context::is_private)
    }

    /// The storage key for this output: `base` plus the value of every context, hashed.
    /// `None` (do not cache) when the output is uncacheable or a context has no value.
    pub fn cache_key(&self, base: &str, values: &dyn ContextValues) -> Option<String> {
        if !self.is_cacheable() {
            return None;
        }
        variation_key(base, &self.contexts, values)
    }

    /// `Cache-Control` and `Vary` for a response carrying this output. `max_age_cap` bounds
    /// permanent and long max-ages for HTTP caches, which cannot be told about
    /// invalidations.
    pub fn http_policy(&self, max_age_cap: u32) -> HttpCachePolicy {
        let mut vary: Vec<String> = self
            .contexts
            .iter()
            .filter_map(Context::vary_header)
            .collect();
        vary.sort();
        vary.dedup();
        let seconds = match self.max_age {
            MaxAge::Permanent => max_age_cap,
            MaxAge::Seconds(seconds) => seconds.min(max_age_cap),
        };
        let cache_control = if seconds == 0 {
            "no-store".to_owned()
        } else if self.is_private() {
            format!("private, max-age={seconds}")
        } else {
            format!("public, max-age={seconds}")
        };
        HttpCachePolicy {
            cache_control,
            vary,
        }
    }

    /// The tags as one space-separated header value (for a reverse proxy that purges by
    /// tag).
    pub fn tag_header(&self) -> String {
        self.tags
            .iter()
            .map(Tag::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// `base` plus the values of `contexts`, hashed into a fixed-length key; `None` when a
/// context cannot be resolved.
pub(crate) fn variation_key(
    base: &str,
    contexts: &BTreeSet<Context>,
    values: &dyn ContextValues,
) -> Option<String> {
    let mut hash = Sha256::new();
    length_prefixed(&mut hash, base.as_bytes());
    for context in contexts {
        let value = values.value(context)?;
        length_prefixed(&mut hash, context.as_str().as_bytes());
        length_prefixed(&mut hash, value.as_bytes());
    }
    Some(format!("v1:{}", hex::encode(hash.finalize())))
}

/// Length-prefix every part so no two different part lists hash the same.
fn length_prefixed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str) -> Tag {
        Tag::new(name).expect("valid tag")
    }

    #[test]
    fn max_age_takes_the_minimum() {
        assert_eq!(MaxAge::Permanent.min(MaxAge::Permanent), MaxAge::Permanent);
        assert_eq!(
            MaxAge::Permanent.min(MaxAge::Seconds(5)),
            MaxAge::Seconds(5)
        );
        assert_eq!(
            MaxAge::Seconds(9).min(MaxAge::Seconds(5)),
            MaxAge::Seconds(5)
        );
        assert_eq!(MaxAge::Permanent.ttl(), None);
        assert_eq!(MaxAge::Seconds(3).ttl(), Some(Duration::from_secs(3)));
    }

    #[test]
    fn contexts_are_validated_and_classified() {
        for good in [
            "user",
            "url.query",
            "header:accept-language",
            "cookie:theme_x",
        ] {
            assert!(Context::new(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "users",
            "header:",
            "header:Accept",
            "cookie:a b",
            "header:x;y",
        ] {
            assert!(Context::new(bad).is_err(), "{bad}");
        }
        let long = format!("header:{}", "a".repeat(65));
        assert!(Context::new(long).is_err());
        assert!(Context::user().is_private());
        assert!(Context::user_permissions().is_private());
        assert!(Context::session().is_private());
        assert!(Context::new("cookie:x").expect("valid").is_private());
        assert!(!Context::url_query().is_private());
        assert_eq!(Context::user().vary_header(), Some("cookie".to_owned()));
        assert_eq!(
            Context::new("header:accept-language")
                .expect("valid")
                .vary_header(),
            Some("accept-language".to_owned())
        );
        assert_eq!(Context::url_query().vary_header(), None);
        assert_eq!(Context::user().to_string(), "user");
        let json = serde_json::to_string(&Context::session()).expect("serializes");
        assert_eq!(json, "\"session\"");
        assert!(serde_json::from_str::<Context>("\"nope\"").is_err());
    }

    #[test]
    fn merging_unites_tags_and_contexts_and_keeps_the_shortest_max_age() {
        let a = CacheMetadata::new()
            .with_tag(tag("a"))
            .with_context(Context::url_query())
            .with_max_age(MaxAge::Seconds(60));
        let b = CacheMetadata::default()
            .with_tags([tag("b"), tag("a")])
            .with_context(Context::user())
            .with_max_age(MaxAge::Seconds(30));
        let merged = a.clone().merged(&b);
        assert_eq!(merged.tags.len(), 2);
        assert_eq!(merged.contexts.len(), 2);
        assert_eq!(merged.max_age, MaxAge::Seconds(30));
        assert!(merged.is_private());
        assert!(!a.is_private());
        assert_eq!(merged.tag_header(), "a b");
        // Merging is commutative.
        assert_eq!(merged, b.merged(&a));
    }

    #[test]
    fn an_uncacheable_fragment_poisons_the_page() {
        let page = CacheMetadata::new()
            .with_tag(tag("page"))
            .merged(&CacheMetadata::uncacheable())
            .merged(&CacheMetadata::new().with_max_age(MaxAge::Seconds(600)));
        assert!(!page.is_cacheable());
        assert_eq!(page.cache_key("/", &()), None);
        assert_eq!(page.http_policy(3600).cache_control, "no-store");
    }

    #[test]
    fn keys_vary_by_every_context_value_and_fail_closed() {
        let meta = CacheMetadata::new().with_context(Context::user());
        let alice = meta.cache_key("/front", &[("user", "alice")]);
        let bob = meta.cache_key("/front", &[("user", "bob")]);
        assert!(alice.is_some());
        assert_ne!(alice, bob);
        // A context nobody can answer: not cached at all.
        assert_eq!(meta.cache_key("/front", &()), None);
        // Without contexts, the key depends on the base only.
        let public = CacheMetadata::new();
        assert_eq!(
            public.cache_key("/a", &[("user", "alice")]),
            public.cache_key("/a", &[("user", "bob")])
        );
        assert_ne!(public.cache_key("/a", &()), public.cache_key("/b", &()));
        // Length prefixes: moving bytes between base and value changes the key.
        let q = CacheMetadata::new().with_context(Context::url_query());
        assert_ne!(
            q.cache_key("ab", &[("url.query", "c")]),
            q.cache_key("a", &[("url.query", "bc")])
        );
    }

    #[test]
    fn http_policy_is_private_for_principal_varying_output() {
        let public = CacheMetadata::new()
            .with_context(Context::new("header:accept-language").expect("valid"));
        let policy = public.http_policy(300);
        assert_eq!(policy.cache_control, "public, max-age=300");
        assert_eq!(policy.vary, ["accept-language"]);
        let private = public
            .clone()
            .with_context(Context::user())
            .with_context(Context::session())
            .with_max_age(MaxAge::Seconds(60));
        let policy = private.http_policy(300);
        assert_eq!(policy.cache_control, "private, max-age=60");
        assert_eq!(policy.vary, ["accept-language", "cookie"]);
        assert_eq!(
            CacheMetadata::new().http_policy(0).cache_control,
            "no-store"
        );
    }
}
