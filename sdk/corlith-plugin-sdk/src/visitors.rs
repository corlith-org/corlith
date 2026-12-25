//! Public pages as interface 0.3 gives them to packages: what a visitor uploads, who sent a
//! form, visitors who come back or have no account, files for one person, closed parts of the
//! site, consent, redirects and the site's text files.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::{MAX_ITEMS, check_language, check_until};
use crate::records::{is_name, is_time};
use crate::services::{
    Device, PageShows, ServiceError, check_block, check_file_name, check_key, check_line,
};
use crate::ui::{UiDocument, check_link};

/// Largest part `upload-read` returns.
pub const MAX_UPLOAD_PART: u32 = 1024 * 1024;
/// Longest a browser is remembered, and a file grant works.
pub const MAX_REMEMBER_DAYS: u32 = 365;
pub const MAX_GRANT_DAYS: i64 = 365;
/// Most downloads of one file grant.
pub const MAX_DOWNLOADS: u32 = 100;
/// Most gate rules, and redirect rules, of one package.
/// Most exceptions of one gate rule.
pub const MAX_EXCEPTIONS: usize = 20;
/// Longest somebody stays let in after a password.
pub const MAX_STAY_DAYS: u16 = 90;
/// Longest `Retry-After`: 30 days.
pub const MAX_RETRY_AFTER: u32 = 30 * 86_400;
pub const MAX_RULES: usize = 200;
/// Longest pattern of a redirect rule.
pub const MAX_PATTERN_BYTES: usize = 200;
/// Largest text file.
pub const MAX_SITE_FILE_BYTES: usize = 64 * 1024;
/// The text files a package may write (`site-file-set`). `robots.txt` takes additions to what
/// the core writes; `indexnow` is the key, served as the file IndexNow asks for.
pub const SITE_FILES: &[&str] = &[
    "llms.txt",
    "ads.txt",
    "security.txt",
    "robots.txt",
    "indexnow",
];

type Checked<T = ()> = Result<T, ServiceError>;

fn invalid<T>(message: impl Into<String>) -> Checked<T> {
    Err(ServiceError::invalid(message))
}

/// A file a visitor sent with a form, held outside the media library. It is deleted after 24
/// hours unless the package keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    pub id: String,
    /// As the visitor's browser named it: show it, never trust it.
    pub name: String,
    /// Decided from the bytes, not from the name.
    pub media_type: String,
    pub bytes: u64,
    #[serde(default)]
    pub kept: bool,
}

pub fn check_part(length: u32) -> Checked {
    if (1..=MAX_UPLOAD_PART).contains(&length) {
        Ok(())
    } else {
        invalid(format!("1 to {MAX_UPLOAD_PART} bytes at a time"))
    }
}

/// What tells people from machines (`client-signals`), without the address itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSignals {
    /// The same all day for one address and this package; unrelated the next day.
    pub hash: String,
    /// Two letters, when the proxy in front of the site tells it.
    #[serde(default)]
    pub country: Option<String>,
    /// Submissions to this package from the address.
    pub last_hour: u32,
    pub last_day: u32,
}

/// The signed-in visitor as they may be written to (`visitor-contact`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub account: String,
    pub name: String,
    /// Confirmed; `None` until it is.
    pub address: Option<String>,
}

/// Whether `key` names something to remember, and for how many days.
pub fn check_remember(key: &str, days: u32) -> Checked {
    if !is_name(key) {
        return invalid("what is remembered has a name");
    }
    if (1..=MAX_REMEMBER_DAYS).contains(&days) {
        Ok(())
    } else {
        invalid(format!("1 to {MAX_REMEMBER_DAYS} days"))
    }
}

/// Whom a file is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case", deny_unknown_fields)]
pub enum Holder {
    Account {
        id: String,
    },
    /// A guest id of this package.
    Guest {
        id: String,
    },
}

/// What `file-grant` gives: one private file, to one person, for a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileGrant {
    /// A media item.
    pub media: String,
    pub holder: Holder,
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub until: String,
    pub downloads: u32,
}

impl FileGrant {
    pub fn check(&self, now: i64) -> Checked {
        check_key("the file", &self.media)?;
        let (Holder::Account { id } | Holder::Guest { id }) = &self.holder;
        check_key("whom it is for", id)?;
        check_until("the end", &self.until, now, MAX_GRANT_DAYS)?;
        if (1..=MAX_DOWNLOADS).contains(&self.downloads) {
            Ok(())
        } else {
            invalid(format!("1 to {MAX_DOWNLOADS} downloads"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLink {
    /// For `file-revoke`.
    pub id: String,
    /// Signed, on this site.
    pub address: String,
}

/// What a consent choice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentCategory {
    /// Remembering choices.
    Preferences,
    /// Counting visits.
    Statistics,
    /// Content of other sites: videos, maps, embeds.
    Outside,
    Marketing,
}

/// The visitor's choice: `None` until they made one.
pub type Consent = Option<BTreeMap<ConsentCategory, bool>>;

// ---------------------------------------------------------------------------------------
// Closing parts of the site

/// Which pages a gate rule closes. Everything given must hold; a rule with nothing closes the
/// whole site. The host never closes sign-in, the administration and health checks, whatever a
/// rule says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct GateScope {
    /// Pages at this path and below it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// What a rule leaves open of all it closes. Everything given must hold, and something must be.
///
/// An item is open by its address only when each of its addresses that the rule closes, one in each
/// language, is below a `path` left open: one of them elsewhere, and it stays closed at all of them. What is open here may be
/// closed by another rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct GateException {
    /// Pages at this path and below it, within the rule's own. `/` is the start page alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// How long whoever knew the password stays let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStay {
    /// Until the browser closes, and a day at most.
    Browser,
    /// 1 to [`MAX_STAY_DAYS`].
    Days(u16),
}

/// What others see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "snake_case", deny_unknown_fields)]
pub enum GateAnswer {
    /// A document of the package: `soon` (status 503), `sign_in` (401) or `refused` (403).
    Document {
        status: GateStatus,
        document: UiDocument,
    },
    /// The item's summary, then `message`.
    Teaser { message: String },
    /// Another page of this site.
    Page { path: String },
    /// What the site says of an address nothing is at. No way in is shown.
    NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    Soon,
    SignIn,
    Refused,
}

/// One rule of `gate-set`. Of several rules on one page, of any package, the visitor has to
/// pass each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRule {
    pub name: String,
    #[serde(default)]
    pub scope: GateScope,
    /// Accounts with any of these roles pass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Whoever knows the password in this `secret` setting passes. The host asks for it and
    /// checks it; the package never sees what a visitor typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_setting: Option<String>,
    /// Whether an administrator can make private links that pass.
    #[serde(default)]
    pub private_link: bool,
    pub answer: GateAnswer,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<GateException>,
    /// Accounts with any of these roles do not pass, whatever other roles, password or link they
    /// have. Never those who run the site.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_out: Vec<String>,
    /// 30 days if unsaid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stay: Option<GateStay>,
    /// With an answer of status `soon`: after how many seconds to ask again (`Retry-After`). The
    /// host says less where the rule ends sooner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u32>,
}

/// Whether a path names a page of the site a package may speak about: no address elsewhere, no
/// query, not the administration.
fn check_page_path(what: &str, path: &str) -> Checked {
    let plain = path.starts_with('/')
        && !path.contains(['?', '#', '%', '\\'])
        && check_link(path).is_ok()
        && !path
            .split('/')
            .any(|segment| segment == "." || segment == "..");
    if !plain || path.contains("//") {
        return invalid(format!("{what} is not a path of this site"));
    }
    let first = path.split('/').nth(1).unwrap_or_default();
    // The core's own addresses are compared without their case.
    if ["admin", "plugins", "api"].contains(&first.to_ascii_lowercase().as_str()) {
        return invalid(format!("{what} belongs to the core"));
    }
    Ok(())
}

fn check_names<'a>(what: &str, names: impl IntoIterator<Item = &'a String>) -> Checked {
    let mut seen = BTreeSet::new();
    for name in names {
        if !is_name(name) || !seen.insert(name) {
            return invalid(format!("{what} `{name}` is not a name, or is there twice"));
        }
    }
    Ok(())
}

impl GateException {
    fn check(&self, scope: &GateScope) -> Checked {
        if *self == Self::default() {
            return invalid("an exception names a path, a subtype or an item");
        }
        let top = scope.path.as_deref().filter(|path| *path != "/");
        match self.path.as_deref() {
            None => {}
            Some("/") if top.is_none() => {}
            Some(path) => {
                check_page_path("the open path", path)?;
                let path = path.trim_end_matches('/').to_lowercase();
                let within = top.is_none_or(|top| {
                    let top = top.trim_end_matches('/').to_lowercase();
                    path.strip_prefix(&top)
                        .is_some_and(|rest| rest.starts_with('/'))
                });
                if !within {
                    return invalid("an open path is below the closed one");
                }
            }
        }
        check_names("a subtype", &self.subtype)?;
        if let Some(item) = &self.item {
            check_key("the item", item)?;
        }
        Ok(())
    }
}

impl GateRule {
    /// A rule that closes the whole site to everybody.
    pub fn new(name: impl Into<String>, answer: GateAnswer) -> Self {
        Self {
            name: name.into(),
            scope: GateScope::default(),
            roles: Vec::new(),
            password_setting: None,
            private_link: false,
            answer,
            except: Vec::new(),
            kept_out: Vec::new(),
            stay: None,
            retry_after: None,
        }
    }

    /// `mount`: the package's own, for the links in a document.
    fn check(&self, mount: &str) -> Checked {
        let scope = &self.scope;
        if let Some(path) = scope.path.as_deref().filter(|path| *path != "/") {
            check_page_path("the closed path", path)?;
        }
        check_names("a subtype", &scope.subtype)?;
        if let Some(item) = &scope.item {
            check_key("the item", item)?;
        }
        let times = [&scope.from, &scope.until];
        if times.into_iter().flatten().any(|time| !is_time(time)) {
            return invalid("a time is written `YYYY-MM-DDTHH:MM:SSZ`");
        }
        if let (Some(from), Some(until)) = (&scope.from, &scope.until)
            && from >= until
        {
            return invalid("a rule ends before it starts");
        }
        check_names("a role", &self.roles)?;
        check_names("the setting", &self.password_setting)?;
        check_names("a role kept out", &self.kept_out)?;
        if self.kept_out.iter().any(|role| self.roles.contains(role)) {
            return invalid("a role is let in or kept out, not both");
        }
        if self.except.len() > MAX_EXCEPTIONS {
            return invalid(format!("at most {MAX_EXCEPTIONS} exceptions"));
        }
        self.except.iter().try_for_each(|open| open.check(scope))?;
        if matches!(self.stay, Some(GateStay::Days(days)) if !(1..=MAX_STAY_DAYS).contains(&days)) {
            return invalid(format!("somebody stays let in 1 to {MAX_STAY_DAYS} days"));
        }
        if let Some(seconds) = self.retry_after {
            let soon = GateStatus::Soon;
            if !matches!(&self.answer, GateAnswer::Document { status, .. } if *status == soon) {
                return invalid("`retry_after` goes with the status `soon`");
            }
            if !(1..=MAX_RETRY_AFTER).contains(&seconds) {
                return invalid(format!("`retry_after` is 1 to {MAX_RETRY_AFTER} seconds"));
            }
        }
        match &self.answer {
            GateAnswer::Document { document, .. } => match document.validate(mount) {
                Ok(()) => Ok(()),
                Err(_) => invalid("the document has mistakes"),
            },
            GateAnswer::Teaser { message } => check_block("the message", message),
            GateAnswer::Page { path } => check_page_path("the page", path),
            GateAnswer::NotFound => Ok(()),
        }
    }
}

pub fn check_gate(rules: &[GateRule], mount: &str) -> Checked {
    if rules.len() > MAX_RULES {
        return invalid(format!("at most {MAX_RULES} rules"));
    }
    check_names("a rule", rules.iter().map(|rule| &rule.name))?;
    rules.iter().try_for_each(|rule| rule.check(mount))
}

// ---------------------------------------------------------------------------------------
// Redirects, short links, text files

/// How a redirect rule's `pattern` is read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    #[default]
    Exact,
    StartsWith,
    /// A regular expression matched against the whole path in linear time: no look-around and
    /// no back-references.
    Expression,
}

/// Where a path that would answer 404 leads instead: a `[[redirect_rules]]` entry, or one of
/// `redirect-rules-set`. Never to another site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedirectRule {
    pub pattern: String,
    #[serde(default)]
    pub kind: PatternKind,
    /// A path of this site. After an expression `$1` to `$9` stand for its groups; never in
    /// the first segment.
    pub target: String,
    /// 301, 302, 307, 308; or 410 (gone), with an empty target.
    #[serde(default = "moved")]
    pub status: u16,
}

fn moved() -> u16 {
    301
}

impl RedirectRule {
    pub fn check(&self) -> Checked {
        if self.pattern.len() > MAX_PATTERN_BYTES || !self.pattern.starts_with('/') {
            return invalid(format!(
                "a pattern starts with `/` and has at most {MAX_PATTERN_BYTES} bytes"
            ));
        }
        check_line("the pattern", &self.pattern, true)?;
        match self.kind {
            PatternKind::Expression => {
                if self.pattern.contains("(?") {
                    return invalid("an expression has plain groups only");
                }
            }
            PatternKind::StartsWith if self.pattern == "/" => {
                return invalid("a rule for every path would hide what is missing");
            }
            PatternKind::Exact | PatternKind::StartsWith => {
                check_page_path("the pattern", &self.pattern)?;
            }
        }
        match self.status {
            410 if self.target.is_empty() => return Ok(()),
            301 | 302 | 307 | 308 => {}
            _ => return invalid("the status is 301, 302, 307, 308, or 410 without a target"),
        }
        if self.kind == PatternKind::Expression {
            // A group in the first segment could spell the administration, or `//elsewhere`.
            if self
                .target
                .split('/')
                .nth(1)
                .unwrap_or_default()
                .contains('$')
            {
                return invalid("the first segment of the target is fixed");
            }
            let mut rest = self.target.split('$').skip(1);
            if !rest.all(|after| after.starts_with(|c| ('1'..='9').contains(&c))) {
                return invalid("`$1` to `$9` stand for the groups");
            }
        } else if self.target.contains('$') {
            return invalid("only an expression has groups");
        }
        check_page_path("the target", &self.target.replace('$', ""))
    }
}

pub fn check_redirects(rules: &[RedirectRule]) -> Checked {
    if rules.len() > MAX_RULES {
        return invalid(format!("at most {MAX_RULES} rules"));
    }
    rules.iter().try_for_each(RedirectRule::check)
}

/// A path of this site that leads to an address an administrator typed (`short-link-set`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortLink {
    pub path: String,
    /// `https`, or a page of this site.
    pub target: String,
    /// 301, 302, 307 or 308.
    pub status: u16,
    /// Paid for: `rel="sponsored"`.
    #[serde(default)]
    pub sponsored: bool,
}

impl ShortLink {
    pub fn check(&self) -> Checked {
        check_short_path(&self.path)?;
        if check_link(&self.target).is_err() {
            return invalid("the target is an `https` address or a page of this site");
        }
        if ![301, 302, 307, 308].contains(&self.status) {
            return invalid("the status is 301, 302, 307 or 308");
        }
        Ok(())
    }
}

pub fn check_short_path(path: &str) -> Checked {
    if path == "/" {
        return invalid("the front page is no short link");
    }
    check_page_path("the path", path)
}

/// Whether `text` may be served as the file `name`: plain text, lines without control
/// characters, and in `robots.txt` nothing that hides the whole site.
pub fn check_site_file(name: &str, text: &str) -> Checked {
    if !SITE_FILES.contains(&name) {
        return invalid(format!("the files are {}", SITE_FILES.join(", ")));
    }
    if text.len() > MAX_SITE_FILE_BYTES {
        return Err(ServiceError::too_large(format!(
            "a text file has at most {MAX_SITE_FILE_BYTES} bytes"
        )));
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return invalid("the text has control characters");
    }
    if name == "indexnow" {
        let key = (8..=128).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !key {
            return invalid("a key has 8 to 128 letters, digits or `-`");
        }
    }
    if name == "robots.txt" {
        for line in text.lines() {
            let rule = line.split('#').next().unwrap_or_default();
            let Some((field, value)) = rule.split_once(':') else {
                continue;
            };
            let everything = ["/", "/*", "*", "/$", "/*$"].contains(&value.trim());
            if field.trim().eq_ignore_ascii_case("disallow") && everything {
                return invalid("hiding the whole site is the administrator's setting");
            }
        }
    }
    Ok(())
}

/// Most pages of one package in the sitemap.
pub const MAX_SITEMAP_PAGES: usize = 5_000;
const MAX_SITEMAP_PATH: usize = 500;

/// A public page of the package for the sitemap.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SitemapPage {
    /// As the package's own route has it, with its placeholders filled in: `""`, `list`,
    /// `items/red-shoes`. The host writes the address the page has on the site.
    pub path: String,
    /// When what it shows last changed: `YYYY-MM-DDTHH:MM:SSZ`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
}

pub fn check_sitemap(pages: &[SitemapPage]) -> Checked {
    if pages.len() > MAX_SITEMAP_PAGES {
        return Err(ServiceError::too_large(format!(
            "at most {MAX_SITEMAP_PAGES} pages"
        )));
    }
    let mut seen = BTreeSet::new();
    for page in pages {
        let path = page.path.as_str();
        let plain = path.len() <= MAX_SITEMAP_PATH
            && !path.contains(['?', '#', '%', '\\'])
            && !path.chars().any(|c| c.is_control() || c.is_whitespace())
            && (path.is_empty()
                || !path
                    .split('/')
                    .any(|segment| ["", ".", ".."].contains(&segment)));
        if !plain {
            return invalid("a page is named by the path of its route, without `/` before it");
        }
        if !seen.insert(path) {
            return invalid(format!("`{path}` is there twice"));
        }
        if page.changed.as_deref().is_some_and(|time| !is_time(time)) {
            return invalid("a time is written `YYYY-MM-DDTHH:MM:SSZ`");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// People

/// Which cards `cards-visible` returns: only those, and only the fields, that each person
/// shows the visitor of this request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CardFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Words in the fields this visitor may see.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matches: Option<String>,
    /// 1 to [`MAX_ITEMS`]; 50 when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl CardFilter {
    pub fn check(&self) -> Checked {
        check_names("the role", &self.role)?;
        check_line(
            "the words",
            self.matches.as_deref().unwrap_or_default(),
            false,
        )?;
        if self
            .limit
            .is_some_and(|limit| !(1..=MAX_ITEMS as u32).contains(&limit))
        {
            return invalid(format!("limit is 1 to {MAX_ITEMS}"));
        }
        self.cursor
            .as_deref()
            .map_or(Ok(()), |cursor| check_key("the cursor", cursor))
    }
}

/// Cards, without a total: how many are hidden is nobody's business.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardPage {
    pub cards: Vec<Card>,
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub account: String,
    pub name: String,
    /// The fields this visitor may see.
    #[serde(default)]
    pub fields: BTreeMap<String, Value>,
}

// ---------------------------------------------------------------------------------------
// What a piece hears

/// The payload of `<id>.piece`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceAsked {
    pub name: String,
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    pub page: PiecePage,
}

/// The page a piece is drawn on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PiecePage {
    pub kind: String,
    /// Without the prefix of a language.
    pub path: String,
    pub language: String,
    /// The item whose own page this is; the visitor may see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<PageShows>,
    /// The same on the page of a term.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<PageShows>,
    /// The headings of its body in order, for a piece with `outline = true` in the manifest.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<PageHeading>,
}

/// A heading of a page. `#` and its anchor is a link to it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageHeading {
    /// 1 to 6.
    pub level: u8,
    pub text: String,
    pub anchor: String,
}

// ---------------------------------------------------------------------------------------
// When a piece is shown

/// Where and when an editor wants a piece shown. Everything given must hold. The host decides
/// all but `visits`, which only the browser knows; what no visitor may learn of is never
/// decided by it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PieceConditions {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Device>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Term ids: the page's item has one of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtypes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// 1 (Monday) to 7, in the site's time zone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weekdays: Vec<u8>,
    /// Hours of the day, the second exclusive; `[22, 6]` runs over midnight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hours: Option<(u8, u8)>,
    /// Host names the visitor came from.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub referrers: Vec<String>,
    /// Visits before this one, counted in the browser: at least and at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visits: Option<(u32, u32)>,
}

/// What the host knows of a page being drawn, for [`PieceConditions::hold`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageFacts {
    pub device: Device,
    pub language: String,
    pub terms: Vec<String>,
    pub subtype: Option<String>,
    pub signed_in: bool,
    pub roles: Vec<String>,
    /// As [`is_time`] text.
    pub now: String,
    /// In the site's time zone.
    pub weekday: u8,
    pub hour: u8,
    pub referrer: Option<String>,
}

impl PieceConditions {
    pub fn check(&self) -> Checked {
        self.languages
            .iter()
            .try_for_each(|language| check_language(language))?;
        self.terms
            .iter()
            .try_for_each(|term| check_key("a term", term))?;
        check_names("a subtype", &self.subtypes)?;
        check_names("a role", &self.roles)?;
        for referrer in &self.referrers {
            if check_link(&format!("https://{referrer}/")).is_err() || referrer.contains('/') {
                return invalid("a referrer is a host name");
            }
        }
        let lists = [
            &self.languages,
            &self.terms,
            &self.subtypes,
            &self.roles,
            &self.referrers,
        ];
        let times = [&self.from, &self.until];
        let usable = lists.iter().all(|list| list.len() <= 50)
            && self.devices.len() <= 4
            && times.into_iter().flatten().all(|time| is_time(time))
            && self.weekdays.len() <= 7
            && self.weekdays.iter().all(|day| (1..=7).contains(day))
            && self
                .hours
                .is_none_or(|(from, to)| from < 24 && to <= 24 && from != to)
            && self.visits.is_none_or(|(least, most)| least <= most);
        if usable {
            Ok(())
        } else {
            invalid("a condition has an unusable value")
        }
    }

    /// Whether a page showing the piece may be kept for other visitors, as far as these
    /// conditions go.
    pub fn same_for_everyone(&self) -> bool {
        self.devices.is_empty()
            && self.signed_in.is_none()
            && self.roles.is_empty()
            && self.from.is_none()
            && self.until.is_none()
            && self.weekdays.is_empty()
            && self.hours.is_none()
            && self.referrers.is_empty()
    }

    /// Whether everything the host decides holds; `visits` is left to the browser.
    pub fn hold(&self, page: &PageFacts) -> bool {
        let one_of = |wanted: &[String], given: &[String]| {
            wanted.is_empty() || wanted.iter().any(|value| given.contains(value))
        };
        (self.devices.is_empty() || self.devices.contains(&page.device))
            && (self.languages.is_empty() || self.languages.contains(&page.language))
            && one_of(&self.terms, &page.terms)
            && (self.subtypes.is_empty()
                || page
                    .subtype
                    .as_ref()
                    .is_some_and(|s| self.subtypes.contains(s)))
            && self.signed_in.is_none_or(|wanted| wanted == page.signed_in)
            && one_of(&self.roles, &page.roles)
            && self.from.as_ref().is_none_or(|from| *from <= page.now)
            && self.until.as_ref().is_none_or(|until| page.now < *until)
            && (self.weekdays.is_empty() || self.weekdays.contains(&page.weekday))
            && self.hours.is_none_or(|(from, to)| {
                if from < to {
                    (from..to).contains(&page.hour)
                } else {
                    page.hour >= from || page.hour < to
                }
            })
            && (self.referrers.is_empty()
                || page
                    .referrer
                    .as_ref()
                    .is_some_and(|r| self.referrers.contains(r)))
    }
}

// ---------------------------------------------------------------------------------------
// Events

/// A batch of one kind of event; none names a visitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch<T> {
    pub events: Vec<T>,
}

impl<T> Default for Batch<T> {
    fn default() -> Self {
        Self { events: Vec::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interaction {
    View,
    Click,
    Dismiss,
    Submit,
}

/// `piece.interacted`: counted per piece and minute, for the package whose piece it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceInteracted {
    pub at: String,
    pub piece: String,
    /// Where the editor placed it.
    pub placement: String,
    pub interaction: Interaction,
    pub count: u32,
}

/// `page.missing`: a path that answered 404.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMissing {
    pub at: String,
    /// Without its query.
    pub path: String,
    #[serde(default)]
    pub referrer: Option<String>,
    pub count: u32,
}

/// `search.performed`. Words that look like an address, a card or a phone number are left out
/// ([`safe_words`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPerformed {
    pub at: String,
    pub words: String,
    pub results: u32,
    pub page: u32,
    pub language: String,
}

/// `search.chosen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchChosen {
    pub at: String,
    pub words: String,
    pub path: String,
    /// 1 is the first.
    pub position: u32,
}

/// `link.followed`: a short link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkFollowed {
    pub at: String,
    pub path: String,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub campaign: Option<String>,
    pub device: Device,
}

/// `file.served`: a granted file was sent to its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileServed {
    pub at: String,
    /// The [`FileLink::id`].
    pub grant: String,
}

/// `account.created` and `account.signed_in`: the id only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountEvent {
    pub at: String,
    pub account: String,
}

/// The words of a search without those that may name a person: an e-mail address, or five or
/// more digits.
pub fn safe_words(words: &str) -> String {
    // A number written in groups is still one: `0612 345 678`.
    let numeric = |word: &str| {
        word.chars().any(|c| c.is_numeric())
            && word
                .chars()
                .all(|c| c.is_numeric() || "+-().,/".contains(c))
    };
    let words: Vec<&str> = words.split_whitespace().collect();
    let digits = |word: &str| word.chars().filter(|c| c.is_numeric()).count();
    let mut kept = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let mut end = at;
        while end < words.len() && numeric(words[end]) {
            end += 1;
        }
        if end > at {
            if words[at..end]
                .iter()
                .map(|word| digits(word))
                .sum::<usize>()
                < 5
            {
                kept.extend(&words[at..end]);
            }
            at = end;
        } else {
            if !words[at].contains(['@', '＠']) && digits(words[at]) < 5 {
                kept.push(words[at]);
            }
            at += 1;
        }
    }
    kept.join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}

/// One `[[measures]]` entry: something the site's own script counts on its pages, for
/// `page.measured`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub name: String,
    pub what: Measured,
    /// For `clicks`: links whose address starts with this path, or goes to this host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measured {
    Clicks,
    Downloads,
    OutsideLinks,
    Submissions,
    ScrollDepth,
    TimeOnPage,
}

impl Measure {
    pub fn problem(&self) -> Option<&'static str> {
        if !is_name(&self.name) {
            return Some("not a name");
        }
        let usable = |pattern: &String| {
            check_link(pattern).is_ok() || check_link(&format!("https://{pattern}/")).is_ok()
        };
        match (self.what, &self.pattern) {
            (Measured::Clicks, Some(pattern)) if usable(pattern) => None,
            (Measured::Clicks, _) => Some("clicks have a `pattern`: a path or a host"),
            (_, None) => None,
            _ => Some("only clicks have a `pattern`"),
        }
    }
}

/// `page.measured`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMeasured {
    pub at: String,
    pub measure: String,
    pub path: String,
    /// How often; for scroll depth and time on page, the percent and the seconds.
    pub value: u32,
}

// ---------------------------------------------------------------------------------------
// Memory

/// The visitors' side of a [`crate::services::MemoryServices`].
#[derive(Debug, Clone, Default)]
pub struct MemoryVisitors {
    pub uploads: BTreeMap<String, (Upload, Vec<u8>)>,
    pub signals: ClientSignals,
    /// What every request comes from.
    pub address: String,
    /// Settings whose list holds that address.
    pub listed: BTreeSet<String>,
    pub contact: Option<Contact>,
    /// Names by account, and the accounts that may see them.
    pub names: BTreeMap<String, String>,
    pub may_see_accounts: BTreeSet<String>,
    pub guest: Option<String>,
    pub remembered: BTreeSet<String>,
    pub grants: BTreeMap<String, FileGrant>,
    pub consent: Consent,
    pub gate: Vec<GateRule>,
    pub redirects: Vec<RedirectRule>,
    pub short_links: BTreeMap<String, ShortLink>,
    pub files: BTreeMap<String, String>,
    pub sitemap: Vec<SitemapPage>,
    /// What this visitor may see.
    pub cards: Vec<Card>,
    next: u64,
}

impl MemoryVisitors {
    pub fn account_name(&self, account: &str, reader: &str) -> Option<String> {
        let may = self.may_see_accounts.contains(reader);
        self.names.get(account).filter(|_| may).cloned()
    }

    /// Put a file into the holding area, as a form with a `file` input does.
    pub fn upload(&mut self, name: &str, media_type: &str, bytes: &[u8]) -> String {
        self.next += 1;
        let id = format!("upload-{}", self.next);
        let upload = Upload {
            id: id.clone(),
            name: name.to_owned(),
            media_type: media_type.to_owned(),
            bytes: bytes.len() as u64,
            kept: false,
        };
        self.uploads.insert(id.clone(), (upload, bytes.to_vec()));
        id
    }

    fn held(&self, id: &str) -> Checked<&(Upload, Vec<u8>)> {
        let held = self.uploads.get(id);
        held.ok_or_else(|| ServiceError::not_found("no such upload"))
    }

    pub fn info(&self, id: &str) -> Checked<Upload> {
        self.held(id).map(|(upload, _)| upload.clone())
    }

    pub fn read(&self, id: &str, offset: u64, length: u32) -> Checked<Vec<u8>> {
        check_part(length)?;
        let (_, bytes) = self.held(id)?;
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let end = start.saturating_add(length as usize).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }

    pub fn keep(&mut self, id: &str) -> Checked {
        self.held(id)?;
        if let Some((upload, _)) = self.uploads.get_mut(id) {
            upload.kept = true;
        }
        Ok(())
    }

    /// Whether there was one.
    pub fn delete(&mut self, id: &str) -> bool {
        self.uploads.remove(id).is_some()
    }

    pub fn grant(&mut self, grant: FileGrant) -> FileLink {
        self.next += 1;
        let id = format!("grant-{}", self.next);
        self.grants.insert(id.clone(), grant);
        FileLink {
            address: format!("/files/{id}"),
            id,
        }
    }

    pub fn guest(&mut self, create: bool) -> Option<String> {
        if self.guest.is_none() && create {
            self.guest = Some("guest-1".to_owned());
        }
        self.guest.clone()
    }

    /// Empty text takes the file away.
    pub fn set_file(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            self.files.remove(name);
        } else {
            self.files.insert(name.to_owned(), text.to_owned());
        }
    }
}

/// Whether a promoted file may be called `name`.
pub fn check_promotion(name: &str) -> Checked {
    check_file_name(name)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_piece_reads_what_its_page_shows_and_does_without() {
        let asked: PieceAsked = serde_json::from_value(serde_json::json!({
            "name": "related", "settings": { "count": 3 },
            "page": { "kind": "item", "path": "/a", "language": "en", "more": 1,
                      "item": { "type": "content", "id": "1" } }
        }))
        .expect("asked");
        assert_eq!(asked.page.item.expect("an item").id, "1");
        assert_eq!(asked.page.term, None);
        let old = serde_json::json!({ "name": "a", "page": { "kind": "home", "path": "/", "language": "en" } });
        let old: PieceAsked = serde_json::from_value(old).expect("asked");
        assert_eq!(old.page.item, None);
    }

    fn read<T: serde::de::DeserializeOwned>(value: Value) -> Checked<T> {
        serde_json::from_value(value).map_err(|error| ServiceError::invalid(error.to_string()))
    }

    #[test]
    fn gate_rules_are_checked() {
        let check = |rule: Value| {
            read::<GateRule>(rule).and_then(|rule| check_gate(&[rule], "/plugins/gate/"))
        };
        let answer = json!({"show": "teaser", "message": "Members only"});
        for good in [
            json!({"name": "all", "answer": answer}),
            json!({"name": "all", "scope": {"path": "/"}, "answer": answer}),
            json!({"name": "a", "scope": {"path": "/members", "from": "2027-01-01T00:00:00Z"},
                   "roles": ["member"], "password_setting": "code", "private_link": true,
                   "answer": {"show": "page", "path": "/join"}}),
        ] {
            assert_eq!(check(good.clone()), Ok(()), "{good}");
        }
        for bad in [
            json!({"name": "A", "answer": answer}),
            json!({"name": "a", "scope": {"path": "/admin"}, "answer": answer}),
            json!({"name": "a", "scope": {"path": "/Admin/x"}, "answer": answer}),
            json!({"name": "a", "scope": {"path": "https://evil.example"}, "answer": answer}),
            json!({"name": "a", "scope": {"from": "now"}, "answer": answer}),
            json!({"name": "a", "roles": ["a", "a"], "answer": answer}),
            json!({"name": "a", "password": "x", "answer": answer}),
            json!({"name": "a", "answer": {"show": "page", "path": "//evil.example"}}),
            json!({"name": "a", "answer": {"show": "page", "path": "https://evil.example/"}}),
            json!({"name": "a", "answer": {"show": "document", "status": "ok",
                   "document": {"title": "x", "children": []}}}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        let soon = json!({"show": "document", "status": "soon", "document": {"version": 1, "title": "x", "body": []}});
        for good in [
            json!({"name": "a", "answer": {"show": "not_found"}}),
            json!({"name": "a", "answer": answer, "stay": "browser", "kept_out": ["guest"]}),
            json!({"name": "a", "answer": answer, "stay": {"days": 90},
                   "except": [{"path": "/"}, {"path": "/news"}, {"subtype": "event"}]}),
            json!({"name": "a", "scope": {"path": "/members"}, "answer": answer,
                   "except": [{"path": "/members/join", "subtype": "page"}]}),
            json!({"name": "a", "answer": soon, "retry_after": 3600}),
        ] {
            assert_eq!(check(good.clone()), Ok(()), "{good}");
        }
        for bad in [
            json!({"name": "a", "answer": answer, "stay": {"days": 0}}),
            json!({"name": "a", "answer": answer, "stay": {"days": 91}}),
            json!({"name": "a", "answer": answer, "roles": ["a"], "kept_out": ["a"]}),
            json!({"name": "a", "answer": answer, "kept_out": ["A"]}),
            json!({"name": "a", "answer": answer, "except": [{}]}),
            json!({"name": "a", "answer": answer, "except": [{"path": "/admin"}]}),
            json!({"name": "a", "answer": answer, "except": [{"from": "2027-01-01T00:00:00Z"}]}),
            json!({"name": "a", "answer": answer, "except": vec![json!({"path": "/a"}); 21]}),
            json!({"name": "a", "answer": answer, "retry_after": 60}),
            json!({"name": "a", "answer": soon, "retry_after": 0}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        // Only what the rule closes can be left open.
        for path in ["/", "/other", "/members", "/members/", "/membership"] {
            let bad = json!({"name": "a", "scope": {"path": "/members"}, "answer": answer,
                             "except": [{"path": path}]});
            assert!(check(bad).is_err(), "{path}");
        }
        // What a rule of before says is what it said: nothing new is written of it either.
        let rule: GateRule = read(json!({"name": "a", "answer": answer})).expect("valid");
        assert_eq!(rule, GateRule::new("a", rule.answer.clone()));
        let written = serde_json::to_value(&rule).expect("written");
        for new in ["except", "kept_out", "stay", "retry_after"] {
            assert!(written.get(new).is_none(), "{new}");
        }
        assert!(check_gate(&[rule.clone(), rule.clone()], "/plugins/gate/").is_err());
        assert!(check_gate(&vec![rule; MAX_RULES + 1], "/plugins/gate/").is_err());
    }

    #[test]
    fn redirects_stay_on_the_site() {
        let rule = |pattern: &str, kind: PatternKind, target: &str, status: u16| {
            let (pattern, target) = (pattern.to_owned(), target.to_owned());
            RedirectRule {
                pattern,
                kind,
                target,
                status,
            }
            .check()
        };
        use PatternKind::{Exact, Expression, StartsWith};
        rule("/old", Exact, "/new", 301).expect("valid");
        rule("/old/", StartsWith, "/new", 308).expect("valid");
        rule("/old/([a-z]+)", Expression, "/new/$1", 302).expect("valid");
        rule("/gone", Exact, "", 410).expect("valid");
        for (pattern, kind, target, status) in [
            ("old", Exact, "/new", 301),
            ("/old", Exact, "https://evil.example/", 301),
            ("/old", Exact, "//evil.example", 301),
            ("/old", Exact, "/admin", 301),
            ("/admin/x", Exact, "/new", 301),
            ("/old", Exact, "/new", 200),
            ("/old", Exact, "/new", 410),
            ("/old", Exact, "", 301),
            ("/old", Exact, "/a/$1", 301),
            ("/", StartsWith, "/new", 301),
            ("/(.*)", Expression, "/$1", 301),
            ("/(.*)", Expression, "$1", 301),
            ("/(.*)", Expression, "/a/$x", 301),
            ("/(?=a)", Expression, "/a", 301),
            ("/a\n", Expression, "/a", 301),
        ] {
            assert!(
                rule(pattern, kind, target, status).is_err(),
                "{pattern} to {target}"
            );
        }
        assert!(rule(&format!("/{}", "a".repeat(200)), Exact, "/new", 301).is_err());
    }

    #[test]
    fn short_links_and_text_files_are_checked() {
        let link = |path: &str, target: &str, status: u16| {
            let (path, target) = (path.to_owned(), target.to_owned());
            ShortLink {
                path,
                target,
                status,
                sponsored: false,
            }
            .check()
        };
        link("/go/shop", "https://shop.example/a?b=1", 302).expect("valid");
        for (path, target, status) in [
            ("/", "https://shop.example/", 302),
            ("/admin", "https://shop.example/", 302),
            ("/go", "http://shop.example/", 302),
            ("/go", "javascript:alert(1)", 302),
            ("/go", "https://user@shop.example/", 302),
            ("/go", "https://shop.example/", 200),
        ] {
            assert!(link(path, target, status).is_err(), "{path} to {target}");
        }
        check_site_file("llms.txt", "# Site\n\nAbout us").expect("valid");
        check_site_file("robots.txt", "User-agent: *\nDisallow: /cart").expect("valid");
        check_site_file("indexnow", "0123456789abcdef").expect("valid");
        for (name, text) in [
            ("index.html", "x"),
            ("../llms.txt", "x"),
            ("llms.txt", "a\0b"),
            ("indexnow", "a/../../b"),
            ("robots.txt", "User-agent: *\nDISALLOW : / # all"),
            ("robots.txt", "Disallow: /*"),
        ] {
            assert!(check_site_file(name, text).is_err(), "{name}: {text}");
        }
        let large = "x".repeat(MAX_SITE_FILE_BYTES + 1);
        assert_eq!(
            check_site_file("ads.txt", &large).expect_err("large").code,
            "too_large"
        );
    }

    #[test]
    fn pages_for_the_sitemap_are_the_packages_own_paths() {
        let page = |path: &str, changed: Option<&str>| SitemapPage {
            path: path.to_owned(),
            changed: changed.map(str::to_owned),
        };
        let good = [
            page("", None),
            page("items/red-shoes", Some("2027-01-01T00:00:00Z")),
        ];
        check_sitemap(&good).expect("valid");
        for path in [
            "/items",
            "//evil.example",
            "a//b",
            "a/../b",
            "a?b=c",
            "a#b",
            "a%2Fb",
            "a b",
            "a/",
            "a\\b",
        ] {
            assert!(check_sitemap(&[page(path, None)]).is_err(), "{path}");
        }
        assert!(check_sitemap(&[page("a", Some("yesterday"))]).is_err());
        assert!(
            check_sitemap(&[page("a", None), page("a", None)]).is_err(),
            "twice"
        );
        let many: Vec<_> = (0..=MAX_SITEMAP_PAGES)
            .map(|at| page(&at.to_string(), None))
            .collect();
        assert_eq!(
            check_sitemap(&many).expect_err("too many").code,
            "too_large"
        );
    }

    #[test]
    fn grants_end() {
        let now = crate::records::unix_seconds("2027-01-01T00:00:00Z").expect("a time");
        let grant = |until: &str, downloads: u32| {
            let holder = Holder::Account { id: "7".into() };
            let (media, until) = ("m".to_owned(), until.to_owned());
            FileGrant {
                media,
                holder,
                until,
                downloads,
            }
            .check(now)
        };
        grant("2027-02-01T00:00:00Z", 3).expect("valid");
        assert!(grant("2026-12-01T00:00:00Z", 3).is_err());
        assert!(grant("2029-01-01T00:00:00Z", 3).is_err());
        assert!(grant("2027-02-01T00:00:00Z", 0).is_err());
        assert!(grant("2027-02-01T00:00:00Z", 101).is_err());
    }

    #[test]
    fn conditions_hold() {
        let page = PageFacts {
            language: "en".into(),
            now: "2027-01-01T23:00:00Z".into(),
            weekday: 5,
            hour: 23,
            roles: vec!["member".into()],
            signed_in: true,
            ..PageFacts::default()
        };
        let holds = |conditions: Value| {
            let conditions: PieceConditions = read(conditions).expect("readable");
            conditions.check().expect("usable");
            conditions.hold(&page)
        };
        assert!(holds(json!({})));
        assert!(holds(
            json!({"hours": [22, 6], "weekdays": [5], "roles": ["member", "editor"]})
        ));
        assert!(holds(json!({"visits": [3, 5]})), "the browser decides");
        assert!(!holds(json!({"hours": [6, 22]})));
        assert!(!holds(json!({"signed_in": false})));
        assert!(!holds(json!({"roles": ["editor"]})));
        assert!(!holds(json!({"until": "2027-01-01T23:00:00Z"})));
        assert!(!holds(json!({"referrers": ["news.example.com"]})));
        for bad in [
            json!({"weekdays": [0]}),
            json!({"hours": [24, 1]}),
            json!({"from": "today"}),
            json!({"referrers": ["https://a.example/x"]}),
            json!({"visits": [3, 1]}),
        ] {
            let bad: PieceConditions = read(bad).expect("readable");
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn searches_name_nobody() {
        assert_eq!(safe_words("opening hours 2027"), "opening hours 2027");
        assert_eq!(safe_words("mail ann@example.org now"), "mail now");
        assert_eq!(safe_words("call +31 6 1234 5678 now"), "call now");
        assert_eq!(safe_words("card 4111-1111-1111-1111"), "card");
        assert_eq!(safe_words("order AB123456"), "order");
    }

    #[test]
    fn measures_are_checked() {
        let measure = |what: Measured, pattern: Option<&str>| {
            let (name, pattern) = ("m".to_owned(), pattern.map(str::to_owned));
            Measure {
                name,
                what,
                pattern,
            }
            .problem()
        };
        assert_eq!(measure(Measured::Clicks, Some("/go/")), None);
        assert_eq!(measure(Measured::Clicks, Some("shop.example")), None);
        assert_eq!(measure(Measured::ScrollDepth, None), None);
        assert!(measure(Measured::Clicks, None).is_some());
        assert!(measure(Measured::Clicks, Some("javascript:x")).is_some());
        assert!(measure(Measured::Downloads, Some("/x")).is_some());
    }
}
