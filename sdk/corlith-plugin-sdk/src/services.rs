//! What plugins and the host exchange about mail, jobs, media, page metadata, visits and
//! accounts: the types, and what each may contain.
//!
//! Like [`crate::ui`] and [`crate::records`] this file is compiled into both the guest SDK
//! and the host, so it may only depend on `serde`, `serde_json` and `std`. The host checks
//! every value a guest sends with the `check` method defined here; the SDK's mock host runs
//! the same checks, so a plugin's own tests fail where the host would refuse.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::MemoryContent;
use crate::outside::MemoryOutside;
use crate::records::{MemoryRecords, is_name, is_time, parse_date};
use crate::ui::{check_link, check_site_path};
use crate::visitors::MemoryVisitors;

/// Why a host service refused: one of the interface's error codes, and a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub code: &'static str,
    pub message: String,
}

impl ServiceError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new("conflict", message)
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new("too_large", message)
    }

    /// A quota is used up.
    pub fn limit(message: impl Into<String>) -> Self {
        Self::new("limit", message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new("capability_denied", message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new("unavailable", message)
    }
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ServiceError {}

type Checked<T = ()> = Result<T, ServiceError>;

/// Longest single-line text (a subject, a title, a name).
pub const MAX_LINE_BYTES: usize = 300;
/// Longest text of one block, description or summary.
pub const MAX_BLOCK_BYTES: usize = 10_000;
/// Longest e-mail address.
pub const MAX_ADDRESS_BYTES: usize = 254;
/// Most blocks of one message, and its largest size, serialized.
pub const MAX_MAIL_BLOCKS: usize = 200;
pub const MAX_MAIL_BYTES: usize = 128 * 1024;
/// Largest job payload, longest delay (90 days) and most attempts.
pub const MAX_JOB_BYTES: usize = 64 * 1024;
pub const MAX_JOB_DELAY_SECS: u64 = 90 * 24 * 60 * 60;
pub const MAX_JOB_ATTEMPTS: u32 = 10;
/// Longest unique key of a job or message, and longest id accepted from a guest.
pub const MAX_KEY_BYTES: usize = 200;
/// Largest file saved through `media-save`.
pub const MAX_MEDIA_BYTES: usize = 8 * 1024 * 1024;
/// Most media items one query returns.
pub const MAX_MEDIA_LIMIT: u32 = 100;
/// Most redirects of one item, structured data objects of one page, their size together,
/// and entries of one feed or calendar.
pub const MAX_REDIRECTS: usize = 20;
pub const MAX_JSON_LD: usize = 8;
pub const MAX_JSON_LD_BYTES: usize = 32 * 1024;
pub const MAX_ENTRIES: usize = 500;

/// Characters that could break a line, hide text or reverse its reading order.
fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
        || matches!(c, '\u{2028}' | '\u{2029}')
}

/// One line of text: non-empty when `required`, bounded, without control characters.
pub fn check_line(what: &str, text: &str, required: bool) -> Checked {
    if required && text.trim().is_empty() {
        return Err(ServiceError::invalid(format!("{what} is required")));
    }
    if text.len() > MAX_LINE_BYTES {
        return Err(ServiceError::too_large(format!(
            "{what} is at most {MAX_LINE_BYTES} bytes"
        )));
    }
    if text.chars().any(is_unsafe_char) {
        return Err(ServiceError::invalid(format!(
            "{what} contains control characters"
        )));
    }
    Ok(())
}

pub(crate) fn check_block(what: &str, text: &str) -> Checked {
    if text.len() > MAX_BLOCK_BYTES {
        return Err(ServiceError::too_large(format!(
            "{what} is at most {MAX_BLOCK_BYTES} bytes"
        )));
    }
    if text.chars().any(|c| c != '\n' && is_unsafe_char(c)) {
        return Err(ServiceError::invalid(format!(
            "{what} contains control characters"
        )));
    }
    Ok(())
}

/// A key or id a guest names: non-empty, bounded, free of control characters.
pub fn check_key(what: &str, key: &str) -> Checked {
    if key.is_empty() || key.chars().any(is_unsafe_char) {
        return Err(ServiceError::invalid(format!(
            "{what} must be non-empty and free of control characters"
        )));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(ServiceError::too_large(format!(
            "{what} is at most {MAX_KEY_BYTES} bytes"
        )));
    }
    Ok(())
}

fn link(what: &str, href: &str) -> Checked {
    check_link(href).map_err(|why| ServiceError::invalid(format!("{what}: {why}")))
}

fn site_path(what: &str, path: &str) -> Checked {
    check_site_path(path).map_err(|why| ServiceError::invalid(format!("{what}: {why}")))
}

/// One bare address (`name@example.com`): never a list, a display name or a header.
pub fn check_address(address: &str) -> Checked {
    let ok = address.len() <= MAX_ADDRESS_BYTES
        && address.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && local.len() <= 64
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && local
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c))
                && domain.contains('.')
                && domain.split('.').all(|label| {
                    !label.is_empty()
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.chars().all(|c| c.is_alphanumeric() || c == '-')
                })
        });
    if ok {
        Ok(())
    } else {
        Err(ServiceError::invalid("not one e-mail address"))
    }
}

// ---------------------------------------------------------------------------------------
// Mail

/// One message to one person (`mail:send`). The host sends it from the site's own address,
/// as text and as HTML it renders from `body` itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub body: Vec<MailBlock>,
    /// Sent to many people (a newsletter): needs `unsubscribe`.
    #[serde(default)]
    pub bulk: bool,
    /// One of the plugin's own public `POST` routes (relative to its mount), which stops
    /// these messages for the person. The host announces it as `List-Unsubscribe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsubscribe: Option<String>,
    /// A message with the key of an earlier one is not sent again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// One block of a [`Mail`]. Links are `https://` or paths on this site; images are paths on
/// this site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MailBlock {
    Heading { text: String },
    Text { text: String },
    Link { text: String, href: String },
    Button { text: String, href: String },
    Image { src: String, alt: String },
}

impl Mail {
    pub fn new(to: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            subject: subject.into(),
            ..Self::default()
        }
    }

    pub fn heading(mut self, text: impl Into<String>) -> Self {
        self.body.push(MailBlock::Heading { text: text.into() });
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.body.push(MailBlock::Text { text: text.into() });
        self
    }

    pub fn button(mut self, text: impl Into<String>, href: impl Into<String>) -> Self {
        self.body.push(MailBlock::Button {
            text: text.into(),
            href: href.into(),
        });
        self
    }

    /// Mark the message as one of many, naming the route that stops them.
    pub fn bulk(mut self, unsubscribe: impl Into<String>) -> Self {
        self.bulk = true;
        self.unsubscribe = Some(unsubscribe.into());
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn check(&self) -> Checked {
        check_address(&self.to)?;
        check_line("the subject", &self.subject, true)?;
        if self.body.is_empty() {
            return Err(ServiceError::invalid("the message is empty"));
        }
        if self.body.len() > MAX_MAIL_BLOCKS {
            return Err(ServiceError::too_large(format!(
                "a message has at most {MAX_MAIL_BLOCKS} blocks"
            )));
        }
        let mut size = 0;
        for block in &self.body {
            let (text, target) = match block {
                MailBlock::Heading { text } => {
                    check_line("a heading", text, true)?;
                    (text, "")
                }
                MailBlock::Text { text } => (text, ""),
                MailBlock::Link { text, href } | MailBlock::Button { text, href } => {
                    check_line("a link's text", text, true)?;
                    link("a link", href)?;
                    (text, href.as_str())
                }
                MailBlock::Image { src, alt } => {
                    check_line("an image's description", alt, false)?;
                    site_path("an image", src)?;
                    (alt, src.as_str())
                }
            };
            check_block("a block", text)?;
            size += text.len() + target.len();
        }
        if size > MAX_MAIL_BYTES {
            return Err(ServiceError::too_large(format!(
                "a message is at most {MAX_MAIL_BYTES} bytes"
            )));
        }
        if self.bulk && self.unsubscribe.is_none() {
            return Err(ServiceError::invalid(
                "a bulk message must name the route that unsubscribes",
            ));
        }
        if let Some(key) = &self.key {
            check_key("the message key", key)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Jobs

/// How a job is queued (`jobs`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobOptions {
    /// While a job with this key waits, enqueuing another keeps the first and returns its id;
    /// `job-cancel` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Not before this many seconds from now (at most [`MAX_JOB_DELAY_SECS`]).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay_secs: u64,
    /// How often it is tried before it is given up: 1 to [`MAX_JOB_ATTEMPTS`]; the site's
    /// default when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Whether a job may be queued.
pub fn check_job(name: &str, payload: &Value, options: &JobOptions) -> Checked {
    if !is_name(name) {
        return Err(ServiceError::invalid(
            "a job name is a lowercase letter, then lowercase letters, digits or `_`",
        ));
    }
    if payload.to_string().len() > MAX_JOB_BYTES {
        return Err(ServiceError::too_large(format!(
            "a job payload is at most {MAX_JOB_BYTES} bytes"
        )));
    }
    if let Some(key) = &options.key {
        check_key("the job key", key)?;
    }
    if options.delay_secs > MAX_JOB_DELAY_SECS {
        return Err(ServiceError::invalid(format!(
            "a job waits at most {MAX_JOB_DELAY_SECS} seconds"
        )));
    }
    if let Some(attempts) = options.max_attempts
        && !(1..=MAX_JOB_ATTEMPTS).contains(&attempts)
    {
        return Err(ServiceError::invalid(format!(
            "a job is tried 1 to {MAX_JOB_ATTEMPTS} times"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Media

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    Document,
}

/// One item of the media library, as the host describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    pub mime: String,
    pub bytes: u64,
    #[serde(default)]
    pub alt: String,
    /// Images only.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Its address on this site; `None` for a private file.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaQuery {
    /// Part of the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MediaKind>,
    /// 1 to [`MAX_MEDIA_LIMIT`]; 50 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl MediaQuery {
    pub fn check(&self) -> Checked {
        if let Some(search) = &self.search {
            check_line("the search", search, false)?;
        }
        if let Some(limit) = self.limit
            && !(1..=MAX_MEDIA_LIMIT).contains(&limit)
        {
            return Err(ServiceError::invalid(format!(
                "limit is 1 to {MAX_MEDIA_LIMIT}"
            )));
        }
        if let Some(cursor) = &self.cursor {
            check_key("the cursor", cursor)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPage {
    pub items: Vec<MediaItem>,
    #[serde(default)]
    pub next: Option<String>,
}

/// A file to add to the media library, which decides its type from the bytes and refuses
/// what the site does not allow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMedia {
    /// A file name, without a path.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
    /// Only reachable through the plugin's own routes.
    #[serde(default)]
    pub private: bool,
}

/// A file name: one line, no path, nothing a header or a shell would act on.
pub fn check_file_name(name: &str) -> Checked {
    check_line("the file name", name, true)?;
    if name.starts_with('.') || name.contains(['/', '\\', '"', ';', '%', ':']) {
        return Err(ServiceError::invalid("the file name is not a plain name"));
    }
    Ok(())
}

impl NewMedia {
    /// The name and the description, for bytes the host already has.
    pub fn check_words(&self) -> Checked {
        check_file_name(&self.name)?;
        check_line("the description", &self.alt, false)
    }

    pub fn check(&self, bytes: &[u8]) -> Checked {
        self.check_words()?;
        if bytes.is_empty() {
            return Err(ServiceError::invalid("the file is empty"));
        }
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(ServiceError::too_large(format!(
                "a file is at most {MAX_MEDIA_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

/// What `media-update` may change; what is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

impl MediaPatch {
    pub fn check(&self) -> Checked {
        if let Some(name) = &self.name {
            check_file_name(name)?;
        }
        check_line(
            "the description",
            self.alt.as_deref().unwrap_or_default(),
            false,
        )
    }
}

// ---------------------------------------------------------------------------------------
// Content metadata

/// The search metadata of one content item (`content:meta`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    /// Its address on this site.
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub noindex: bool,
    /// Other paths that lead to the item.
    #[serde(default)]
    pub redirects: Vec<String>,
}

/// What `meta-set` changes; what is left out stays. An empty title or description goes back
/// to the site's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetaPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noindex: Option<bool>,
    /// The whole list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirects: Option<Vec<String>>,
}

/// An address content may take: a path on this site without a query or fragment.
fn check_address_path(what: &str, path: &str) -> Checked {
    site_path(what, path)?;
    if path.contains(['?', '#', '=', '&', '%']) || path.len() < 2 || path.ends_with('/') {
        return Err(ServiceError::invalid(format!("{what}: not a page address")));
    }
    Ok(())
}

impl MetaPatch {
    pub fn check(&self) -> Checked {
        if let Some(address) = &self.address {
            check_address_path("the address", address)?;
        }
        for (what, text) in [
            ("the title", &self.title),
            ("the description", &self.description),
        ] {
            check_line(what, text.as_deref().unwrap_or_default(), false)?;
        }
        let redirects = self.redirects.as_deref().unwrap_or_default();
        if redirects.len() > MAX_REDIRECTS {
            return Err(ServiceError::too_large(format!(
                "an item has at most {MAX_REDIRECTS} redirects"
            )));
        }
        redirects
            .iter()
            .try_for_each(|path| check_address_path("a redirect", path))
    }
}

// ---------------------------------------------------------------------------------------
// Accounts

/// `account-link` (`accounts:sign_in`): OpenID Connect, in two steps. The host keeps the
/// state and nonce, talks to the provider and checks the token; the plugin never sees one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum AccountLink {
    /// Start: the answer is where to send the visitor.
    Begin {
        /// `https://` host of the provider, without a path (`accounts.example.com`); the
        /// plugin must hold `redirect:<issuer>`.
        issuer: String,
        client_id: String,
        /// The plugin's own setting (`type = "secret"`) holding the client secret.
        secret_setting: String,
        /// One of the plugin's public `GET` routes, relative to its mount.
        callback: String,
        /// Where the visitor goes once signed in: a path on this site.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_to: Option<String>,
    },
    /// Finish, on the callback route, with the query values the provider sent.
    Finish { state: String, code: String },
}

impl AccountLink {
    pub fn check(&self) -> Checked {
        match self {
            Self::Begin {
                issuer,
                client_id,
                secret_setting,
                callback: _,
                return_to,
            } => {
                check_key("the issuer", issuer)?;
                check_key("the client id", client_id)?;
                check_key("the secret's setting", secret_setting)?;
                match return_to {
                    Some(path) => site_path("the return address", path),
                    None => Ok(()),
                }
            }
            Self::Finish { state, code } => {
                for value in [state, code] {
                    if value.is_empty()
                        || value.len() > 2_048
                        || !value.chars().all(|c| c.is_ascii_graphic())
                    {
                        return Err(ServiceError::invalid("not a sign-in answer"));
                    }
                }
                Ok(())
            }
        }
    }
}

/// The host's answer to an [`AccountLink`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum AccountLinked {
    /// Answer the request with this `location`.
    Redirect { location: String },
    /// The visitor is signed in as `account`.
    SignedIn {
        account: String,
        /// Whether the account was just made.
        created: bool,
        return_to: Option<String>,
    },
}

/// What `account-grant` takes (`until` is an [`is_time`] text: a role given by a plugin always
/// runs out unless it is given again) and `account-revoke` (no `until`).
pub fn check_grant(account: &str, role: &str, until: Option<&str>) -> Checked {
    check_key("the account", account)?;
    if !is_name(role) {
        return Err(ServiceError::invalid("not a role"));
    }
    match until {
        Some(until) if !is_time(until) => Err(ServiceError::invalid(
            "the end date is written `YYYY-MM-DDTHH:MM:SSZ`",
        )),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------
// Page metadata

/// Reply to `page.head` (`page:head`): metadata the host writes into the page itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Head {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A plugin can keep a page out of search results, never put one in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub noindex: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub nofollow: bool,
    /// A path on this site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canonical: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_graph: Option<OpenGraph>,
    /// Ownership tokens, by service.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub verification: BTreeMap<Verifier, String>,
    /// schema.org objects; the host serialises and escapes them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub json_ld: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub social_card: Option<SocialCard>,
    /// Further limits for search engines; like `noindex`, they only ever take away.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub robots: BTreeSet<RobotsRule>,
    /// The pages before and after this one in a series: paths on this site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// What a link to the page looks like where it is shared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SocialCard {
    /// A wide picture above the text, instead of a small one beside it.
    pub large: bool,
    /// A path on this site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The account of who wrote it: `@name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RobotsRule {
    NoArchive,
    NoSnippet,
    NoImageIndex,
    NoTranslate,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OpenGraph {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `og:type`, such as `article`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A path on this site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Services that prove site ownership with a `<meta>` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verifier {
    Google,
    Bing,
    Yandex,
    Baidu,
    Pinterest,
    Facebook,
}

impl Verifier {
    /// The `name` of the tag.
    pub fn meta_name(self) -> &'static str {
        match self {
            Self::Google => "google-site-verification",
            Self::Bing => "msvalidate.01",
            Self::Yandex => "yandex-verification",
            Self::Baidu => "baidu-site-verification",
            Self::Pinterest => "p:domain_verify",
            Self::Facebook => "facebook-domain-verification",
        }
    }
}

impl Head {
    pub fn check(&self) -> Checked {
        let graph = self.open_graph.clone().unwrap_or_default();
        for (what, text) in [
            ("the title", &self.title),
            ("the description", &self.description),
            ("the Open Graph title", &graph.title),
            ("the Open Graph description", &graph.description),
        ] {
            check_line(what, text.as_deref().unwrap_or_default(), false)?;
        }
        if let Some(canonical) = &self.canonical {
            site_path("the canonical address", canonical)?;
        }
        if let Some(image) = &graph.image {
            site_path("the Open Graph image", image)?;
        }
        let card = self.social_card.clone().unwrap_or_default();
        for path in [&card.image, &self.previous, &self.next]
            .into_iter()
            .flatten()
        {
            site_path("an address in the page's head", path)?;
        }
        let creator = card.creator.unwrap_or_else(|| "@a".to_owned());
        let named = creator.strip_prefix('@').is_some_and(|name| {
            (1..=30).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
        if !named {
            return Err(ServiceError::invalid("the creator is written `@name`"));
        }
        if let Some(kind) = &graph.kind
            && (kind.is_empty()
                || kind.len() > 40
                || !kind
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || matches!(c, '.' | '_')))
        {
            return Err(ServiceError::invalid("not an Open Graph type"));
        }
        for token in self.verification.values() {
            if token.is_empty()
                || token.len() > 200
                || !token
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | '.'))
            {
                return Err(ServiceError::invalid("not a verification token"));
            }
        }
        if self.json_ld.len() > MAX_JSON_LD {
            return Err(ServiceError::too_large(format!(
                "a page has at most {MAX_JSON_LD} structured data objects"
            )));
        }
        let mut size = 0;
        for object in &self.json_ld {
            let context = object.get("@context").and_then(Value::as_str);
            if !matches!(context, Some("https://schema.org" | "https://schema.org/")) {
                return Err(ServiceError::invalid(
                    "structured data is an object with `@context` `https://schema.org`",
                ));
            }
            size += object.to_string().len();
        }
        if size > MAX_JSON_LD_BYTES {
            return Err(ServiceError::too_large(format!(
                "structured data is at most {MAX_JSON_LD_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

/// `value` as the text of a `<script type="application/ld+json">`: no character that could
/// end the element, open a comment or end a line in a script survives unescaped.
pub fn json_ld_text(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Visits

/// Payload of `page.viewed` (`visits:read`): visits since the last delivery.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visits {
    pub visits: Vec<Visit>,
}

/// One page view. There is no address and no user agent in it, and none can be derived: the
/// salt of `visitor` is replaced every day and never stored with an address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    /// When, as [`is_time`] text.
    pub at: String,
    /// Without its query.
    pub path: String,
    /// Host name only; `None` for this site itself.
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub campaign: Campaign,
    pub device: Device,
    #[serde(default)]
    pub language: Option<String>,
    /// Two letters, when the proxy in front of the site tells it.
    #[serde(default)]
    pub country: Option<String>,
    /// The same all day for one visitor, and unrelated the next day.
    pub visitor: String,
    /// The item or term whose own page it was, if anybody may open it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<PageShows>,
}

/// An item or a term, as `items::get` takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageShows {
    /// `content` or `term`.
    #[serde(rename = "type")]
    pub entity_type: String,
    pub id: String,
    /// The content type, or the set of the term.
    #[serde(default)]
    pub subtype: String,
}

/// The `utm_…` parameters of the address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Campaign {
    pub source: Option<String>,
    pub medium: Option<String>,
    pub name: Option<String>,
    pub term: Option<String>,
    pub content: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    #[default]
    Desktop,
    Mobile,
    Tablet,
    Other,
}

// ---------------------------------------------------------------------------------------
// Typed replies

/// Content type of a reply the host turns into `text/calendar`: a [`Calendar`] as JSON.
pub const CALENDAR_REPLY: &str = "application/vnd.corlith.calendar+json";
/// Content type of a reply the host turns into `application/rss+xml`: a [`Feed`] as JSON.
pub const FEED_REPLY: &str = "application/vnd.corlith.feed+json";
/// Content type of a reply the host answers with a media library file: a [`FileReply`].
pub const FILE_REPLY: &str = "application/vnd.corlith.file+json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calendar {
    pub name: String,
    pub events: Vec<CalendarEvent>,
}

/// `starts` and `ends` are both [`is_time`] texts, or both dates (`YYYY-MM-DD`) for whole
/// days; `ends` is exclusive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarEvent {
    /// Stable and unique in the calendar.
    pub id: String,
    pub title: String,
    pub starts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub entries: Vec<FeedEntry>,
    /// What a podcast's feed says about the show as a whole, which podcast directories ask for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podcast: Option<Podcast>,
}

/// The show of a podcast, written into the feed's channel. Every part may be left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Podcast {
    /// The show's page, a path on this site. Left out: the site's own address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The cover, a path on this site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// As `en` or `pt-BR`. Left empty: the language of the request.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// Stands in the feed for everybody to read, robots included: give one only if whoever it
    /// names wants that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<PodcastOwner>,
    /// From [`PODCAST_CATEGORIES`], the first counts most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<PodcastCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<PodcastOrder>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub copyright: String,
}

/// Whom a directory asks about the show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PodcastOwner {
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PodcastCategory {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
}

/// In which order players put the episodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PodcastOrder {
    /// The newest first.
    Episodic,
    /// The first first, as a story told in parts.
    Serial,
}

/// Most categories of one show.
pub const MAX_PODCAST_CATEGORIES: usize = 3;

/// Apple Podcasts' categories with their sub-categories, as published with its revision of
/// August 2019 and unchanged in what was known in 2026.
pub const PODCAST_CATEGORIES: [(&str, &[&str]); 19] = [
    (
        "Arts",
        &[
            "Books",
            "Design",
            "Fashion & Beauty",
            "Food",
            "Performing Arts",
            "Visual Arts",
        ],
    ),
    (
        "Business",
        &[
            "Careers",
            "Entrepreneurship",
            "Investing",
            "Management",
            "Marketing",
            "Non-Profit",
        ],
    ),
    ("Comedy", &["Comedy Interviews", "Improv", "Stand-Up"]),
    (
        "Education",
        &["Courses", "How To", "Language Learning", "Self-Improvement"],
    ),
    ("Fiction", &["Comedy Fiction", "Drama", "Science Fiction"]),
    ("Government", &[]),
    ("History", &[]),
    (
        "Health & Fitness",
        &[
            "Alternative Health",
            "Fitness",
            "Medicine",
            "Mental Health",
            "Nutrition",
            "Sexuality",
        ],
    ),
    (
        "Kids & Family",
        &[
            "Education for Kids",
            "Parenting",
            "Pets & Animals",
            "Stories for Kids",
        ],
    ),
    (
        "Leisure",
        &[
            "Animation & Manga",
            "Automotive",
            "Aviation",
            "Crafts",
            "Games",
            "Hobbies",
            "Home & Garden",
            "Video Games",
        ],
    ),
    (
        "Music",
        &["Music Commentary", "Music History", "Music Interviews"],
    ),
    (
        "News",
        &[
            "Business News",
            "Daily News",
            "Entertainment News",
            "News Commentary",
            "Politics",
            "Sports News",
            "Tech News",
        ],
    ),
    (
        "Religion & Spirituality",
        &[
            "Buddhism",
            "Christianity",
            "Hinduism",
            "Islam",
            "Judaism",
            "Religion",
            "Spirituality",
        ],
    ),
    (
        "Science",
        &[
            "Astronomy",
            "Chemistry",
            "Earth Sciences",
            "Life Sciences",
            "Mathematics",
            "Natural Sciences",
            "Nature",
            "Physics",
            "Social Sciences",
        ],
    ),
    (
        "Society & Culture",
        &[
            "Documentary",
            "Personal Journals",
            "Philosophy",
            "Places & Travel",
            "Relationships",
        ],
    ),
    (
        "Sports",
        &[
            "Baseball",
            "Basketball",
            "Cricket",
            "Fantasy Sports",
            "Football",
            "Golf",
            "Hockey",
            "Rugby",
            "Running",
            "Soccer",
            "Swimming",
            "Tennis",
            "Volleyball",
            "Wilderness",
            "Wrestling",
        ],
    ),
    ("Technology", &[]),
    ("True Crime", &[]),
    (
        "TV & Film",
        &[
            "After Shows",
            "Film History",
            "Film Interviews",
            "Film Reviews",
            "TV Reviews",
        ],
    ),
];

impl Podcast {
    fn check(&self) -> Checked {
        if let Some(link) = &self.link {
            site_path("the show's page", link)?;
        }
        if let Some(image) = &self.image {
            site_path("the show's cover", image)?;
        }
        check_line("the show's author", &self.author, false)?;
        check_line("the show's copyright", &self.copyright, false)?;
        let tag = self.language.len() <= 35
            && self.language.split('-').all(|part| {
                (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        if !self.language.is_empty() && !tag {
            return Err(ServiceError::invalid(
                "the show's language is not a language",
            ));
        }
        if let Some(owner) = &self.owner {
            check_line("the owner's name", &owner.name, true)?;
            check_address(&owner.email)?;
        }
        if self.categories.len() > MAX_PODCAST_CATEGORIES {
            return Err(ServiceError::too_large(format!(
                "a show is in at most {MAX_PODCAST_CATEGORIES} categories"
            )));
        }
        for category in &self.categories {
            let known = PODCAST_CATEGORIES.iter().any(|(name, subs)| {
                *name == category.name
                    && category
                        .sub
                        .as_ref()
                        .is_none_or(|sub| subs.contains(&sub.as_str()))
            });
            if !known {
                return Err(ServiceError::invalid(
                    "a category is one of the podcast directories' own",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedEntry {
    pub id: String,
    pub title: String,
    pub href: String,
    /// [`is_time`] text.
    pub published: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// A sound or video file, for a podcast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enclosure: Option<Enclosure>,
}

/// The file of a podcast episode.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enclosure {
    /// A path on this site.
    pub src: String,
    pub bytes: u64,
    /// `audio/mpeg`.
    pub media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<u32>,
    /// A path on this site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
}

impl Enclosure {
    fn check(&self) -> Checked {
        site_path("an episode's file", &self.src)?;
        if let Some(artwork) = &self.artwork {
            site_path("an episode's picture", artwork)?;
        }
        let kind = self.media_type.split_once('/').is_some_and(|(kind, rest)| {
            matches!(kind, "audio" | "video")
                && (1..=60).contains(&rest.len())
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
        });
        if kind && self.bytes > 0 {
            Ok(())
        } else {
            Err(ServiceError::invalid(
                "an episode is a sound or video file with its size",
            ))
        }
    }
}

/// Answer with a file of the media library, private ones included (`media:read`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReply {
    pub media: String,
    /// The name it is saved under; its name in the library when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl FileReply {
    pub fn check(&self) -> Checked {
        check_key("the media id", &self.media)?;
        self.name.as_deref().map_or(Ok(()), check_file_name)
    }
}

fn check_ids<'a>(ids: impl ExactSizeIterator<Item = &'a String>) -> Checked {
    if ids.len() > MAX_ENTRIES {
        return Err(ServiceError::too_large(format!(
            "at most {MAX_ENTRIES} entries"
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        check_key("an entry's id", id)?;
        if !seen.insert(id) {
            return Err(ServiceError::invalid("two entries have the same id"));
        }
    }
    Ok(())
}

impl Calendar {
    pub fn check(&self) -> Checked {
        check_line("the calendar's name", &self.name, true)?;
        check_ids(self.events.iter().map(|event| &event.id))?;
        for event in &self.events {
            check_line("an event's title", &event.title, true)?;
            check_line("an event's place", &event.location, false)?;
            check_block("an event's description", &event.description)?;
            if let Some(href) = &event.href {
                link("an event's link", href)?;
            }
            let ends = event.ends.as_deref().unwrap_or(&event.starts);
            let same_kind = (is_time(&event.starts) && is_time(ends))
                || (parse_date(&event.starts).is_some() && parse_date(ends).is_some());
            if !same_kind || ends < event.starts.as_str() {
                return Err(ServiceError::invalid(
                    "an event starts and ends at two times, or on two dates, in order",
                ));
            }
        }
        Ok(())
    }
}

impl Feed {
    pub fn check(&self) -> Checked {
        check_line("the feed's title", &self.title, true)?;
        check_line("the feed's description", &self.description, false)?;
        self.podcast.as_ref().map_or(Ok(()), Podcast::check)?;
        check_ids(self.entries.iter().map(|entry| &entry.id))?;
        for entry in &self.entries {
            check_line("an entry's title", &entry.title, true)?;
            check_block("an entry's summary", &entry.summary)?;
            link("an entry's link", &entry.href)?;
            if !is_time(&entry.published) {
                return Err(ServiceError::invalid("an entry's time is not a time"));
            }
            entry.enclosure.as_ref().map_or(Ok(()), Enclosure::check)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// In memory

/// A job waiting in a [`MemoryServices`].
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryJob {
    pub id: String,
    pub name: String,
    pub payload: Value,
    pub options: JobOptions,
}

/// A stored file of a [`MemoryServices`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFile {
    pub item: MediaItem,
    pub bytes: Vec<u8>,
}

/// The services of one plugin, in memory: what the tests of the host and of plugins run
/// against. It checks what it is given exactly as the host does.
#[derive(Debug, Clone, Default)]
pub struct MemoryServices {
    pub records: MemoryRecords,
    /// Messages accepted, in order.
    pub outbox: Vec<Mail>,
    /// Addresses that receive nothing (the site's suppression list): sending to one is
    /// accepted and does nothing, so a plugin cannot find out who is on it.
    pub suppressed: Vec<String>,
    /// Messages accepted before `mail-send` answers `limit` (`None`: no quota).
    pub mail_quota: Option<usize>,
    pub jobs: Vec<MemoryJob>,
    pub files: Vec<MemoryFile>,
    /// By entity type and id.
    pub meta: BTreeMap<(String, String), Meta>,
    /// Roles held: account, role, until.
    pub roles: Vec<(String, String, String)>,
    /// What `account-link` answers.
    pub sign_in: Option<AccountLinked>,
    pub content: MemoryContent,
    pub visitors: MemoryVisitors,
    pub outside: MemoryOutside,
    /// Messages accepted, suppressed ones too.
    accepted: usize,
    next_id: u64,
}

impl MemoryServices {
    pub fn new() -> Self {
        Self::default()
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    pub fn send(&mut self, mail: Mail) -> Checked<String> {
        mail.check()?;
        let sent_before =
            mail.key.is_some() && self.outbox.iter().any(|earlier| earlier.key == mail.key);
        if sent_before {
            return Ok(self.id("mail"));
        }
        // Counted before the suppression list is looked at: otherwise the quota would tell
        // who is on it.
        if self.mail_quota.is_some_and(|quota| self.accepted >= quota) {
            return Err(ServiceError::limit("the plugin's mail quota is used up"));
        }
        self.accepted += 1;
        if !self.suppressed.contains(&mail.to) {
            self.outbox.push(mail);
        }
        Ok(self.id("mail"))
    }

    pub fn enqueue(&mut self, name: &str, payload: Value, options: JobOptions) -> Checked<String> {
        check_job(name, &payload, &options)?;
        if let Some(waiting) = self
            .jobs
            .iter()
            .find(|job| options.key.is_some() && job.options.key == options.key)
        {
            return Ok(waiting.id.clone());
        }
        let id = self.id("job");
        self.jobs.push(MemoryJob {
            id: id.clone(),
            name: name.to_owned(),
            payload,
            options,
        });
        Ok(id)
    }

    /// Whether a job with `key` was waiting.
    pub fn cancel(&mut self, key: &str) -> Checked<bool> {
        check_key("the job key", key)?;
        let before = self.jobs.len();
        self.jobs
            .retain(|job| job.options.key.as_deref() != Some(key));
        Ok(self.jobs.len() < before)
    }

    pub fn media(&self, id: &str) -> Checked<Option<MediaItem>> {
        check_key("the media id", id)?;
        Ok(self
            .files
            .iter()
            .find(|file| file.item.id == id)
            .map(|file| file.item.clone()))
    }

    pub fn query_media(&self, query: &MediaQuery) -> Checked<MediaPage> {
        query.check()?;
        let search = query.search.as_deref().unwrap_or_default().to_lowercase();
        let start = match &query.cursor {
            None => 0,
            Some(cursor) => cursor
                .parse::<usize>()
                .map_err(|_| ServiceError::invalid("the cursor is not one this host made"))?,
        };
        let limit = query.limit.unwrap_or(50) as usize;
        let mut items: Vec<MediaItem> = self
            .files
            .iter()
            .map(|file| &file.item)
            .filter(|item| {
                item.name.to_lowercase().contains(&search)
                    && query.kind.is_none_or(|kind| kind == item.kind)
            })
            .skip(start)
            .take(limit + 1)
            .cloned()
            .collect();
        let more = items.len() > limit;
        items.truncate(limit);
        Ok(MediaPage {
            items,
            next: more.then(|| (start + limit).to_string()),
        })
    }

    pub fn save_media(&mut self, new: &NewMedia, bytes: Vec<u8>) -> Checked<MediaItem> {
        new.check(&bytes)?;
        let (kind, mime) = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => (MediaKind::Image, "image/png"),
            [0xff, 0xd8, 0xff, ..] => (MediaKind::Image, "image/jpeg"),
            [b'%', b'P', b'D', b'F', ..] => (MediaKind::Document, "application/pdf"),
            _ if std::str::from_utf8(&bytes).is_ok_and(|text| !text.contains('<')) => {
                (MediaKind::Document, "text/plain")
            }
            _ => return Err(ServiceError::invalid("the site does not allow this type")),
        };
        let id = self.id("media");
        let item = MediaItem {
            url: (!new.private).then(|| format!("/files/{id}")),
            id,
            name: new.name.clone(),
            kind,
            mime: mime.to_owned(),
            bytes: bytes.len() as u64,
            alt: new.alt.clone(),
            width: None,
            height: None,
            private: new.private,
        };
        self.files.push(MemoryFile {
            item: item.clone(),
            bytes,
        });
        Ok(item)
    }

    pub fn update_media(&mut self, id: &str, patch: &MediaPatch) -> Checked<MediaItem> {
        check_key("the media id", id)?;
        patch.check()?;
        let file = self
            .files
            .iter_mut()
            .find(|file| file.item.id == id)
            .ok_or_else(|| ServiceError::not_found("no such file"))?;
        if let Some(name) = &patch.name {
            file.item.name.clone_from(name);
        }
        if let Some(alt) = &patch.alt {
            file.item.alt.clone_from(alt);
        }
        Ok(file.item.clone())
    }

    pub fn meta(&self, entity_type: &str, id: &str) -> Option<Meta> {
        self.meta
            .get(&(entity_type.to_owned(), id.to_owned()))
            .cloned()
    }

    pub fn set_meta(&mut self, entity_type: &str, id: &str, patch: &MetaPatch) -> Checked<Meta> {
        patch.check()?;
        let key = (entity_type.to_owned(), id.to_owned());
        let taken = self.meta.iter().any(|(other, meta)| {
            *other != key && patch.address.is_some() && meta.address == patch.address
        });
        if taken {
            return Err(ServiceError::conflict("another item has this address"));
        }
        let meta = self
            .meta
            .get_mut(&key)
            .ok_or_else(|| ServiceError::not_found("no such item"))?;
        let text = |text: &String| Some(text.clone()).filter(|text| !text.is_empty());
        if patch.address.is_some() {
            meta.address.clone_from(&patch.address);
        }
        if let Some(title) = &patch.title {
            meta.title = text(title);
        }
        if let Some(description) = &patch.description {
            meta.description = text(description);
        }
        if let Some(noindex) = patch.noindex {
            meta.noindex = noindex;
        }
        if let Some(redirects) = &patch.redirects {
            meta.redirects.clone_from(redirects);
        }
        Ok(meta.clone())
    }

    pub fn link_account(&self, link: &AccountLink) -> Checked<AccountLinked> {
        link.check()?;
        self.sign_in
            .clone()
            .ok_or_else(|| ServiceError::denied("the identity could not be verified"))
    }

    pub fn grant_role(&mut self, account: &str, role: &str, until: &str) -> Checked {
        check_grant(account, role, Some(until))?;
        self.revoke_role(account, role)?;
        self.roles
            .push((account.to_owned(), role.to_owned(), until.to_owned()));
        Ok(())
    }

    /// Whether the account held the role.
    pub fn revoke_role(&mut self, account: &str, role: &str) -> Checked<bool> {
        check_grant(account, role, None)?;
        let before = self.roles.len();
        self.roles
            .retain(|(held_by, held, _)| held_by != account || held != role);
        Ok(self.roles.len() < before)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn code<T: std::fmt::Debug>(result: Checked<T>) -> &'static str {
        result.expect_err("refused").code
    }

    fn mail() -> Mail {
        Mail::new("ann@example.com", "Your order")
            .heading("Thank you")
            .text("Two lines\nof text")
            .button("See it", "/orders/7")
    }

    #[test]
    fn addresses_are_single_and_bare() {
        for good in [
            "a@example.com",
            "a.b+tag@sub.example.co",
            "x_y@bücher.example",
        ] {
            assert!(check_address(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "a",
            "a@b",
            "@example.com",
            "a@",
            "a@@example.com",
            "a@example.com,b@example.com",
            "Ann <a@example.com>",
            "a@example.com\r\nBcc: x@example.com",
            "a b@example.com",
            ".a@example.com",
            "a..b@example.com",
            "a@-x.example",
            "a@x..example",
        ] {
            assert_eq!(code(check_address(bad)), "invalid", "{bad:?}");
        }
        assert!(check_address(&format!("a@{}.example", "x".repeat(260))).is_err());
    }

    #[test]
    fn mail_is_a_restricted_document() {
        assert!(mail().check().is_ok());
        let with = |block: MailBlock| Mail {
            body: vec![block],
            ..mail()
        };
        let href = |href: &str| {
            with(MailBlock::Link {
                text: "x".into(),
                href: href.into(),
            })
        };
        assert!(href("https://example.com/a").check().is_ok());
        for bad in [
            "http://example.com/",
            "javascript:alert(1)",
            "//example.com",
            "x",
        ] {
            assert_eq!(code(href(bad).check()), "invalid", "{bad}");
        }
        let image = |src: &str| {
            with(MailBlock::Image {
                src: src.into(),
                alt: "x".into(),
            })
        };
        assert!(image("/files/a.png").check().is_ok());
        assert_eq!(
            code(image("https://tracker.example/p.gif").check()),
            "invalid"
        );
        for (bad, expected) in [
            (
                Mail {
                    subject: "a\r\nBcc: x@example.com".into(),
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    subject: " ".into(),
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    subject: "x".repeat(MAX_LINE_BYTES + 1),
                    ..mail()
                },
                "too_large",
            ),
            (
                Mail {
                    to: "a@example.com, b@example.com".into(),
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    body: Vec::new(),
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    bulk: true,
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    key: Some(String::new()),
                    ..mail()
                },
                "invalid",
            ),
            (
                Mail {
                    body: vec![MailBlock::Text { text: "x".into() }; MAX_MAIL_BLOCKS + 1],
                    ..mail()
                },
                "too_large",
            ),
            (
                Mail {
                    body: vec![
                        MailBlock::Text {
                            text: "x".repeat(MAX_BLOCK_BYTES)
                        };
                        14
                    ],
                    ..mail()
                },
                "too_large",
            ),
            (
                with(MailBlock::Text {
                    text: "x".repeat(MAX_BLOCK_BYTES + 1),
                }),
                "too_large",
            ),
            (
                with(MailBlock::Text {
                    text: "a\u{202e}b".into(),
                }),
                "invalid",
            ),
            (
                with(MailBlock::Heading {
                    text: String::new(),
                }),
                "invalid",
            ),
        ] {
            assert_eq!(code(bad.check()), expected, "{:?}", bad.subject);
        }
        assert!(mail().bulk("leave").check().is_ok());
        assert!(
            serde_json::from_value::<Mail>(
                json!({"to": "a@example.com", "subject": "x", "body": [], "from": "ceo@example.com"})
            )
            .is_err(),
            "the sender is the site's"
        );
        assert!(
            serde_json::from_value::<MailBlock>(json!({"type": "html", "text": "<b>"})).is_err()
        );
    }

    #[test]
    fn jobs_are_named_bounded_and_unique_by_key() {
        let options = JobOptions::default();
        assert!(check_job("send_digest", &json!({}), &options).is_ok());
        assert_eq!(code(check_job("Send", &json!({}), &options)), "invalid");
        let big = json!("x".repeat(MAX_JOB_BYTES));
        assert_eq!(code(check_job("a", &big, &options)), "too_large");
        for bad in [
            JobOptions {
                key: Some(String::new()),
                ..options.clone()
            },
            JobOptions {
                delay_secs: MAX_JOB_DELAY_SECS + 1,
                ..options.clone()
            },
            JobOptions {
                max_attempts: Some(0),
                ..options.clone()
            },
            JobOptions {
                max_attempts: Some(MAX_JOB_ATTEMPTS + 1),
                ..options
            },
        ] {
            assert_eq!(code(check_job("a", &json!({}), &bad)), "invalid", "{bad:?}");
        }
        let mut services = MemoryServices::new();
        let keyed = JobOptions {
            key: Some("daily".into()),
            ..JobOptions::default()
        };
        let first = services
            .enqueue("a", json!(1), keyed.clone())
            .expect("queued");
        assert_eq!(services.enqueue("a", json!(2), keyed).expect("kept"), first);
        services
            .enqueue("a", json!(3), JobOptions::default())
            .expect("queued");
        services
            .enqueue("a", json!(4), JobOptions::default())
            .expect("queued");
        assert_eq!(services.jobs.len(), 3);
        assert!(services.cancel("daily").expect("known"));
        assert!(!services.cancel("daily").expect("gone"));
        assert_eq!(code(services.cancel("")), "invalid");
    }

    #[test]
    fn the_outbox_honours_quota_suppression_and_keys() {
        let mut services = MemoryServices {
            suppressed: vec!["gone@example.com".into()],
            mail_quota: Some(2),
            ..MemoryServices::new()
        };
        services.send(mail().key("order-7")).expect("sent");
        services.send(mail().key("order-7")).expect("not again");
        services
            .send(Mail {
                to: "gone@example.com".into(),
                ..mail()
            })
            .expect("looks sent");
        assert_eq!(services.outbox.len(), 1);
        // The quota counts a suppressed message like any other, so neither using it up nor
        // running into it tells who is on the list.
        for to in ["ann@example.com", "gone@example.com"] {
            let more = Mail {
                to: to.into(),
                ..mail()
            };
            assert_eq!(code(services.send(more)), "limit", "{to}");
        }
        assert_eq!(code(services.send(Mail::default())), "invalid");
    }

    #[test]
    fn media_is_typed_by_its_bytes() {
        let mut services = MemoryServices::new();
        let new = |name: &str, private| NewMedia {
            name: name.into(),
            alt: "A cat".into(),
            private,
        };
        let png = b"\x89PNG....".to_vec();
        let cat = services
            .save_media(&new("cat.png", false), png.clone())
            .expect("saved");
        assert_eq!(
            (cat.kind, cat.mime.as_str()),
            (MediaKind::Image, "image/png")
        );
        assert!(cat.url.is_some());
        let bill = services
            .save_media(&new("bill.pdf", true), b"%PDF-1".to_vec())
            .expect("saved");
        assert_eq!((bill.url, bill.private), (None, true));
        assert_eq!(
            code(services.save_media(&new("x.png", false), b"<svg>".to_vec())),
            "invalid"
        );
        assert_eq!(
            code(services.save_media(&new("x", false), Vec::new())),
            "invalid"
        );
        assert_eq!(
            code(new("x", false).check(&vec![0; MAX_MEDIA_BYTES + 1])),
            "too_large"
        );
        for bad in ["", "../x", "a/b", ".htaccess", "a\"b", "a\nb", "a;b", "c:x"] {
            assert_eq!(
                code(services.save_media(&new(bad, false), png.clone())),
                "invalid",
                "{bad:?}"
            );
        }
        let page = services
            .query_media(&MediaQuery {
                limit: Some(1),
                ..MediaQuery::default()
            })
            .expect("page");
        assert_eq!((page.items.len(), page.next.as_deref()), (1, Some("1")));
        let images = MediaQuery {
            kind: Some(MediaKind::Image),
            search: Some("CAT".into()),
            ..MediaQuery::default()
        };
        assert_eq!(services.query_media(&images).expect("page").items.len(), 1);
        for bad in [
            MediaQuery {
                limit: Some(0),
                ..MediaQuery::default()
            },
            MediaQuery {
                limit: Some(MAX_MEDIA_LIMIT + 1),
                ..MediaQuery::default()
            },
            MediaQuery {
                cursor: Some("x".into()),
                ..MediaQuery::default()
            },
            MediaQuery {
                search: Some("a\nb".into()),
                ..MediaQuery::default()
            },
        ] {
            assert_eq!(code(services.query_media(&bad)), "invalid");
        }
        let patch = MediaPatch {
            alt: Some("Two cats".into()),
            name: None,
        };
        assert_eq!(
            services.update_media(&cat.id, &patch).expect("ok").alt,
            "Two cats"
        );
        assert_eq!(code(services.update_media("none", &patch)), "not_found");
        let bad = MediaPatch {
            name: Some("a/b".into()),
            alt: None,
        };
        assert_eq!(code(services.update_media(&cat.id, &bad)), "invalid");
        assert!(services.media("none").expect("ok").is_none());
        assert_eq!(code(services.media("")), "invalid");
    }

    #[test]
    fn content_metadata_stays_on_this_site() {
        let mut services = MemoryServices::new();
        for id in ["1", "2"] {
            services.meta.insert(
                ("content".into(), id.into()),
                Meta {
                    address: Some(format!("/p{id}")),
                    ..Meta::default()
                },
            );
        }
        let patch = MetaPatch {
            address: Some("/new".into()),
            title: Some("New".into()),
            noindex: Some(true),
            redirects: Some(vec!["/old".into()]),
            ..MetaPatch::default()
        };
        let meta = services.set_meta("content", "1", &patch).expect("set");
        assert_eq!(
            (meta.address.as_deref(), meta.noindex),
            (Some("/new"), true)
        );
        let cleared = MetaPatch {
            title: Some(String::new()),
            ..MetaPatch::default()
        };
        assert_eq!(
            services
                .set_meta("content", "1", &cleared)
                .expect("set")
                .title,
            None
        );
        assert_eq!(code(services.set_meta("content", "2", &patch)), "conflict");
        assert_eq!(
            code(services.set_meta("content", "9", &cleared)),
            "not_found"
        );
        for bad in [
            "https://evil.example/x",
            "//evil.example",
            "/a?b=1",
            "/a#b",
            "/",
            "/a/../b",
            "a",
            "/a%2f",
            "/a/",
        ] {
            for patch in [
                MetaPatch {
                    address: Some(bad.into()),
                    ..MetaPatch::default()
                },
                MetaPatch {
                    redirects: Some(vec![bad.into()]),
                    ..MetaPatch::default()
                },
            ] {
                assert_eq!(code(patch.check()), "invalid", "{bad}");
            }
        }
        let many = MetaPatch {
            redirects: Some(vec!["/a".into(); MAX_REDIRECTS + 1]),
            ..MetaPatch::default()
        };
        assert_eq!(code(many.check()), "too_large");
    }

    #[test]
    fn accounts() {
        let begin = |return_to: Option<&str>| AccountLink::Begin {
            issuer: "id.example.com".into(),
            client_id: "abc".into(),
            secret_setting: "client_secret".into(),
            callback: "back".into(),
            return_to: return_to.map(str::to_owned),
        };
        assert!(begin(Some("/account")).check().is_ok());
        assert_eq!(
            code(begin(Some("https://evil.example/")).check()),
            "invalid"
        );
        let finish = |state: &str| AccountLink::Finish {
            state: state.into(),
            code: "c".into(),
        };
        assert!(finish("s").check().is_ok());
        assert_eq!(code(finish("").check()), "invalid");
        assert_eq!(code(finish("a b").check()), "invalid");
        assert_eq!(code(finish(&"x".repeat(2_049)).check()), "invalid");
        // A plugin can never hand the host an identity it says it verified itself.
        assert!(
            serde_json::from_value::<AccountLink>(
                json!({"step": "verified", "email": "a@b.example"})
            )
            .is_err()
        );
        let mut services = MemoryServices::new();
        assert_eq!(
            code(services.link_account(&finish("s"))),
            "capability_denied"
        );
        services.sign_in = Some(AccountLinked::Redirect {
            location: "https://id.example.com/".into(),
        });
        assert!(services.link_account(&begin(None)).is_ok());
        let until = "2027-01-01T00:00:00Z";
        services.grant_role("7", "member", until).expect("granted");
        services.grant_role("7", "member", until).expect("renewed");
        assert_eq!(services.roles.len(), 1);
        assert_eq!(code(services.grant_role("7", "member", "soon")), "invalid");
        assert_eq!(
            code(services.grant_role("7", "Not A Role", until)),
            "invalid"
        );
        assert!(services.revoke_role("7", "member").expect("held"));
        assert!(!services.revoke_role("7", "member").expect("gone"));
    }

    #[test]
    fn head_is_typed_metadata_only() {
        let head: Head = serde_json::from_value(json!({
            "title": "Shoes", "canonical": "/shoes", "noindex": true,
            "open_graph": {"kind": "article", "image": "/files/a.png"},
            "verification": {"google": "abc_DEF-1="},
            "json_ld": [{"@context": "https://schema.org", "@type": "Product", "name": "</script>"}],
        }))
        .expect("shape");
        assert!(head.check().is_ok());
        assert_eq!(Verifier::Google.meta_name(), "google-site-verification");
        for bad in [
            json!({"canonical": "https://evil.example/shoes"}),
            json!({"canonical": "//evil.example"}),
            json!({"title": "a\nb"}),
            json!({"open_graph": {"image": "https://evil.example/a.png"}}),
            json!({"open_graph": {"kind": "a\"b"}}),
            json!({"verification": {"google": "\"><script>"}}),
            json!({"json_ld": ["</script>"]}),
            json!({"json_ld": [{"@type": "Product"}]}),
            json!({"json_ld": [{"@context": "https://evil.example"}]}),
        ] {
            let head: Head = serde_json::from_value(bad.clone()).expect("shape");
            assert_eq!(code(head.check()), "invalid", "{bad}");
        }
        for bad in [
            json!({"html": "<script>"}),
            json!({"index": true}),
            json!({"verification": {"evil": "x"}}),
            json!({"open_graph": {"video": "x"}}),
        ] {
            assert!(
                serde_json::from_value::<Head>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let object = |text: String| json!({"@context": "https://schema.org", "name": text});
        let many = Head {
            json_ld: vec![object("x".into()); MAX_JSON_LD + 1],
            ..Head::default()
        };
        assert_eq!(code(many.check()), "too_large");
        let big = Head {
            json_ld: vec![object("x".repeat(MAX_JSON_LD_BYTES))],
            ..Head::default()
        };
        assert_eq!(code(big.check()), "too_large");
    }

    #[test]
    fn structured_data_cannot_leave_its_element() {
        let value = json!({"a": "</script><!-- & \u{2028}"});
        let text = json_ld_text(&value);
        assert!(!text.contains(['<', '>', '&', '\u{2028}']), "{text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).expect("still JSON"),
            value
        );
    }

    #[test]
    fn episodes_and_social_cards_stay_on_the_site() {
        let episode = |src: &str, media_type: &str, bytes: u64| {
            let (src, media_type) = (src.to_owned(), media_type.to_owned());
            Enclosure {
                src,
                media_type,
                bytes,
                ..Enclosure::default()
            }
            .check()
        };
        assert_eq!(episode("/files/a.mp3", "audio/mpeg", 9), Ok(()));
        assert!(episode("https://evil.example/a.mp3", "audio/mpeg", 9).is_err());
        assert!(episode("/files/a.mp3", "text/html", 9).is_err());
        assert!(episode("/files/a.mp3", "audio/x\"><script>", 9).is_err());
        assert!(episode("/files/a.mp3", "audio/mpeg", 0).is_err());

        let head = |value: serde_json::Value| {
            serde_json::from_value::<Head>(value).is_ok_and(|head| head.check().is_ok())
        };
        use serde_json::json;
        assert!(head(
            json!({"social_card": {"large": true, "image": "/files/a.png", "creator": "@ann"},
                            "robots": ["noarchive"], "previous": "/a", "next": "/c"})
        ));
        assert!(!head(
            json!({"social_card": {"image": "https://evil.example/a.png"}})
        ));
        assert!(!head(json!({"social_card": {"creator": "ann\"><script>"}})));
        assert!(!head(json!({"next": "https://evil.example/"})));
        assert!(
            !head(json!({"robots": ["index"]})),
            "a package never puts a page in"
        );
    }

    #[test]
    fn a_show_is_typed_and_checked() {
        let show = |change: fn(&mut Podcast)| {
            let mut podcast = Podcast {
                link: Some("/shows/one".into()),
                image: Some("/files/cover.jpg".into()),
                language: "pt-BR".into(),
                author: "The Bakers".into(),
                owner: Some(PodcastOwner {
                    name: "The Bakers".into(),
                    email: "podcast@example.org".into(),
                }),
                categories: vec![PodcastCategory {
                    name: "Arts".into(),
                    sub: Some("Food".into()),
                }],
                explicit: Some(false),
                order: Some(PodcastOrder::Serial),
                copyright: "2027".into(),
            };
            change(&mut podcast);
            Feed {
                title: "Show".into(),
                podcast: Some(podcast),
                ..Feed::default()
            }
            .check()
        };
        assert!(show(|_| {}).is_ok());
        let bad: [fn(&mut Podcast); 10] = [
            |show| show.link = Some("https://elsewhere.example".into()),
            |show| show.image = Some("//elsewhere.example/a.jpg".into()),
            |show| show.language = "en\"/>".into(),
            |show| show.author = "a\nb".into(),
            |show| show.copyright = "x".repeat(10_000),
            |show| show.owner = Some(PodcastOwner::default()),
            |show| {
                show.owner = Some(PodcastOwner {
                    name: "A".into(),
                    email: "a@example.org, b@example.org".into(),
                })
            },
            |show| show.categories[0].name = "Cooking".into(),
            |show| show.categories[0].sub = Some("Golf".into()),
            |show| show.categories = vec![show.categories[0].clone(); 4],
        ];
        for (at, change) in bad.into_iter().enumerate() {
            assert!(show(change).is_err(), "{at}");
        }
    }

    #[test]
    fn feeds_calendars_and_files() {
        let event = CalendarEvent {
            id: "1".into(),
            title: "Party".into(),
            starts: "2026-05-01T18:00:00Z".into(),
            ends: Some("2026-05-01T20:00:00Z".into()),
            href: Some("/events/1".into()),
            ..CalendarEvent::default()
        };
        let calendar = |event: CalendarEvent| Calendar {
            name: "Events".into(),
            events: vec![event],
        };
        assert!(calendar(event.clone()).check().is_ok());
        let days = CalendarEvent {
            starts: "2026-05-01".into(),
            ends: Some("2026-05-03".into()),
            ..event.clone()
        };
        assert!(calendar(days).check().is_ok());
        for bad in [
            CalendarEvent {
                ends: Some("2026-05-01T17:00:00Z".into()),
                ..event.clone()
            },
            CalendarEvent {
                ends: Some("2026-05-02".into()),
                ..event.clone()
            },
            CalendarEvent {
                starts: "tomorrow".into(),
                ..event.clone()
            },
            CalendarEvent {
                title: "a\r\nBEGIN:VEVENT".into(),
                ..event.clone()
            },
            CalendarEvent {
                href: Some("javascript:x".into()),
                ..event.clone()
            },
            CalendarEvent {
                id: String::new(),
                ..event.clone()
            },
        ] {
            assert_eq!(code(calendar(bad.clone()).check()), "invalid", "{bad:?}");
        }
        let twice = Calendar {
            name: "x".into(),
            events: vec![event.clone(), event],
        };
        assert_eq!(code(twice.check()), "invalid");
        let entry = FeedEntry {
            id: "1".into(),
            title: "Post".into(),
            href: "/post".into(),
            published: "2026-05-01T18:00:00Z".into(),
            summary: "<b>text</b>".into(),
            enclosure: None,
        };
        let feed = |entries| Feed {
            title: "News".into(),
            description: String::new(),
            entries,
            podcast: None,
        };
        assert!(feed(vec![entry.clone()]).check().is_ok());
        assert_eq!(
            code(
                feed(vec![FeedEntry {
                    published: "now".into(),
                    ..entry.clone()
                }])
                .check()
            ),
            "invalid"
        );
        assert_eq!(
            code(
                feed(vec![FeedEntry {
                    href: "ftp://x".into(),
                    ..entry.clone()
                }])
                .check()
            ),
            "invalid"
        );
        let many = (0..=MAX_ENTRIES)
            .map(|n| FeedEntry {
                id: n.to_string(),
                ..entry.clone()
            })
            .collect();
        assert_eq!(code(feed(many).check()), "too_large");
        let file = |name: &str| FileReply {
            media: "m".into(),
            name: Some(name.into()),
        };
        assert!(file("bill.pdf").check().is_ok());
        assert_eq!(code(file("a\"; x=\"b").check()), "invalid");
        assert_eq!(code(FileReply::default().check()), "invalid");
    }
}
