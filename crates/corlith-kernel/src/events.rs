//! Operational events: a bounded, queryable store of what operators should know about —
//! warnings and errors, failed and dead jobs (mail among them), plugin faults, throttled
//! sign-ins — written through one API ([`EventLog::record`]) and shown on the admin's events
//! page (`events.view`, restricted).
//!
//! * **Not the audit log.** Authority changes (who changed what they may do) are recorded,
//!   hash-chained, by the authority gate; the events page links to it and stores none of them.
//! * **Nothing secret is stored.** A message is untrusted text (plugins and visitors influence
//!   it): every stored string goes through [`redact`] — control and invisible formatting
//!   characters removed; credentials, tokens, session ids, keys and signatures given as
//!   `name=value` or `Bearer …`, a URL's user and password, mail addresses and long opaque
//!   strings replaced — and is bounded ([`MAX_MESSAGE_CHARS`], [`MAX_DETAIL_KEYS`],
//!   [`MAX_DETAIL_CHARS`]). Request bodies are never recorded; details are a flat map of
//!   strings. The frontend renders every stored string as text.
//! * **Bounded, and a flood displaces only itself** (sixteenth review G6). At most
//!   [`PER_KEY_PER_MINUTE`] records per source, code and (for captured logs) call site, and
//!   [`PER_MINUTE`] warnings and [`ERRORS_PER_MINUTE`] errors in all, per minute and process;
//!   what is held back is counted into one summary record. The hourly prune keeps at most
//!   [`MAX_ROWS`] records of each source, none older than [`MAX_AGE`].
//! * **Not the security record.** Visitors can make some sources say a lot; the bounds keep
//!   that from displacing other records, but the audit log (and the process's own log output)
//!   is what an investigation relies on.
//! * **Captured from the logs.** [`CaptureLayer`] (installed by the command line's logging)
//!   keeps warnings and errors of Corlith's own crates — their message and an allow-list of
//!   fields ([`CAPTURED_FIELDS`]), never other fields — in a queue bounded per severity and per
//!   call site (what is dropped is counted per call site) that a running server drains into
//!   the store ([`drain_captured`]).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_core::{Error, HookBus, Permission, Result, handler_fn, msg};
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query};
use corlith_db::{Db, Timestamp};
use corlith_jobs::{Every, Job, JobError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::module::{Module, Registrar};

/// The module's name (reserved).
pub const EVENTS_MODULE: &str = "events";
/// See the events page (restricted).
pub const EVENTS_VIEW: &str = "events.view";
/// The table.
pub const TABLE: &str = "event_log";
/// Most characters of a message.
pub const MAX_MESSAGE_CHARS: usize = 1000;
/// Most entries of a record's details.
pub const MAX_DETAIL_KEYS: usize = 16;
/// Most characters of one detail value.
pub const MAX_DETAIL_CHARS: usize = 500;
/// Records kept at most per source (sources are Corlith's own: its crates, `jobs`, `mail`):
/// what visitors can make one source say never evicts another's records (sixteenth review G6).
pub const MAX_ROWS: u64 = 10_000;
/// Records older than this are pruned.
pub const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Records per source and code a minute, per process; more are counted into a summary.
pub const PER_KEY_PER_MINUTE: u32 = 30;
/// Records a minute in all, per process.
pub const PER_MINUTE: u32 = 600;
/// Errors have a budget of their own beside [`PER_MINUTE`]: no volume of warnings (which
/// visitors can cause) holds one back (sixteenth review G6).
pub const ERRORS_PER_MINUTE: u32 = 300;
/// Captured log events waiting to be stored, at most (older ones are dropped and counted).
pub const MAX_CAPTURED: usize = 1000;
/// Captured errors waiting for the store, beside [`MAX_CAPTURED`] warnings.
pub const MAX_CAPTURED_ERRORS: usize = 500;
/// Captured records of one origin (source, code and call site) waiting for the store: a
/// flood from one call site fills its own share only (sixteenth review G6).
pub const MAX_CAPTURED_PER_KEY: u32 = 50;
/// The fields of a log event that are kept (every other field is dropped unread).
pub const CAPTURED_FIELDS: [&str; 14] = [
    "error",
    "reason",
    "plugin",
    "module",
    "provider",
    "job_type",
    "queue",
    "attempt",
    "faults",
    "hook",
    "subtype",
    "entity_type",
    "document",
    "status",
];

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

const EVENTS_TABLE: Table = Table::new(TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("at", Type::Timestamp),
        Column::new("severity", text(8)),
        Column::new("source", text(32)),
        Column::new("code", text(64)),
        Column::new("message", Type::Text { max: None }),
        Column::new("detail", Type::Json),
    ])
    .primary_key(&["id"]);

/// The module's schema.
pub const MIGRATIONS: &[Migration] = &[Migration::new(
    EVENTS_MODULE,
    "0001_event_log",
    &[
        Step::CreateTable(EVENTS_TABLE),
        Step::CreateIndex(Index::new("event_log_at_idx", TABLE, &["at"])),
        Step::CreateIndex(Index::new("event_log_source_idx", TABLE, &["source", "at"])),
        Step::CreateIndex(Index::new(
            "event_log_severity_idx",
            TABLE,
            &["severity", "at"],
        )),
    ],
)];

// ---------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------

/// How serious an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub const ALL: [Severity; 3] = [Severity::Info, Severity::Warning, Severity::Error];

    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|severity| severity.as_str() == text)
    }
}

/// One event to record (see the module documentation for what is kept of it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub severity: Severity,
    /// Where it comes from: `jobs`, `mail`, `plugin`, `auth`, a crate's short name.
    pub source: String,
    /// What happened, as a stable machine-readable name (`job.dead`, `sign_in.throttled`).
    pub code: String,
    pub message: String,
    pub detail: BTreeMap<String, String>,
}

impl Event {
    pub fn new(
        severity: Severity,
        source: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            source: source.into(),
            code: code.into(),
            message: message.into(),
            detail: BTreeMap::new(),
        }
    }

    pub fn warning(
        source: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(Severity::Warning, source, code, message)
    }

    pub fn error(
        source: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(Severity::Error, source, code, message)
    }

    /// A detail (kept redacted and bounded).
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.detail.insert(key.into(), value.into());
        self
    }

    /// The event as stored: names cut to their alphabet, every string redacted and bounded.
    pub fn cleaned(&self) -> Self {
        let name = |text: &str, max: usize| -> String {
            let kept: String = text
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
                .take(max)
                .collect::<String>()
                .to_ascii_lowercase();
            if kept.is_empty() {
                "unknown".to_owned()
            } else {
                kept
            }
        };
        let detail = self
            .detail
            .iter()
            .take(MAX_DETAIL_KEYS)
            .map(|(key, value)| {
                // A detail named like a secret keeps its name only.
                let mut value = if secret_name(key) {
                    "[redacted]".to_owned()
                } else {
                    redact(value)
                };
                if value.chars().count() > MAX_DETAIL_CHARS {
                    value = value.chars().take(MAX_DETAIL_CHARS).collect::<String>() + "…";
                }
                (name(key, 32), value)
            })
            .collect();
        let mut message = redact(&self.message);
        if message.chars().count() > MAX_MESSAGE_CHARS {
            message = message.chars().take(MAX_MESSAGE_CHARS).collect::<String>() + "…";
        }
        Self {
            severity: self.severity,
            source: name(&self.source, 32),
            code: name(&self.code, 64),
            message,
            detail,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------------------

/// Names whose `name=value` / `name: value` values are never kept (lower case; a name that
/// ends in one of them counts too: `x_api_key`, `access_token`).
const SECRET_NAMES: [&str; 22] = [
    "password",
    "pwd",
    "pw",
    "passphrase",
    "pin",
    "passwd",
    "pass",
    "secret",
    "token",
    "key",
    "apikey",
    "session",
    "sid",
    "cookie",
    "authorization",
    "auth",
    "signature",
    "sig",
    "code",
    "codes",
    "credential",
    "otp",
];
/// The shortest run of letters and digits (with `+/=_-`) taken for an opaque value.
const OPAQUE_RUN: usize = 24;
/// The shortest run taken for an opaque value when it mixes at least two of lower case, upper
/// case and digits: session ids (22 characters) and other short tokens (sixteenth review G18).
const MIXED_RUN: usize = 16;
/// The symbols of recovery and enrolment codes (`corlith_auth`'s recovery alphabet).
const CODE_SYMBOLS: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Whether `c` is a control character or one a reader does not see, which could disguise text or
/// carry some past them ([`corlith_i18n::catalogue::unseen_char`], the one list: every format
/// character, everything Unicode calls default-ignorable, blanks; seventy-fifth review BP9).
pub(crate) fn invisible(c: char) -> bool {
    c.is_control() || corlith_i18n::catalogue::unseen_char(c)
}

/// `text` as one paragraph with nothing in it that is not seen: every control character a space,
/// every [`invisible`] one gone, runs of space one space.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !invisible(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_uuid(text: &str) -> bool {
    Uuid::try_parse(text).is_ok() && text.len() == 36
}

fn opaque_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-' | '.' | '~' | '%')
}

/// `word` (a run of [`opaque_char`]s) without what looks secret in it.
fn redact_word(word: &str) -> String {
    // A mail address.
    if let Some((local, domain)) = word.split_once('@')
        && !local.is_empty()
        && domain.contains('.')
        && !local.contains("://")
    {
        return "[address]".to_owned();
    }
    let has_letter = word.chars().any(|c| c.is_ascii_alphabetic());
    let has_digit = word.chars().any(|c| c.is_ascii_digit());
    if word.len() >= OPAQUE_RUN && has_letter && has_digit && !is_uuid(word) {
        return "[redacted]".to_owned();
    }
    let classes = [
        word.chars().any(|c| c.is_ascii_lowercase()),
        word.chars().any(|c| c.is_ascii_uppercase()),
        has_digit,
    ]
    .into_iter()
    .filter(|class| *class)
    .count();
    if (word.len() >= MIXED_RUN && classes >= 2 && !is_uuid(word))
        || is_code(word)
        // Six to eight digits: one-time codes, PINs (seventeenth review H17).
        || ((6..=8).contains(&word.len()) && word.chars().all(|c| c.is_ascii_digit()))
    {
        return "[redacted]".to_owned();
    }
    word.to_owned()
}

/// Whether `word` has the shape of a recovery or enrolment code: sixteen code symbols, in
/// groups of four joined by hyphens or not.
fn is_code(word: &str) -> bool {
    let compact: String = word.chars().filter(|c| *c != '-').collect();
    let grouped = word.len() == 19
        && word
            .char_indices()
            .all(|(index, c)| (index % 5 == 4) == (c == '-'));
    (compact.len() == 16 && (grouped || compact.len() == word.len()))
        && compact
            .chars()
            .all(|c| CODE_SYMBOLS.contains(c.to_ascii_uppercase()))
}

/// `text` with the value after every name of a secret replaced, whatever separates them:
/// `name=value`, `name: value`, `name = value`, `"name":"value"`, a quoted value of several
/// words, and `Authorization: Bearer x` (the scheme kept, its credential not).
fn redact_named_values(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    while index < chars.len() {
        if !is_name(chars[index]) || (index > 0 && is_name(chars[index - 1])) {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && is_name(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        out.push_str(&name);
        if !secret_name(&name) {
            continue;
        }
        // An optional closing quote, spaces, the separator, spaces.
        let mut at = index;
        if at < chars.len() && matches!(chars[at], '"' | '\'') {
            at += 1;
        }
        while at < chars.len() && chars[at] == ' ' {
            at += 1;
        }
        if at >= chars.len() || !matches!(chars[at], ':' | '=') {
            continue;
        }
        at += 1;
        // `://` is a URL's scheme, not a value.
        if chars.get(at) == Some(&'/') {
            continue;
        }
        while at < chars.len() && chars[at] == ' ' {
            at += 1;
        }
        out.extend(&chars[index..at]);
        index = at;
        let Some(&first) = chars.get(index) else {
            break;
        };
        if matches!(first, '"' | '\'') {
            let close = chars[index + 1..]
                .iter()
                .position(|c| *c == first)
                .map_or(chars.len(), |offset| index + 1 + offset);
            out.push(first);
            out.push_str("[redacted]");
            index = close;
            continue;
        }
        let end = chars[index..]
            .iter()
            .position(|c| c.is_whitespace() || matches!(c, ',' | '&' | ';' | '}' | ')' | ']'))
            .map_or(chars.len(), |offset| index + offset);
        let value: String = chars[index..end].iter().collect();
        index = end;
        if matches!(value.to_ascii_lowercase().as_str(), "bearer" | "basic") {
            // The scheme is kept; the credential after it is not.
            out.push_str(&value);
            while index < chars.len() && chars[index].is_whitespace() {
                out.push(chars[index]);
                index += 1;
            }
            while index < chars.len() && !chars[index].is_whitespace() {
                index += 1;
            }
        }
        out.push_str("[redacted]");
    }
    out
}

/// Whether `name` (lower case) names a secret.
fn secret_name(name: &str) -> bool {
    let name = name.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let lower = name.to_ascii_lowercase();
    // A camelCase name counts by its last words too (`userPass`, `dbPassword`: seventeenth
    // review H17).
    let camel_tails = name
        .char_indices()
        .zip(name.chars().skip(1))
        .filter(|((_, before), after)| {
            (before.is_ascii_lowercase() || before.is_ascii_digit()) && after.is_ascii_uppercase()
        })
        .map(|((at, before), _)| lower[at + before.len_utf8()..].to_owned());
    SECRET_NAMES.iter().any(|secret| {
        lower == *secret
            || lower.ends_with(&format!("_{secret}"))
            || lower.ends_with(&format!("-{secret}"))
            || (secret.len() >= 5 && lower.ends_with(secret))
    }) || camel_tails
        .into_iter()
        .any(|tail| SECRET_NAMES.contains(&tail.as_str()))
}

/// `text` safe to store and show (see the module documentation): no control or invisible
/// characters, whitespace collapsed, secrets replaced.
pub fn redact(text: &str) -> String {
    let visible: String = text
        .chars()
        .map(|c| {
            if c == '\n' || c == '\t' || c == '\r' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !invisible(*c))
        .collect();
    // A URL's user and password.
    let mut without_userinfo = String::with_capacity(visible.len());
    let mut rest = visible.as_str();
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        without_userinfo.push_str(head);
        // A password may hold `/`, `?` or `#`: everything up to the last `@` before the end
        // of the address is user information (sixteenth review G18).
        let word_end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let authority_end = match tail[..word_end].rfind('@') {
            Some(at) => {
                without_userinfo.push_str("[redacted]@");
                at + 1
            }
            None => 0,
        };
        let host_end = tail[authority_end..word_end]
            .find(['/', '?', '#'])
            .map_or(word_end, |offset| authority_end + offset);
        without_userinfo.push_str(&tail[authority_end..host_end]);
        rest = &tail[host_end..];
    }
    without_userinfo.push_str(rest);
    let without_userinfo = redact_named_values(&without_userinfo);
    // Word by word: `Bearer x`, `name=value`, `name: value`, addresses, opaque runs.
    let mut out: Vec<String> = Vec::new();
    let mut hide_next = false;
    for token in without_userinfo.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if hide_next {
            // `Authorization: Bearer x`: the scheme is kept, its credential is not.
            if lower == "bearer" || lower == "basic" {
                out.push(token.to_owned());
            } else {
                out.push("[redacted]".to_owned());
                hide_next = false;
            }
            continue;
        }
        if lower == "bearer" || lower == "basic" {
            out.push(token.to_owned());
            hide_next = true;
            continue;
        }
        if let Some(name) = lower.strip_suffix(':')
            && secret_name(name)
        {
            out.push(token.to_owned());
            hide_next = true;
            continue;
        }
        // `user:password@host` without a scheme.
        if let Some((user, host)) = token.split_once('@')
            && let Some((name, secret)) = user.split_once(':')
            && !name.is_empty()
            && !secret.is_empty()
            && !host.is_empty()
            && !name.contains('/')
        {
            out.push(format!("{name}:[redacted]@{}", redact_word(host)));
            continue;
        }
        // `name=value` pairs, also inside query strings (`a=1&token=x`).
        let mut word = String::new();
        for (index, pair) in token.split('&').enumerate() {
            if index > 0 {
                word.push('&');
            }
            match pair.split_once('=') {
                Some((name, _)) if secret_name(name) => {
                    word.push_str(name);
                    word.push_str("=[redacted]");
                }
                _ => word.push_str(pair),
            }
        }
        // Then each run of opaque characters on its own.
        let mut cleaned = String::with_capacity(word.len());
        let mut run = String::new();
        for c in word.chars() {
            if opaque_char(c) || c == '@' {
                run.push(c);
            } else {
                cleaned.push_str(&redact_word(&run));
                run.clear();
                cleaned.push(c);
            }
        }
        cleaned.push_str(&redact_word(&run));
        out.push(cleaned);
    }
    out.join(" ")
}

// ---------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------

/// Per-process admission of records (see the module documentation).
#[derive(Debug, Default)]
struct Flood {
    window: Option<Instant>,
    total: u32,
    /// Errors stored in the window (their own budget, [`ERRORS_PER_MINUTE`]).
    errors: u32,
    keys: HashMap<(String, String), u32>,
    /// Held back in the current window, per source and code.
    held: BTreeMap<(String, String), u64>,
}

/// What [`Flood::admit`] decided.
enum Admission {
    Store,
    /// Store, after a summary of what the window before held back.
    StoreAfter(BTreeMap<(String, String), u64>),
    Hold,
}

impl Flood {
    fn admit(&mut self, key: &(String, String), severity: Severity, now: Instant) -> Admission {
        let fresh = self
            .window
            .is_none_or(|start| now.saturating_duration_since(start) >= Duration::from_secs(60));
        let mut held = BTreeMap::new();
        if fresh {
            self.window = Some(now);
            self.total = 0;
            self.errors = 0;
            self.keys.clear();
            held = std::mem::take(&mut self.held);
        }
        let (spent, budget) = match severity {
            Severity::Error => (&mut self.errors, ERRORS_PER_MINUTE),
            _ => (&mut self.total, PER_MINUTE),
        };
        let count = self.keys.entry(key.clone()).or_default();
        if *count >= PER_KEY_PER_MINUTE || *spent >= budget {
            *self.held.entry(key.clone()).or_default() += 1;
            return Admission::Hold;
        }
        *count += 1;
        *spent += 1;
        if held.is_empty() {
            Admission::Store
        } else {
            Admission::StoreAfter(held)
        }
    }
}

/// The code an event is admitted under: its code, and for a record captured from the logs the
/// call site it was logged at (`log@corlith_http::csrf:92`), so one crate's warnings of one
/// kind never use up the share of its others (sixteenth review G6).
fn flood_code(event: &Event) -> String {
    match (event.detail.get("target"), event.detail.get("line")) {
        (Some(target), Some(line)) => format!("{}@{target}:{line}", event.code),
        (Some(target), None) => format!("{}@{target}", event.code),
        _ => event.code.clone(),
    }
}

/// A stored record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredEvent {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    pub severity: Severity,
    pub source: String,
    pub code: String,
    pub message: String,
    pub detail: BTreeMap<String, String>,
}

/// What the events page asks for.
#[derive(Debug, Clone, Default)]
pub struct EventQuery {
    pub severity: Option<Severity>,
    pub source: Option<String>,
    /// Only records at or after this time.
    pub since: Option<DateTime<Utc>>,
    /// Only records before this time.
    pub until: Option<DateTime<Utc>>,
    /// Case-insensitive text in the message or the code.
    pub text: Option<String>,
    pub limit: u64,
    pub offset: u64,
}

/// One page of records, newest first, and how many match.
#[derive(Debug, Clone, Serialize)]
pub struct EventPage {
    pub items: Vec<StoredEvent>,
    pub total: u64,
}

type EventRow = (Uuid, Timestamp, String, String, String, String, Value);

fn decode(row: EventRow) -> StoredEvent {
    let (id, at, severity, source, code, message, detail) = row;
    StoredEvent {
        id,
        at: at.as_datetime(),
        severity: Severity::parse(&severity).unwrap_or(Severity::Error),
        source,
        code,
        message,
        detail: serde_json::from_value(detail).unwrap_or_default(),
    }
}

/// The store of operational events (see the module documentation).
#[derive(Debug, Clone)]
pub struct EventLog {
    db: Db,
    flood: Arc<Mutex<Flood>>,
}

impl EventLog {
    pub(crate) fn new(db: Db) -> Self {
        Self {
            db,
            flood: Arc::new(Mutex::new(Flood::default())),
        }
    }

    /// Record `event` (cleaned: [`Event::cleaned`]) unless this process has recorded too many
    /// like it this minute. Never fails its caller: a record that cannot be written is only
    /// logged (at a level the capture does not take, so it cannot loop).
    pub async fn record(&self, event: Event) {
        let event = event.cleaned();
        let key = (event.source.clone(), flood_code(&event));
        let admission = self
            .flood
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .admit(&key, event.severity, Instant::now());
        let held = match admission {
            Admission::Hold => return,
            Admission::Store => BTreeMap::new(),
            Admission::StoreAfter(held) => held,
        };
        for ((source, code), count) in held {
            let summary = Event::warning(
                source.clone(),
                "events.held_back",
                format!("{count} more `{code}` event(s) were held back in one minute"),
            )
            .with("code", code)
            .with("count", count.to_string())
            .cleaned();
            self.write(&summary).await;
        }
        self.write(&event).await;
    }

    async fn write(&self, event: &Event) {
        let detail = serde_json::to_value(&event.detail).unwrap_or_else(|_| json!({}));
        let insert = Query::insert()
            .into_table(TABLE)
            .columns([
                "id", "at", "severity", "source", "code", "message", "detail",
            ])
            .values([
                Uuid::now_v7().into(),
                Timestamp::now().into(),
                event.severity.as_str().into(),
                event.source.as_str().into(),
                event.code.as_str().into(),
                event.message.as_str().into(),
                detail.into(),
            ])
            .map(|insert| insert.to_owned());
        let written = match insert {
            Ok(insert) => self.db.execute(&insert).await.map(drop),
            Err(error) => Err(Error::internal(error)),
        };
        if let Err(error) = written {
            tracing::debug!(%error, "an operational event could not be stored");
        }
    }

    fn filter(&self, query: &EventQuery) -> Result<Vec<Expr>> {
        let mut conditions = Vec::new();
        if let Some(severity) = query.severity {
            conditions.push(Expr::col("severity").eq(severity.as_str()));
        }
        if let Some(source) = &query.source {
            conditions.push(Expr::col("source").eq(source.as_str()));
        }
        if let Some(since) = query.since {
            conditions.push(Expr::col("at").gte(Timestamp::saturating(since)));
        }
        if let Some(until) = query.until {
            conditions.push(Expr::col("at").lt(Timestamp::saturating(until)));
        }
        if let Some(text) = query
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            let text: String = text.chars().take(100).collect::<String>().to_lowercase();
            let like = |column: &str| {
                Func::lower(Expr::col(column.to_owned())).like(
                    corlith_db::sea_query::LikeExpr::new(format!("%{}%", escape_like(&text)))
                        .escape('\\'),
                )
            };
            conditions.push(like("message").or(like("code")));
        }
        Ok(conditions)
    }

    /// One page of records matching `query`, newest first.
    pub async fn list(&self, query: &EventQuery) -> Result<EventPage> {
        let conditions = self.filter(query)?;
        let mut select = Query::select()
            .columns([
                "id", "at", "severity", "source", "code", "message", "detail",
            ])
            .from(TABLE)
            .order_by("at", Order::Desc)
            .order_by("id", Order::Desc)
            .limit(query.limit.clamp(1, 200))
            .offset(query.offset)
            .to_owned();
        let mut count = Query::select()
            .expr(Func::count(Expr::col("id")))
            .from(TABLE)
            .to_owned();
        for condition in conditions {
            select.and_where(condition.clone());
            count.and_where(condition);
        }
        let rows: Vec<EventRow> = self.db.fetch_all(&select).await?;
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(EventPage {
            items: rows.into_iter().map(decode).collect(),
            total: u64::try_from(total).unwrap_or_default(),
        })
    }

    /// Record `id`, if it is stored.
    pub async fn get(&self, id: Uuid) -> Result<Option<StoredEvent>> {
        let row: Option<EventRow> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns([
                        "id", "at", "severity", "source", "code", "message", "detail",
                    ])
                    .from(TABLE)
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?;
        Ok(row.map(decode))
    }

    /// The sources that have records (for the page's filter), at most 100.
    pub async fn sources(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("source")
                    .from(TABLE)
                    .order_by("source", Order::Asc)
                    .limit(100)
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(source,)| source).collect())
    }

    /// Delete records older than `max_age`, then all but the newest `max_rows` of each source.
    /// Returns how many were deleted.
    pub async fn prune(&self, max_age: Duration, max_rows: u64) -> Result<u64> {
        let cutoff =
            Utc::now() - chrono::Duration::from_std(max_age).unwrap_or(chrono::Duration::days(30));
        let mut deleted = self
            .db
            .execute(
                &Query::delete()
                    .from_table(TABLE)
                    .and_where(Expr::col("at").lt(Timestamp::saturating(cutoff)))
                    .to_owned(),
            )
            .await?;
        // Each source keeps its newest records on its own: a flood one source's records make
        // (visitors can make some say a lot) evicts none of another's (G6). Sources are
        // Corlith's own (its crates, jobs, mail), so their number is bounded.
        let sources: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("source")
                    .from(TABLE)
                    .to_owned(),
            )
            .await?;
        for (source,) in sources {
            deleted += self.prune_source(&source, max_rows).await?;
        }
        Ok(deleted)
    }

    /// Delete all but the newest `max_rows` records of `source`.
    async fn prune_source(&self, source: &str, max_rows: u64) -> Result<u64> {
        // The newest record past the bound: it and everything older go.
        let edge: Option<(Timestamp, Uuid)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["at", "id"])
                    .from(TABLE)
                    .and_where(Expr::col("source").eq(source))
                    .order_by("at", Order::Desc)
                    .order_by("id", Order::Desc)
                    .limit(1)
                    .offset(max_rows)
                    .to_owned(),
            )
            .await?;
        let Some((at, id)) = edge else {
            return Ok(0);
        };
        self.db
            .execute(
                &Query::delete()
                    .from_table(TABLE)
                    .and_where(Expr::col("source").eq(source))
                    .and_where(
                        Expr::col("at")
                            .lt(at)
                            .or(Expr::col("at").eq(at).and(Expr::col("id").lte(id))),
                    )
                    .to_owned(),
            )
            .await
    }
}

/// `text` with `%`, `_` and `\` escaped for a `LIKE … ESCAPE '\'` pattern.
fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------------------

/// Record failed and dead jobs (`job.failed`, `job.dead`; mail jobs under the source `mail`).
pub(crate) fn register_hooks(hooks: &HookBus, log: &EventLog) {
    for (hook, severity, what) in [
        (
            corlith_jobs::hooks::FAILED,
            Severity::Warning,
            "failed; it will be retried",
        ),
        (
            corlith_jobs::hooks::DEAD,
            Severity::Error,
            "failed for good (no attempts left, or a permanent failure)",
        ),
    ] {
        let log = log.clone();
        hooks.register(
            hook,
            EVENTS_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let log = log.clone();
                async move {
                    let job_type = payload["job_type"].as_str().unwrap_or("unknown").to_owned();
                    let source = if job_type.starts_with("mail.") {
                        "mail"
                    } else {
                        "jobs"
                    };
                    let field = |name: &str| match &payload[name] {
                        Value::String(text) => text.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    let mut event = Event::new(
                        severity,
                        source,
                        hook,
                        format!("A `{job_type}` job {what}."),
                    )
                    .with("job_type", job_type.clone())
                    .with("queue", field("queue"))
                    .with("attempt", field("attempt"))
                    .with("job", field("id"))
                    .with("error", field("error"));
                    if hook == corlith_jobs::hooks::FAILED {
                        event = event.with("retry_at", field("retry_at"));
                    }
                    log.record(event).await;
                    Ok(Value::Null)
                }
            }),
        );
    }
}

/// The network of `ip` as an operator may see it: the IPv4 /24 or IPv6 /48 (never the
/// address itself).
pub fn network_of(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => network_of(std::net::IpAddr::V4(v4)),
            None => {
                let [a, b, c, ..] = v6.segments();
                format!("{a:x}:{b:x}:{c:x}::/48")
            }
        },
    }
}

// ---------------------------------------------------------------------------------------
// Capturing the logs
// ---------------------------------------------------------------------------------------

/// What the log capture holds until the next drain. Errors wait apart from warnings, and each
/// origin (source, code and call site) fills at most [`MAX_CAPTURED_PER_KEY`] places: a flood
/// from one place — such as the warnings any visitor can cause — drops its own newest records,
/// counted per origin, and never another's (sixteenth review G6).
#[derive(Debug, Default)]
struct Captured {
    errors: VecDeque<Event>,
    warnings: VecDeque<Event>,
    per_key: BTreeMap<(String, String), u32>,
    dropped: BTreeMap<(String, String), u64>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            errors: VecDeque::new(),
            warnings: VecDeque::new(),
            per_key: BTreeMap::new(),
            dropped: BTreeMap::new(),
        }
    }

    fn push(&mut self, event: Event) {
        let key = (event.source.clone(), flood_code(&event));
        let (queue, max) = match event.severity {
            Severity::Error => (&mut self.errors, MAX_CAPTURED_ERRORS),
            _ => (&mut self.warnings, MAX_CAPTURED),
        };
        let queued = self.per_key.entry(key.clone()).or_default();
        if *queued >= MAX_CAPTURED_PER_KEY || queue.len() >= max {
            *self.dropped.entry(key).or_default() += 1;
            return;
        }
        *queued += 1;
        queue.push_back(event);
    }

    /// Everything held (errors first) and what was dropped, emptying it.
    fn take(&mut self) -> (Vec<Event>, BTreeMap<(String, String), u64>) {
        let mut events: Vec<Event> = std::mem::take(&mut self.errors).into();
        events.extend(std::mem::take(&mut self.warnings));
        self.per_key.clear();
        (events, std::mem::take(&mut self.dropped))
    }
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

/// A `tracing` layer keeping warnings and errors of Corlith's own crates (see the module
/// documentation): their message and the [`CAPTURED_FIELDS`] only.
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureLayer;

/// Collects a log event's message and allowed fields.
#[derive(Default)]
struct Fields {
    message: String,
    kept: BTreeMap<String, String>,
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.keep(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" || CAPTURED_FIELDS.contains(&field.name()) {
            self.keep(field.name(), format!("{value:?}"));
        }
    }
}

impl Fields {
    fn keep(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = value;
        } else if CAPTURED_FIELDS.contains(&name) {
            self.kept.insert(name.to_owned(), value);
        }
    }
}

/// The source of a log target: `corlith_plugin::guard` → `plugin`.
fn source_of(target: &str) -> String {
    let krate = target.split("::").next().unwrap_or(target);
    krate.strip_prefix("corlith_").unwrap_or(krate).to_owned()
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _context: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let metadata = event.metadata();
        let severity = match *metadata.level() {
            tracing::Level::ERROR => Severity::Error,
            tracing::Level::WARN => Severity::Warning,
            _ => return,
        };
        let target = metadata.target();
        // Corlith's own crates only, and never this module's own messages.
        if !target.starts_with("corlith") || target.starts_with(module_path!()) {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = Event::new(severity, source_of(target), "log", fields.message);
        captured.detail = fields.kept;
        captured
            .detail
            .insert("target".to_owned(), target.to_owned());
        if let Some(line) = metadata.line() {
            captured.detail.insert("line".to_owned(), line.to_string());
        }
        capture(captured);
    }
}

/// Queue `event` for the store (bounded per severity and per origin; see [`Captured`]).
fn capture(event: Event) {
    CAPTURED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event.cleaned());
}

/// Store what was captured from the logs since the last call; returns how many.
pub async fn drain_captured(log: &EventLog) -> usize {
    let (events, dropped) = CAPTURED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    for ((source, origin), count) in dropped {
        log.record(
            Event::warning(
                source,
                "events.dropped",
                format!("{count} logged warning(s) or error(s) from `{origin}` were dropped before they could be stored"),
            )
            .with("origin", origin)
            .with("count", count.to_string()),
        )
        .await;
    }
    let count = events.len();
    for event in events {
        log.record(event).await;
    }
    count
}

/// Drain the captured log events into `ctx`'s store every few seconds while the application
/// lives (the command line's `serve` and `jobs work` run it).
pub async fn drain_loop(ctx: crate::context::WeakContext) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    loop {
        interval.tick().await;
        let Some(ctx) = ctx.upgrade() else {
            return;
        };
        drain_captured(&ctx.events).await;
    }
}

// ---------------------------------------------------------------------------------------
// The module
// ---------------------------------------------------------------------------------------

/// Prune the store (hourly).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PruneEvents {}

impl Job for PruneEvents {
    const TYPE: &'static str = "events.prune";
}

/// The module: permission, schema, the prune schedule.
#[derive(Debug, Clone, Copy, Default)]
pub struct EventsModule;

#[async_trait]
impl Module for EventsModule {
    fn name(&self) -> &'static str {
        EVENTS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM, crate::jobs::JOBS_MODULE]
    }

    fn migrations(&self) -> &'static [Migration] {
        MIGRATIONS
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<PruneEvents, _, _>(|_job, _context, app: AppContext| async move {
            app.events
                .prune(MAX_AGE, MAX_ROWS)
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
        if let Ok(hourly) = Every::interval(Duration::from_secs(3600)) {
            registrar.schedule(PruneEvents::TYPE, hourly, PruneEvents::default());
        }
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(EVENTS_MODULE, EVENTS_VIEW, msg!("kernel-events-permission"))
            .description(msg!("kernel-events-permission-description"))
            .restricted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BP9: by Unicode's own data, not by a list: every control and format character and every
    /// default-ignorable code point is taken out of a text, and what is written stays.
    #[test]
    fn nothing_unseen_is_left_in_a_plain_text() {
        use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
        let categories = icu_properties::CodePointMapData::<GeneralCategory>::new();
        let ignorable = icu_properties::CodePointSetData::new::<DefaultIgnorableCodePoint>();
        let mut unseen = 0;
        for c in '\0'..=char::MAX {
            let hidden = matches!(
                categories.get(c),
                GeneralCategory::Control | GeneralCategory::Format
            ) || ignorable.contains(c);
            if hidden {
                unseen += 1;
                // A control character may be a line's end: it parts words.
                let left = if c.is_control() { "a b" } else { "ab" };
                assert_eq!(plain(&format!("a{c}b")), left, "U+{:04X}", u32::from(c));
            }
        }
        assert!(unseen > 4_000, "{unseen}");
        assert_eq!(
            plain(" Ein  \n Übergang\u{0301}, 日本 – ok? "),
            "Ein Übergang\u{0301}, 日本 – ok?"
        );
    }

    #[test]
    fn secrets_never_survive_redaction() {
        let cases = [
            ("login failed: password=hunter2 for x", "hunter2"),
            ("Authorization: Bearer abc.def.ghi", "abc.def.ghi"),
            ("token: s3cr3t-value", "s3cr3t-value"),
            (
                "GET /reset?token=0123456789abcdef&lang=en",
                "0123456789abcdef",
            ),
            ("api_key=AKIAABCDEFGH", "AKIAABCDEFGH"),
            (
                "connect postgres://corlith:topsecret@db:5432/x",
                "topsecret",
            ),
            (
                "session id 9f8e7d6c5b4a39281706f5e4d3c2b1a0ffee",
                "9f8e7d6c5b4a39281706f5e4d3c2b1a0ffee",
            ),
            ("mail to someone@example.com bounced", "someone@example.com"),
            ("cookie: corlith_session=abcdef", "abcdef"),
            ("x_access_token=zzz", "zzz"),
            ("sig=deadbeef", "deadbeef"),
            // Sixteenth review G18: every separator, compact JSON, quoted values of several
            // words, short tokens, codes, URL passwords with `/`, and `user:pass@host`.
            ("password:hunter2 then", "hunter2"),
            (r#"{"password":"hunter2","user":"ada"}"#, "hunter2"),
            ("password = hunter2", "hunter2"),
            (r#"password="correct horse battery" next"#, "battery"),
            ("token: 'two words'", "words"),
            (
                "session id Xk3mT9qLpZ2vR8wNc4yHbA",
                "Xk3mT9qLpZ2vR8wNc4yHbA",
            ),
            (
                "recovery code ABCD-EF23-GH45-JKLM used",
                "ABCD-EF23-GH45-JKLM",
            ),
            ("enrolment ABCDEF23GH45JKLM sent", "ABCDEF23GH45JKLM"),
            ("the code 492817 was wrong", "492817"),
            ("recovery_codes=AAAA-BBBB", "AAAA-BBBB"),
            ("connect postgres://ada:pa/ss?w#rd@db:5432/x", "pa/ss"),
            ("connect postgres://ada:pa/ss?w#rd@db:5432/x", "w#rd"),
            ("rsync ada:s3cretpass@backup.example", "s3cretpass"),
            (
                "Authorization: Bearer crlt_abcdef0123456789",
                "crlt_abcdef0123456789",
            ),
            ("authorization=Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
            // Seventeenth review H17: short names, camelCase names, codes of seven or eight
            // digits.
            ("pwd=abc1 next", "abc1"),
            ("login pw=abc1 next", "abc1"),
            ("card pin=4321 next", "4321"),
            ("passphrase: three words", "three"),
            ("userPass=abc1 next", "abc1"),
            ("dbPassword: abc1 next", "abc1"),
            ("the code 4928173 was wrong", "4928173"),
            ("the code 49281734 was wrong", "49281734"),
        ];
        for (text, secret) in cases {
            let redacted = redact(text);
            assert!(!redacted.contains(secret), "{text} → {redacted}");
        }
        // Ordinary text and ids are kept.
        let id = "0192f0b2-5d7e-7c3a-9b1e-2f4a6c8e0d12";
        let kept = redact(&format!(
            "job {id} of type mail.send failed: connection refused"
        ));
        assert!(kept.contains(id), "{kept}");
        assert!(kept.contains("connection refused"));
        assert_eq!(
            redact("a postgres://db:5432/x b"),
            "a postgres://db:5432/x b"
        );
    }

    #[test]
    fn invisible_and_control_characters_are_removed() {
        let text = "safe\u{202E}txt.exe\u{0007}\nnext\u{200B}line";
        assert_eq!(redact(text), "safetxt.exe nextline");
    }

    #[test]
    fn events_are_bounded_and_named() {
        let long = "x ".repeat(MAX_MESSAGE_CHARS);
        let mut event = Event::error("Plug In!", "job.dead<script>", long);
        for index in 0..40 {
            event = event.with(format!("key{index:02}"), "v".repeat(MAX_DETAIL_CHARS + 50));
        }
        let cleaned = event.cleaned();
        assert_eq!(cleaned.source, "plugin");
        assert_eq!(cleaned.code, "job.deadscript");
        assert!(cleaned.message.chars().count() <= MAX_MESSAGE_CHARS + 1);
        assert_eq!(cleaned.detail.len(), MAX_DETAIL_KEYS);
        assert!(
            cleaned
                .detail
                .values()
                .all(|value| value.chars().count() <= MAX_DETAIL_CHARS + 1)
        );
        assert_eq!(Event::warning("", "", "").cleaned().source, "unknown");
        let secret = Event::warning("a", "b", "c")
            .with("api_key", "plain-value")
            .cleaned();
        assert_eq!(secret.detail["api_key"], "[redacted]");
    }

    #[test]
    fn floods_are_held_back_and_summarised() {
        let mut flood = Flood::default();
        let start = Instant::now();
        let key = ("plugin".to_owned(), "log".to_owned());
        for _ in 0..PER_KEY_PER_MINUTE {
            assert!(matches!(
                flood.admit(&key, Severity::Warning, start),
                Admission::Store
            ));
        }
        assert!(matches!(
            flood.admit(&key, Severity::Warning, start),
            Admission::Hold
        ));
        assert!(matches!(
            flood.admit(&key, Severity::Warning, start),
            Admission::Hold
        ));
        // Another key has its own share.
        let other = ("jobs".to_owned(), "job.dead".to_owned());
        assert!(matches!(
            flood.admit(&other, Severity::Warning, start),
            Admission::Store
        ));
        // A minute later: what was held back is summarised first.
        match flood.admit(&key, Severity::Warning, start + Duration::from_secs(61)) {
            Admission::StoreAfter(held) => assert_eq!(held.get(&key), Some(&2)),
            _ => panic!("expected a summary"),
        }
    }

    #[test]
    fn networks_never_name_the_address() {
        assert_eq!(
            network_of("203.0.113.77".parse().expect("ip")),
            "203.0.113.0/24"
        );
        assert_eq!(
            network_of("2001:db8:1:2::5".parse().expect("ip")),
            "2001:db8:1::/48"
        );
        assert_eq!(
            network_of("::ffff:10.1.2.3".parse().expect("ip")),
            "10.1.2.0/24"
        );
        assert_eq!(source_of("corlith_plugin::guard"), "plugin");
        assert_eq!(Severity::parse("warning"), Some(Severity::Warning));
        assert_eq!(Severity::parse("nope"), None);
    }

    #[test]
    fn the_capture_keeps_only_allowed_fields_of_corlith_warnings() {
        use tracing_subscriber::layer::SubscriberExt;
        let subscriber = tracing_subscriber::registry().with(CaptureLayer);
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "corlith_plugin::guard", plugin = "evil", password = "hunter2", "plugin suspended");
            tracing::info!(target: "corlith_plugin::guard", "not kept");
            tracing::error!(target: "other_crate", "not ours");
        });
        let captured: Vec<Event> = CAPTURED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .warnings
            .iter()
            .filter(|event| event.detail.get("plugin").map(String::as_str) == Some("evil"))
            .cloned()
            .collect();
        assert_eq!(captured.len(), 1);
        let event = &captured[0];
        assert_eq!(event.source, "plugin");
        assert_eq!(event.message, "plugin suspended");
        assert!(!event.detail.contains_key("password"));
        assert!(!format!("{event:?}").contains("hunter2"));
    }

    /// A captured warning from `target` at `line`, as the capture layer makes it.
    fn logged(severity: Severity, target: &str, line: u32, message: &str) -> Event {
        Event::new(severity, source_of(target), "log", message)
            .with("target", target)
            .with("line", line.to_string())
            .cleaned()
    }

    /// G6 (sixteenth review): anonymous requests flooded the capture queue with CSRF warnings,
    /// which dropped the oldest entries — a plugin fault among them.
    #[test]
    fn a_flood_of_csrf_warnings_never_drops_a_plugin_fault() {
        let mut captured = Captured::new();
        captured.push(logged(
            Severity::Warning,
            "corlith_plugin::guard",
            40,
            "plugin suspended",
        ));
        for _ in 0..1500 {
            captured.push(logged(
                Severity::Warning,
                "corlith_http::csrf",
                92,
                "CSRF check failed",
            ));
        }
        captured.push(logged(Severity::Error, "corlith_http::error", 10, "a 500"));
        let (events, dropped) = captured.take();
        assert!(
            events
                .iter()
                .any(|event| event.message == "plugin suspended")
        );
        assert!(events.iter().any(|event| event.message == "a 500"));
        let csrf = ("http".to_owned(), "log@corlith_http::csrf:92".to_owned());
        assert_eq!(dropped.get(&csrf), Some(&1450));
        assert_eq!(dropped.len(), 1, "{dropped:?}");
    }

    /// G6: warnings used up the store's admission for errors too.
    #[test]
    fn errors_have_an_admission_budget_of_their_own() {
        let mut flood = Flood::default();
        let start = Instant::now();
        for index in 0..PER_MINUTE {
            let key = ("http".to_owned(), format!("code{index}"));
            assert!(!matches!(
                flood.admit(&key, Severity::Warning, start),
                Admission::Hold
            ));
        }
        let warning = ("plugin".to_owned(), "log".to_owned());
        assert!(matches!(
            flood.admit(&warning, Severity::Warning, start),
            Admission::Hold
        ));
        assert!(!matches!(
            flood.admit(&warning, Severity::Error, start),
            Admission::Hold
        ));
    }
}
