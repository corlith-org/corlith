//! What plugins keep about one person, exported and erased (`admin/people/personal-data`,
//! `corlith personal`). Whether a plugin runs, is disabled or is held makes no difference to what
//! the host finds itself, which is read from the database:
//!
//! * records of collections that name the person's address (`personal`) or id (`personal_id`);
//! * jobs and messages in the queue, dead ones too, that say anything of the person. A message
//!   *from* their address is its readers': it is theirs only if it is to them as well;
//! * what they sent and hold ([`crate::plugin_visitors::personal`]);
//! * their address, where the site's mail may be from it ([`crate::plugin_outside::senders`]);
//! * an address their account asked to change to, or theirs that an account asked for, while it
//!   waits to be confirmed ([`governance::address`]): the site's own, and the one thing here that
//!   is about an account.
//!
//! An erasure also deletes what the queue holds for the site itself: its own mail to the person and
//! jobs that carry the address ([`site_jobs`]), and what the site remembers of the account beside it
//! ([`crate::state::forget_account`]). An export does not show those.
//!
//! **Messages that wait to go out in the name of an erased sender** go out from the site's own
//! address. Deleting them would lose mail of others, and holding them would leave the address in
//! the queue and somebody waiting for a message nobody released.
//! Their address as the one that answers go to is taken out. What the text says of them stays, and
//! the erasure says so ([`Why::MailNamesThem`]). Such a message stays its readers', however often
//! the erasure is repeated.
//!
//! A key/value store only its plugin understands: it is asked, through its hooks
//! `<id>.personal_export` and `<id>.personal_erase`, as is one with collections it declares
//! `personal_by_hook`: for at most [`ANSWER`] a call, and as many calls as it has parts to answer,
//! up to [`asked::MAX_CALLS`]. **Nothing is taken
//! for done that was not.** A plugin that has no such hook, does not run, fails or is late is
//! [`Unreached`], and so is one whose records or values still name the person afterwards. What a
//! plugin says it had to leave ([`Left`]) keeps an erasure from being complete too.
//!
//! **Kept on purpose**: the person's entry in the list of addresses that get no mail. It exists
//! because they complained, or mail to them came back; without it the site would write to them
//! again. The export shows it. The account, content and the audit log are kept too: they are the
//! site's.
//!
//! Both are audited without the address, behind `user.administer` and the session's step-up.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_db::in_chunks;
use corlith_db::sea_query::{Expr, ExprTrait, Func, LikeExpr, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_jobs::{Job, JobState};
use corlith_mail::{Mailbox, SendMail, SuppressionReason};
use corlith_plugin::InstalledPlugin;
use corlith_plugin::personal as asked;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{self, Actor};
use crate::plugin_kept::KeptNotification;
use crate::plugin_mail::MESSAGES;
use crate::plugin_mail_jobs::PluginJob;
use crate::plugin_outside::mail::MESSAGES as DELIVERIES;
use crate::plugin_outside::senders::{self, Sender};
use crate::plugin_outside::{connections, links};
use crate::plugin_records::PersonalRecord;
use crate::plugin_visitors::personal::{self as visitors, Holders};

pub use crate::plugin_visitors::personal::{
    PersonalFile, PersonalGrant, PersonalSubmission, Shelf,
};

/// The table of `corlith-jobs`.
const JOBS: &str = "jobs";
/// The table of the key/value stores.
const KV: &str = "kv";
/// Rows read per statement.
const BATCH: u64 = 200;
/// How much of plugins' own answers an export holds of one plugin.
const MAX_FOUND_BYTES: usize = 16 * 1024 * 1024;
/// How long a plugin may take to answer one call of its hooks; all are asked at once.
pub const ANSWER: Duration = Duration::from_secs(20);

/// A message a plugin sent that the queue holds: it waits, failed, or went out within the hour.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonalMessage {
    pub plugin: Identifier,
    pub id: Uuid,
    pub state: JobState,
    pub subject: String,
    pub text: Option<String>,
}

/// A plugin's job, or a notification kept for it (`name`: its hook), that says something of the
/// person.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonalJob {
    pub plugin: Identifier,
    pub id: Uuid,
    pub state: JobState,
    pub name: String,
    pub payload: Value,
}

/// Something of a key/value store: as its plugin tells it, or, with a `key`, an entry the host
/// found the person in because the plugin did not answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonalValue {
    pub plugin: Identifier,
    pub key: Option<String>,
    pub value: Value,
}

/// Why a plugin may keep more than was found or erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It cannot say what its key/value store holds about people.
    CannotSay,
    /// It could, but does not run.
    NotRunning,
    /// It failed, took too long or gave no proper answer.
    Failed,
    /// It had not come to an end when the host stopped asking.
    Unfinished,
    /// It says that it left more than the host shows.
    MoreLeft,
    /// Its key/value store names the person.
    ValuesNameThem,
    /// Messages to others that it sent in the name of an erased sender say something of them.
    MailNamesThem,
    /// Records of `collection` name the person, but not as whom they are about.
    RecordsNameThem,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Unreached {
    pub plugin: Identifier,
    pub why: Why,
    pub collection: Option<String>,
}

/// What a plugin says still names the person and what to do about it. **Its own words**: shown as
/// plain text and as the plugin's, one line, shortened.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Left {
    pub plugin: Identifier,
    pub text: String,
}

/// The person's place in the list of addresses that get no mail: kept (see the module).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoMail {
    pub reason: SuppressionReason,
    pub since: DateTime<Utc>,
}

/// An address that waits to be confirmed for the person's account, or is theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonalAddress {
    pub address: String,
    pub expires_at: DateTime<Utc>,
}

/// What plugins keep about one person.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PersonalData {
    pub records: Vec<PersonalRecord>,
    pub messages: Vec<PersonalMessage>,
    pub jobs: Vec<PersonalJob>,
    pub files: Vec<PersonalFile>,
    pub grants: Vec<PersonalGrant>,
    pub submissions: Vec<PersonalSubmission>,
    pub values: Vec<PersonalValue>,
    /// Addresses that wait to be confirmed.
    pub addresses: Vec<PersonalAddress>,
    pub no_mail: Option<NoMail>,
    /// Their address as one the site's mail may be from.
    pub sender: Option<Sender>,
    /// Where there may be more.
    pub unreached: Vec<Unreached>,
}

/// What an erasure did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Erased {
    pub records: u64,
    /// Queued messages, the site's own to the person among them.
    pub messages: u64,
    /// Jobs of plugins, and the site's own that carried the address.
    pub jobs: u64,
    pub files: u64,
    pub grants: u64,
    pub submissions: u64,
    /// What plugins said they deleted of their key/value stores.
    pub values: u64,
    /// Addresses that waited to be confirmed.
    pub addresses: u64,
    /// Messages and jobs that were running at that moment: asked to stop, still in the queue.
    /// Erase again to delete them.
    pub running: u64,
    /// The address was one the site's mail may be from, and is no more.
    pub sender: bool,
    /// The address stays in the list of those that get no mail.
    pub no_mail_kept: bool,
    /// What plugins had to leave.
    pub left: Vec<Left>,
    /// What was **not** erased, or may not have been.
    pub unreached: Vec<Unreached>,
}

impl Erased {
    pub fn is_complete(&self) -> bool {
        self.running == 0 && self.unreached.is_empty() && self.left.is_empty()
    }
}

/// Whom it is about.
#[derive(Debug, Clone)]
pub(crate) struct Person {
    /// In lower case, as [`Mailbox::folded`] has it.
    pub address: String,
    /// The address as an index may hold it: not every database folds letters outside ASCII.
    pub spellings: Vec<String>,
    accounts: Vec<Uuid>,
    guests: Vec<Uuid>,
}

/// `%40` as `@`, and so on; what is no such code stays.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let code = (*byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        out.push(code.unwrap_or(*byte));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `text` holds `address` as a whole one: `ann@x.org`, not `joann@x.org`.
fn holds(text: &str, address: &str) -> bool {
    text.match_indices(address).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let mut after = text[at + address.len()..].chars();
        let next = after.next();
        let within = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
        !before.is_some_and(|c| within(c) || c == '.')
            && !next.is_some_and(within)
            && !(next == Some('.') && after.next().is_some_and(within))
    })
}

impl Person {
    async fn find(ctx: &AppContext, address: &str) -> Result<Self> {
        let mailbox =
            Mailbox::parse(address.trim()).map_err(|_| Error::invalid("email", "is no address"))?;
        let address = mailbox.folded();
        let mut spellings = vec![address.clone(), mailbox.address().to_ascii_lowercase()];
        spellings.dedup();
        let account = ctx.users.find_by_email(&address).await?.map(|user| user.id);
        let mut guests = Vec::new();
        for id in crate::plugin_records::ids_beside(ctx, &spellings).await? {
            // Somebody else's account may have used the address, for a friend.
            match ctx.users.get(id).await {
                Ok(_) => {}
                Err(Error::NotFound(_)) => guests.push(id),
                Err(error) => return Err(error),
            }
        }
        Ok(Self {
            address,
            spellings,
            accounts: account.into_iter().collect(),
            guests,
        })
    }

    /// Their ids as a record may hold them.
    pub(crate) fn names(&self) -> Vec<String> {
        let bare = self.accounts.iter().chain(&self.guests);
        let mut names: Vec<String> = bare.map(Uuid::to_string).collect();
        names.extend(self.holders());
        names
    }

    fn holders(&self) -> Vec<String> {
        let accounts = self.accounts.iter().map(|id| format!("account:{id}"));
        let guests = self.guests.iter().map(|id| format!("guest:{id}"));
        accounts.chain(guests).collect()
    }

    /// Whether `text` says their address, plain or as an address of a page holds it, or an id.
    pub(crate) fn is_named_in(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let ids = || self.accounts.iter().chain(&self.guests);
        [decoded(&text).to_lowercase(), text].iter().any(|text| {
            holds(text, &self.address) || ids().any(|id| text.contains(&id.to_string()))
        })
    }

    fn is_named_by(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.is_named_in(text),
            Value::Array(items) => items.iter().any(|item| self.is_named_by(item)),
            Value::Object(fields) => fields
                .iter()
                .any(|(key, value)| self.is_named_in(key) || self.is_named_by(value)),
            _ => false,
        }
    }

    /// Rows whose `column` may name them: more than [`is_named_in`](Self::is_named_in) finds.
    pub(crate) fn like(&self, column: &'static str) -> Expr {
        let plain = self.address.clone();
        let encoded = plain.replace('%', "%25").replace('@', "%40");
        let written = [
            encoded.replace('+', "%2b"),
            encoded,
            plain.replace('+', "%2b"),
            plain,
        ];
        let ids = self.accounts.iter().chain(&self.guests);
        let needles = written.into_iter().chain(ids.map(Uuid::to_string));
        needles.fold(Expr::val(false), |any, needle| {
            let escaped: String = needle
                .chars()
                .flat_map(|c| {
                    let escape = matches!(c, '%' | '_' | '!').then_some('!');
                    // Its other case, or its code: not every database folds it.
                    let shown = if c.is_ascii() { c } else { '%' };
                    escape.into_iter().chain([shown])
                })
                .collect();
            any.or(Expr::expr(Func::lower(Expr::col(column)))
                .like(LikeExpr::new(format!("%{escaped}%")).escape('!')))
        })
    }

    fn as_asked(&self) -> asked::Person {
        let texts = |ids: &[Uuid]| ids.iter().map(Uuid::to_string).collect();
        asked::Person {
            address: self.address.clone(),
            accounts: texts(&self.accounts),
            guests: texts(&self.guests),
            next: None,
        }
    }
}

/// Every id written in `value`.
fn ids_in(value: &Value, found: &mut BTreeSet<Uuid>) {
    const LENGTH: usize = 36;
    match value {
        Value::String(text) => {
            for (dash, _) in text.match_indices('-') {
                let id = dash
                    .checked_sub(8)
                    .and_then(|start| text.get(start..start + LENGTH))
                    .and_then(|id| Uuid::try_parse(id).ok());
                found.extend(id);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| ids_in(item, found)),
        Value::Object(fields) => fields.values().for_each(|value| ids_in(value, found)),
        _ => {}
    }
}

/// What the host finds itself.
struct Gathered {
    data: PersonalData,
    holders: Holders,
}

async fn gather(ctx: &AppContext, person: &Person) -> Result<Gathered> {
    let records = crate::plugin_records::find_personal(ctx, person).await?;
    let messages = messages(ctx, person).await?;
    let jobs = jobs(ctx, person).await?;
    let values = values(ctx, person).await?;
    let mut holders = Holders {
        names: person.holders(),
        records: records
            .iter()
            .map(|record| corlith_media::holder_id(&record.holder()))
            .collect(),
        ..Holders::default()
    };
    let named = records
        .iter()
        .map(|record| (&record.plugin, &record.value))
        .chain(jobs.iter().map(|job| (&job.plugin, &job.payload)))
        .chain(values.iter().map(|entry| (&entry.plugin, &entry.value)));
    for (plugin, value) in named {
        ids_in(value, holders.named.entry(plugin.clone()).or_default());
    }
    Ok(Gathered {
        data: PersonalData {
            files: visitors::files(ctx, &holders).await?,
            grants: visitors::grants(ctx, &holders).await?,
            submissions: visitors::submissions(ctx, &holders).await?,
            addresses: ctx
                .users
                .awaited_addresses_about(&person.accounts, &person.address)
                .await?
                .into_iter()
                .map(|waiting| PersonalAddress {
                    address: waiting.address,
                    expires_at: waiting.expires_at,
                })
                .collect(),
            no_mail: no_mail(ctx, person).await?,
            sender: senders::list(ctx)
                .await?
                .into_iter()
                .find(|sender| sender.address == person.address),
            records,
            messages,
            jobs,
            values,
            unreached: Vec::new(),
        },
        holders,
    })
}

/// Everything plugins keep about the person with e-mail address `address`.
pub async fn export(ctx: &AppContext, actor: &Actor, address: &str) -> Result<PersonalData> {
    governance::run_personal_action(
        ctx,
        actor,
        governance::PERSONAL_EXPORT,
        json!({}),
        || async {
            let person = Person::find(ctx, address).await?;
            let mut data = gather(ctx, &person).await?.data;
            let mut answered = ask::<asked::Found>(ctx, &person, asked::EXPORT, ANSWER).await?;
            // Entries the host found stand in for a plugin that did not answer to the end.
            data.values
                .retain(|entry| !answered.ended.contains(&entry.plugin));
            for (plugin, answer) in answered.said {
                data.values
                    .extend(answer.found.into_iter().map(|value| PersonalValue {
                        plugin: plugin.clone(),
                        key: None,
                        value,
                    }));
            }
            let about: BTreeSet<_> = data
                .records
                .iter()
                .map(|record| (&record.plugin, record.collection.as_str()))
                .collect();
            // A collection whose people the plugin finds itself is reached once it has answered.
            let by_hook: BTreeSet<(Identifier, String)> = ctx
                .plugins
                .list()
                .await?
                .into_iter()
                .filter(|plugin| answered.ended.contains(&plugin.id))
                .flat_map(|plugin| {
                    let own = plugin.manifest.records.into_iter();
                    own.filter(|(_, collection)| collection.personal_by_hook)
                        .map(move |(name, _)| (plugin.id.clone(), name))
                })
                .collect();
            for (plugin, collection) in crate::plugin_records::naming(ctx, &person).await? {
                if !about.contains(&(&plugin, collection.as_str()))
                    && !by_hook.contains(&(plugin.clone(), collection.clone()))
                {
                    answered.unreached.insert(Unreached {
                        plugin,
                        why: Why::RecordsNameThem,
                        collection: Some(collection),
                    });
                }
            }
            data.unreached = answered.unreached.into_iter().collect();
            Ok(data)
        },
        |found| {
            json!({
                "records": found.records.len(),
                "messages": found.messages.len(),
                "jobs": found.jobs.len(),
                "files": found.files.len(),
                "grants": found.grants.len(),
                "submissions": found.submissions.len(),
                "values": found.values.len(),
                "addresses": found.addresses.len(),
                "sender": found.sender.is_some(),
                "unreached": found.unreached,
            })
        },
    )
    .await
}

/// Delete everything [`export`] would list but the entry that stops mail, the site's own mail and
/// jobs that carry the address, and what is only remembered of the person: beside their account,
/// by messages (their keys and unsubscribe routes), by the link check
/// (addresses copied from content) and by a sign-in at a connection's provider that was not
/// finished; then look again.
pub async fn erase(ctx: &AppContext, actor: &Actor, address: &str) -> Result<Erased> {
    erase_within(ctx, actor, address, ANSWER).await
}

/// [`erase`], waiting `answer` for the plugins instead of [`ANSWER`].
pub async fn erase_within(
    ctx: &AppContext,
    actor: &Actor,
    address: &str,
    answer: Duration,
) -> Result<Erased> {
    governance::run_personal_action(
        ctx,
        actor,
        governance::PERSONAL_ERASE,
        json!({}),
        || async {
            let person = Person::find(ctx, address).await?;
            let Gathered { data, holders } = gather(ctx, &person).await?;
            // First, while its records may still tell a plugin which of its values to delete.
            let mut answered = ask::<asked::Erased>(ctx, &person, asked::ERASE, answer).await?;
            let mail = mail_about(ctx, &person).await?;
            let (messages, running) = forget(ctx, mail.iter().map(|found| found.id)).await?;
            let (site_jobs, unchanged) = site_jobs(ctx, &person).await?;
            let jobs = data.jobs.iter().map(|job| job.id).chain(site_jobs);
            let (jobs, more) = forget(ctx, jobs).await?;
            for account in &person.accounts {
                crate::state::forget_account(&ctx.kv, *account).await?;
            }
            forget_mentions(ctx, &person).await?;
            links::forget_mentions(ctx, &person).await?;
            connections::forget_accounts(ctx, &person.accounts).await?;
            // After the jobs, one of which may be about to make a link.
            let addresses =
                governance::address::forget(ctx, &person.accounts, &person.address).await?;
            let sender = senders::remove(ctx, &person.address).await?;
            let in_their_name = send_as_site(ctx, &person).await?;
            let records = crate::plugin_records::erase_personal(ctx, &person).await?;
            for file in &data.files {
                visitors::erase_file(ctx, file).await?;
            }
            let (grants, submissions) = visitors::erase_rows(ctx, &holders, &person.guests).await?;
            for (plugin, collection) in crate::plugin_records::naming(ctx, &person).await? {
                answered.unreached.insert(Unreached {
                    plugin,
                    why: Why::RecordsNameThem,
                    collection: Some(collection),
                });
            }
            for entry in values(ctx, &person).await? {
                answered.unreached.insert(Unreached {
                    plugin: entry.plugin,
                    why: Why::ValuesNameThem,
                    collection: None,
                });
            }
            for plugin in named_in_mail(ctx, &person).await? {
                answered.unreached.insert(Unreached {
                    plugin,
                    why: Why::MailNamesThem,
                    collection: None,
                });
            }
            let mut left = BTreeSet::new();
            for (plugin, answer) in &answered.said {
                let texts: BTreeSet<String> = answer
                    .left
                    .iter()
                    .map(|text| plain(text))
                    .filter(|text| !text.is_empty())
                    .collect();
                if texts.len() > asked::MAX_LEFT || (texts.is_empty() && !answer.left.is_empty()) {
                    answered.unreached.insert(Unreached {
                        plugin: plugin.clone(),
                        why: Why::MoreLeft,
                        collection: None,
                    });
                }
                left.extend(texts.into_iter().take(asked::MAX_LEFT).map(|text| Left {
                    plugin: plugin.clone(),
                    text,
                }));
            }
            Ok(Erased {
                records,
                messages,
                jobs,
                files: u64::try_from(data.files.len()).unwrap_or(u64::MAX),
                grants,
                submissions,
                values: answered
                    .said
                    .values()
                    .fold(0, |sum: u64, answer| sum.saturating_add(answer.erased)),
                addresses,
                running: running + more + unchanged + in_their_name,
                sender,
                no_mail_kept: data.no_mail.is_some(),
                left: left.into_iter().collect(),
                unreached: answered.unreached.into_iter().collect(),
            })
        },
        |erased| {
            json!({
                "records": erased.records,
                "messages": erased.messages,
                "jobs": erased.jobs,
                "files": erased.files,
                "grants": erased.grants,
                "submissions": erased.submissions,
                "values": erased.values,
                "addresses": erased.addresses,
                "running": erased.running,
                "no_mail_kept": erased.no_mail_kept,
                // Never the words, which may say the address.
                "left": erased.left.len(),
                "unreached": erased.unreached,
            })
        },
    )
    .await
}

/// Ask the queue's jobs `ids` to stop, then delete them: how many went, and how many run still.
async fn forget(ctx: &AppContext, ids: impl Iterator<Item = Uuid>) -> Result<(u64, u64)> {
    let jobs = ctx.jobs.jobs();
    let mut there = Vec::new();
    for id in ids {
        match jobs.cancel(id).await {
            Ok(_) => there.push(id),
            // It ended and was cleared away since it was found.
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let ids = there;
    let gone = jobs.forget_jobs(&ctx.db, &ids).await?;
    let all = u64::try_from(ids.len()).unwrap_or(u64::MAX);
    Ok((gone, all.saturating_sub(gone)))
}

// ---------------------------------------------------------------------------------------
// The plugins' own answers

struct Answered<T> {
    /// What each said, also one that failed later.
    said: BTreeMap<Identifier, T>,
    /// Those that came to an end.
    ended: BTreeSet<Identifier>,
    unreached: BTreeSet<Unreached>,
}

/// An answer that may come in parts.
trait Parts: serde::de::DeserializeOwned + Default + Send + 'static {
    /// Add the part `more`; where the next starts, if it is not the last.
    fn add(&mut self, more: Self) -> Option<String>;
}

impl Parts for asked::Found {
    fn add(&mut self, more: Self) -> Option<String> {
        self.found.extend(more.found);
        more.next
    }
}

impl Parts for asked::Erased {
    fn add(&mut self, more: Self) -> Option<String> {
        self.erased = self.erased.saturating_add(more.erased);
        // One more than is shown is enough to know that there are more.
        for text in more.left {
            if self.left.len() > asked::MAX_LEFT {
                break;
            }
            if !self.left.contains(&text) {
                self.left.push(text);
            }
        }
        more.next
    }
}

/// `text` of a plugin as one line of plain text that cannot hide or reorder what stands around it.
fn plain(text: &str) -> String {
    let unseen = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{feff}')
            || ('\u{200b}'..='\u{200f}').contains(&c)
            || ('\u{2028}'..='\u{202e}').contains(&c)
            || ('\u{2060}'..='\u{206f}').contains(&c)
            || ('\u{e0000}'..='\u{e007f}').contains(&c)
    };
    // No more is looked at than could be shown.
    let line: String = text
        .chars()
        .take(asked::MAX_LEFT_CHARS * 4)
        .map(|c| if unseen(c) { ' ' } else { c })
        .collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= asked::MAX_LEFT_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(asked::MAX_LEFT_CHARS - 1).collect();
    short.push('…');
    short
}

/// Call `hook` of `plugin` until it has no more to say: all it said, and why that is not the end.
async fn in_parts<T: Parts>(
    ctx: &AppContext,
    plugin: &Identifier,
    hook: &str,
    mut whom: asked::Person,
    answer: Duration,
) -> (T, Option<Why>) {
    let mut said = T::default();
    let mut starts = BTreeSet::new();
    let mut bytes = 0;
    for _ in 0..asked::MAX_CALLS {
        let part = async {
            let payload = serde_json::to_value(&whom).map_err(Error::internal)?;
            let call = ctx.plugins.call_hook(plugin, hook, payload);
            let part = tokio::time::timeout(answer, call)
                .await
                .map_err(|_| Error::plugin("it took too long"))??;
            let size = part.to_string().len();
            let part: T = serde_json::from_value(part).map_err(Error::plugin)?;
            Ok::<_, Error>((part, size))
        };
        let next = match part.await {
            Ok((part, size)) => {
                bytes += size;
                said.add(part)
            }
            Err(error) => {
                tracing::warn!(%error, %plugin, "a plugin did not answer for a person's data");
                return (said, Some(Why::Failed));
            }
        };
        let Some(next) = next else {
            return (said, None);
        };
        if next.is_empty() || next.len() > asked::MAX_NEXT_BYTES || !starts.insert(next.clone()) {
            tracing::warn!(%plugin, "a plugin goes round in its answer for a person's data");
            return (said, Some(Why::Failed));
        }
        if bytes > MAX_FOUND_BYTES {
            break;
        }
        whom.next = Some(next);
    }
    (said, Some(Why::Unfinished))
}

/// Ask every plugin that keeps what only it can tell, all at once, and wait `answer` for each call.
/// No transaction is open meanwhile.
async fn ask<T>(
    ctx: &AppContext,
    person: &Person,
    which: &str,
    answer: Duration,
) -> Result<Answered<T>>
where
    T: Parts,
{
    let mut answered = Answered {
        said: BTreeMap::new(),
        ended: BTreeSet::new(),
        unreached: BTreeSet::new(),
    };
    let mut asking = JoinSet::new();
    for plugin in ctx.plugins.list().await? {
        let InstalledPlugin { id, manifest, .. } = plugin;
        let namespace = ctx.kv.namespace(crate::host::kv_namespace(&id)?);
        let by_hook = manifest.records.values().any(|kept| kept.personal_by_hook);
        let keeps = by_hook || namespace.usage().await?.keys > 0;
        let mut why = |why| {
            answered.unreached.insert(Unreached {
                plugin: id.clone(),
                why,
                collection: None,
            });
        };
        match manifest.personal_hook(which) {
            Some(hook) if plugin.active => {
                let (ctx, whom) = (ctx.clone(), person.as_asked());
                asking.spawn(async move {
                    let (said, why) = in_parts::<T>(&ctx, &id, &hook, whom, answer).await;
                    (id, said, why)
                });
            }
            _ if !keeps => {}
            // What cannot be read cannot say either.
            None if plugin.error.is_none() => {
                if by_hook || manifest.takes_personal_data() {
                    why(Why::CannotSay);
                }
            }
            _ => why(Why::NotRunning),
        }
    }
    while let Some(done) = asking.join_next().await {
        let (plugin, said, why) = done.map_err(Error::internal)?;
        match why {
            None => {
                answered.ended.insert(plugin.clone());
            }
            Some(why) => {
                answered.unreached.insert(Unreached {
                    plugin: plugin.clone(),
                    why,
                    collection: None,
                });
            }
        }
        answered.said.insert(plugin, said);
    }
    Ok(answered)
}

/// The entries of every plugin's key/value store that name the person.
async fn values(ctx: &AppContext, person: &Person) -> Result<Vec<PersonalValue>> {
    let mut found = Vec::new();
    for plugin in ctx.plugins.list().await? {
        let namespace = crate::host::kv_namespace(&plugin.id)?;
        let mut last = String::new();
        loop {
            let rows: Vec<(String, Json<Value>)> = ctx
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["key", "value"])
                        .from(KV)
                        .and_where(Expr::col("namespace").eq(namespace.as_str()))
                        .and_where(Expr::col("key").gt(last.as_str()))
                        .order_by("key", Order::Asc)
                        .limit(BATCH)
                        .to_owned(),
                )
                .await?;
            let Some((newest, _)) = rows.last() else {
                break;
            };
            last.clone_from(newest);
            found.extend(
                rows.into_iter()
                    .filter(|(key, value)| person.is_named_in(key) || person.is_named_by(value))
                    .map(|(key, Json(value))| PersonalValue {
                        plugin: plugin.id.clone(),
                        key: Some(key),
                        value,
                    }),
            );
        }
    }
    Ok(found)
}

// ---------------------------------------------------------------------------------------
// The queue

/// A job as it is stored.
type Queued = (
    Uuid,
    String,
    Option<Json<Value>>,
    Option<String>,
    Option<String>,
);

/// A job of the queue.
struct Found {
    id: Uuid,
    state: JobState,
    payload: Option<Value>,
    /// Whether its unique key, or what its last failure said, names the person.
    beside: bool,
    /// Whether its unique key does.
    by_key: bool,
}

/// The jobs of type `kind`.
fn of_type(kind: &str) -> Expr {
    Expr::col("job_type").eq(kind)
}

/// The jobs among `which` that are `about` the person, whatever became of them. It is given the
/// payload, and whether the job's key or last failure names them.
async fn queued(
    ctx: &AppContext,
    which: Expr,
    person: &Person,
    about: impl Fn(&Value, bool) -> bool,
) -> Result<Vec<Found>> {
    let mut found = Vec::new();
    let mut last = Uuid::nil();
    loop {
        let rows: Vec<Queued> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "state", "payload", "unique_key", "last_error"])
                    .from(JOBS)
                    .and_where(which.clone())
                    .and_where(Expr::col("id").gt(last))
                    .order_by("id", Order::Asc)
                    .limit(BATCH)
                    .to_owned(),
            )
            .await?;
        let Some((newest, ..)) = rows.last() else {
            return Ok(found);
        };
        last = *newest;
        for (id, state, payload, key, error) in rows {
            let payload = payload.map(|Json(payload)| payload);
            let named = |text: Option<String>| text.is_some_and(|text| person.is_named_in(&text));
            let by_key = named(key);
            let beside = by_key || named(error);
            if about(payload.as_ref().unwrap_or(&Value::Null), beside)
                && let Some(state) = JobState::parse(&state)
            {
                found.push(Found {
                    id,
                    state,
                    payload,
                    beside,
                    by_key,
                });
            }
        }
    }
}

async fn jobs(ctx: &AppContext, person: &Person) -> Result<Vec<PersonalJob>> {
    let mut found = Vec::new();
    let about = |payload: &Value, beside| beside || person.is_named_by(payload);
    for kind in [PluginJob::TYPE, KeptNotification::TYPE] {
        for Found {
            id, state, payload, ..
        } in queued(ctx, of_type(kind), person, about).await?
        {
            let Some(payload) = payload else { continue };
            let read = if kind == PluginJob::TYPE {
                serde_json::from_value(payload)
                    .map(|job: PluginJob| (job.plugin, job.name, job.payload))
            } else {
                serde_json::from_value(payload)
                    .map(|kept: KeptNotification| (kept.plugin, kept.hook, kept.payload))
            };
            let (plugin, name, payload) =
                read.map_err(|error| Error::internal(format!("a queued job: {error}")))?;
            found.push(PersonalJob {
                plugin,
                id,
                state,
                name,
                payload,
            });
        }
    }
    Ok(found)
}

/// Whether the message in `payload` is from the person's address.
fn is_from(person: &Person, payload: &Value) -> bool {
    let from = payload.pointer("/email/from");
    from.is_some_and(|from| person.is_named_by(from))
}

/// Whether a message was in the name of somebody who has been erased since ([`send_as_site`]).
fn was_a_senders(payload: &Value) -> bool {
    payload["sender_erased"] == Value::Bool(true)
}

/// Whether the message in `payload` is the person's: to them, or something is said of them in one
/// that is not in their own name (`beside`: in its key or last failure).
fn is_theirs(person: &Person, payload: &Value, beside: bool) -> bool {
    if !is_from(person, payload) && !was_a_senders(payload) {
        return beside || person.is_named_by(payload);
    }
    ["to", "cc", "bcc"].iter().any(|readers| {
        let readers = payload["email"].get(readers);
        readers.is_some_and(|readers| person.is_named_by(readers))
    })
}

/// Every message in the person's name goes out from the site's own address, and answers no longer
/// go to them. How many could not be changed because they are being sent.
async fn send_as_site(ctx: &AppContext, person: &Person) -> Result<u64> {
    let own = &ctx.mail.mailer().config().from;
    if own.folded() == person.address {
        return Ok(0);
    }
    let own = serde_json::to_value(own).map_err(Error::internal)?;
    let from = |payload: &Value, _| is_from(person, payload);
    let mut running = 0;
    for found in queued(ctx, of_type(SendMail::TYPE), person, from).await? {
        let Some(mut payload) = found.payload else {
            continue;
        };
        if let Some(from) = payload.pointer_mut("/email/from") {
            *from = own.clone();
        }
        if let Some(Value::Array(answers)) = payload.pointer_mut("/email/reply_to") {
            answers.retain(|to| !person.is_named_by(to));
        }
        payload["sender_erased"] = Value::Bool(true);
        let jobs = ctx.jobs.jobs();
        let changed = jobs.rewrite_job(&ctx.db, found.id, payload, found.beside);
        if !changed.await? {
            running += 1;
        }
    }
    Ok(running)
}

/// The packages whose messages to others, once in the name of a person who was erased, still say
/// something of this one: in the text, which only its author could change.
async fn named_in_mail(ctx: &AppContext, person: &Person) -> Result<BTreeSet<Identifier>> {
    let names =
        |payload: &Value, beside| was_a_senders(payload) && (beside || person.is_named_by(payload));
    let queued = queued(ctx, of_type(SendMail::TYPE), person, names).await?;
    let ids: Vec<Uuid> = queued.iter().map(|found| found.id).collect();
    let packages = packages_of(ctx, &ids).await?;
    packages.into_values().map(Identifier::new).collect()
}

/// The packages that sent the messages `ids`. The site's own messages have none.
async fn packages_of(ctx: &AppContext, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
    let mut senders = BTreeMap::new();
    for ids in in_chunks(ids) {
        // A message to a role is queued once for each reader: only the second table has them all.
        for (table, job) in [(MESSAGES, "job_id"), (DELIVERIES, "job")] {
            let rows: Vec<(Uuid, String)> = ctx
                .db
                .fetch_all(
                    &Query::select()
                        .columns([job, "plugin"])
                        .from(table)
                        .and_where(Expr::col(job).is_in(ids.iter().copied()))
                        .to_owned(),
                )
                .await?;
            senders.extend(rows);
        }
    }
    Ok(senders)
}

/// The queued messages to the person, or that say something of them: those of plugins and the
/// site's own. Where answers to all the site's mail go to them, that alone makes no message theirs:
/// everybody's would be.
async fn mail_about(ctx: &AppContext, person: &Person) -> Result<Vec<Found>> {
    let answers = ctx.mail.mailer().config().reply_to.as_ref();
    let answers_go_to_them = answers.is_some_and(|to| to.folded() == person.address);
    let theirs = |payload: &Value, beside| {
        if !answers_go_to_them {
            return is_theirs(person, payload, beside);
        }
        let mut payload = payload.clone();
        if let Some(answers) = payload.pointer_mut("/email/reply_to") {
            *answers = Value::Null;
        }
        is_theirs(person, &payload, beside)
    };
    queued(ctx, of_type(SendMail::TYPE), person, theirs).await
}

/// The site's own jobs, messages apart, that carry the person's address, such as a request for a
/// new password: those to delete, and how many could not be changed because they run. An id alone
/// makes no job theirs: work on an account that stays is still to be done. Where only the last
/// failure says the address, the job stays and the failure is forgotten.
async fn site_jobs(ctx: &AppContext, person: &Person) -> Result<(Vec<Uuid>, u64)> {
    let person = Person {
        accounts: Vec::new(),
        guests: Vec::new(),
        ..person.clone()
    };
    let others =
        Expr::col("job_type").is_not_in([PluginJob::TYPE, KeptNotification::TYPE, SendMail::TYPE]);
    let about = |payload: &Value, beside| beside || person.is_named_by(payload);
    let (mut theirs, mut running) = (Vec::new(), 0);
    for found in queued(ctx, others, &person, about).await? {
        match found.payload {
            Some(payload)
                if !found.state.is_final() && !found.by_key && !person.is_named_by(&payload) =>
            {
                let jobs = ctx.jobs.jobs();
                if !jobs.rewrite_job(&ctx.db, found.id, payload, false).await? {
                    running += 1;
                }
            }
            _ => theirs.push(found.id),
        }
    }
    Ok((theirs, running))
}

/// The queued messages of plugins to the person, or that say something of them.
async fn messages(ctx: &AppContext, person: &Person) -> Result<Vec<PersonalMessage>> {
    let queued = mail_about(ctx, person).await?;
    let ids: Vec<Uuid> = queued.iter().map(|found| found.id).collect();
    let mut senders = packages_of(ctx, &ids).await?;
    let mut found = Vec::new();
    for Found {
        id, state, payload, ..
    } in queued
    {
        let (Some(plugin), Some(payload)) = (senders.remove(&id), payload) else {
            continue;
        };
        let mail: SendMail = serde_json::from_value(payload)
            .map_err(|error| Error::internal(format!("a queued message: {error}")))?;
        found.push(PersonalMessage {
            plugin: Identifier::new(plugin)?,
            id,
            state,
            subject: mail.email.subject,
            text: mail.email.text,
        });
    }
    Ok(found)
}

/// Forget the key and the route of every remembered message that name the person.
async fn forget_mentions(ctx: &AppContext, person: &Person) -> Result<()> {
    let rows: Vec<(Uuid, Option<String>, Option<String>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "message_key", "route"])
                .from(MESSAGES)
                .and_where(person.like("message_key").or(person.like("route")))
                .to_owned(),
        )
        .await?;
    let ids: Vec<Uuid> = rows
        .into_iter()
        .filter(|(_, key, route)| {
            let mut texts = [key, route].into_iter().flatten();
            texts.any(|text| person.is_named_in(text))
        })
        .map(|(id, ..)| id)
        .collect();
    let none = || Expr::val(None::<String>);
    for ids in in_chunks(&ids) {
        ctx.db
            .execute(
                &Query::update()
                    .table(MESSAGES)
                    .values([
                        ("message_key", none()),
                        ("token", none()),
                        ("route", none()),
                    ])
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
    }
    Ok(())
}

async fn no_mail(ctx: &AppContext, person: &Person) -> Result<Option<NoMail>> {
    let found = ctx.mail.mailer().suppression(&person.address).await?;
    Ok(found.map(|entry| NoMail {
        reason: entry.reason,
        since: entry.created_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann() -> Person {
        Person {
            address: "ann@example.com".to_owned(),
            spellings: vec!["ann@example.com".to_owned()],
            accounts: Vec::new(),
            guests: vec![Uuid::from_u128(7)],
        }
    }

    #[test]
    fn a_person_is_named_by_the_whole_address_or_an_id() {
        let ann = ann();
        let id = Uuid::from_u128(7);
        for text in [
            "Ann@Example.com",
            "<ann@example.com>.",
            "leave?to=ann%40example.com",
            "to%3Dann%40example.com",
            "ann@example.com, bob@example.com",
            &format!("cart:{id}"),
        ] {
            assert!(ann.is_named_in(text), "{text}");
        }
        for text in [
            "joann@example.com",
            "jo.ann@example.com",
            "ann@example.com.au",
            "ann@example.community",
            "ann@example",
            "100%",
            "%4",
            "",
        ] {
            assert!(!ann.is_named_in(text), "{text}");
        }
        assert!(ann.is_named_by(&json!({ "to": [{ "ann@example.com": 1 }] })));
        assert!(!ann.is_named_by(&json!({ "to": [1, null, true, "é%é"] })));
    }

    #[test]
    fn letters_outside_ascii_are_folded_as_the_mailer_does() {
        let person = Person {
            address: "info@münchen.example".to_owned(),
            ..ann()
        };
        for text in ["Info@MÜNCHEN.example", "to=info%40M%C3%9CNCHEN.example"] {
            assert!(person.is_named_in(text), "{text}");
        }
        assert!(!person.is_named_in("info@mUnchen.example"));
    }

    #[test]
    fn a_message_is_its_readers_and_not_its_senders() {
        let ann = ann();
        let mail = |from: &str, to: &str, text: &str| json!({ "email": { "from": from, "to": [to], "cc": [], "text": text } });
        let (me, ben, site) = (
            "Site <Ann@example.com>",
            "ben@example.com",
            "site@example.com",
        );
        for (payload, beside, theirs) in [
            (mail(me, ben, "Write to ann@example.com"), true, false),
            (mail(me, "ann@example.com", ""), false, true),
            (mail(site, "ann@example.com", ""), false, true),
            (mail(site, ben, "Ann@example.com wrote"), false, true),
            (mail(site, ben, ""), true, true),
            (mail(site, ben, ""), false, false),
        ] {
            assert_eq!(is_theirs(&ann, &payload, beside), theirs, "{payload}");
        }
        // Once hers as a sender: still its reader's, however often she is erased.
        let mut was_hers = mail(site, ben, "Ann@example.com wrote");
        was_hers["sender_erased"] = json!(true);
        assert!(!is_theirs(&ann, &was_hers, true));
        was_hers["email"]["cc"] = json!(["ann@example.com"]);
        assert!(is_theirs(&ann, &was_hers, false));
    }

    #[test]
    fn a_plugins_words_are_one_plain_line() {
        assert_eq!(plain(" a\n\u{1b}[31mb\u{202e}c\u{200b}\td "), "a [31mb c d");
        assert_eq!(plain("\u{202e}\n"), "");
        let long = plain(&"é".repeat(5_000));
        assert_eq!(long.chars().count(), asked::MAX_LEFT_CHARS);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn ids_are_found_wherever_they_are_written() {
        let (one, two) = (Uuid::from_u128(1), Uuid::from_u128(u128::MAX));
        let mut found = BTreeSet::new();
        let value = json!({ "a": [one], "b": { "c": format!("é/files/{two}-x"), "d": "1-2-3" } });
        ids_in(&value, &mut found);
        assert_eq!(found, BTreeSet::from([one, two]));
    }
}
