//! Durable delivery: the [`Mailer`] enqueues a [`SendMail`] job per message; the job's
//! handler sends it through the [`Transport`].
//!
//! For each attempt, in order:
//!
//! 1. **Already sent?** A message id recorded in `mail_deliveries` is not sent again.
//! 2. **Suppressed recipients** are dropped (matched by [`Mailbox::canonical`]: case,
//!    `+tag` sub-addresses and IDNA forms of one mailbox are one entry); with none left,
//!    nothing is sent.
//! 3. **Rate limits** (fixed windows, per [`MailClass`]: per recipient mailbox per hour and
//!    per class per minute, the latter counting recipients): over a limit, the job is
//!    deferred to the end of the window without spending an attempt. Each class has its
//!    own budgets, so sign-up mail can never use up what password resets need.
//!
//! Mail a client's request causes is admitted before it is enqueued
//! ([`Mailer::send_for`], and the account requests): see [`admission`](crate::admission).
//! 4. **Claim the send** ([`JobContext::claim_effect`], fenced by the job's lease): an
//!    attempt whose lease was lost does not send, so no two attempts have it under way at once. The
//!    claim of an attempt that was stopped half-way (a time limit, a shutdown, a crash) is taken
//!    away by a later one, once whatever it had begun must be over: such a send is one that broke
//!    off, and is tried again like it, with the same message id ([`Delivery::settle`]).
//! 5. **Send.** A permanent refusal (5xx) makes the job dead at once; a transient one
//!    releases the claim and is retried with backoff. A message that was certainly not taken
//!    does not count against what its recipients may receive. No step with the server takes longer
//!    than the transport's patience (`mail.timeout_secs`), nor than a third of the time limit of an
//!    attempt (`jobs.timeout_secs`): there are two, so an attempt sees the end of both.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::{Db, Timestamp, Tx, insert_ignore, upsert};
use corlith_jobs::{
    AbandonedEffect, EffectClaim, Enqueued, Job, JobContext, JobError, Jobs, NewJob, Producer,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::address::Mailbox;
use crate::admission::{AdmissionLimits, MailClass};
use crate::limits::{self, Bucket, ClientKey};
use crate::message::Email;
use crate::template::Templates;
use crate::transport::{FailureKind, SendError, Transport};

/// Delivery options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailerConfig {
    /// The sender of composed messages.
    pub from: Mailbox,
    pub reply_to: Option<Mailbox>,
    /// Messages one recipient mailbox may receive per hour, per [`MailClass`].
    pub per_recipient_per_hour: u32,
    /// Recipients per minute of [`MailClass::Notice`] mail (what modules send).
    pub global_per_minute: u32,
    /// Recipients per minute of [`MailClass::Reset`] mail: its own budget, which no other
    /// class can use up.
    pub reset_per_minute: u32,
    /// Recipients per minute of [`MailClass::Verification`] (sign-up) mail; as many again of each
    /// of [`MailClass::OwnAddress`] and [`MailClass::NewAddress`], counted apart.
    pub verification_per_minute: u32,
    /// Admission of requests made on a client's behalf, per class (see
    /// [`admission`](crate::admission)).
    pub admission: AdmissionLimits,
    /// Delivery attempts before a message is dead.
    pub max_attempts: u32,
}

/// The job that sends one message.
#[derive(Clone, Serialize, Deserialize)]
pub struct SendMail {
    pub email: Email,
    /// Whose budgets it is sent from.
    #[serde(default)]
    pub class: MailClass,
    /// It was in the name of a sender whose data have been erased since. So it is its readers'
    /// message, whomever it speaks of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sender_erased: bool,
}

impl fmt::Debug for SendMail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendMail")
            .field("email", &self.email)
            .field("class", &self.class)
            .finish()
    }
}

impl Job for SendMail {
    const TYPE: &'static str = "mail.send";
    const QUEUE: &'static str = QUEUE;
    /// Sent mail is the bulk of the queue's history: kept an hour.
    const SUCCEEDED_RETENTION: Option<Duration> = Some(SUCCEEDED_RETENTION);

    /// The message id and the number of recipients; no addresses, subject or body.
    fn summary(&self) -> Value {
        json!({
            "message_id": self.email.message_id,
            "recipients": self.email.recipient_count(),
        })
    }
}

/// The queue mail jobs go to; workers must serve it.
pub const QUEUE: &str = "mail";
/// The queue password-reset requests wait on (feature `auth`): a lane of their own, so slow
/// sign-up or module mail never holds the workers that send them (eighth review Y1). Workers
/// must serve it too.
pub const RESET_QUEUE: &str = "mail_resets";
/// The longest one password-reset send may take (ninth review Z2): the reset lane is never
/// held by a slow relay for `mail.timeout_secs`.
pub const RESET_SEND_DEADLINE: Duration = Duration::from_secs(15);
/// How long succeeded mail jobs are kept (see `Job::SUCCEEDED_RETENTION`).
pub const SUCCEEDED_RETENTION: Duration = Duration::from_secs(3600);

/// Why an address is suppressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionReason {
    Bounce,
    Complaint,
    Manual,
}

impl SuppressionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bounce => "bounce",
            Self::Complaint => "complaint",
            Self::Manual => "manual",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Bounce, Self::Complaint, Self::Manual]
            .into_iter()
            .find(|reason| reason.as_str() == text)
    }
}

/// A suppressed address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suppression {
    /// Lower-cased.
    pub address: String,
    pub reason: SuppressionReason,
    pub created_at: DateTime<Utc>,
}

/// Sends mail through background jobs. Cheap to clone.
#[derive(Clone)]
pub struct Mailer {
    jobs: Jobs,
    producer: Producer,
    templates: Templates,
    delivery: Arc<Delivery>,
}

impl fmt::Debug for Mailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mailer")
            .field("transport", &self.delivery.transport)
            .field("config", &self.delivery.config)
            .finish_non_exhaustive()
    }
}

/// What the job handler needs.
#[derive(Debug)]
struct Delivery {
    db: Db,
    transport: Arc<dyn Transport>,
    config: MailerConfig,
    /// How long an attempt at a job may take.
    attempt: Duration,
}

const DELIVERIES: &str = "mail_deliveries";
const SUPPRESSIONS: &str = "mail_suppressions";
/// The side effect a delivery claims before it hands a message to the transport.
const SEND_EFFECT: &str = "mail.send";
/// What a claimed send may take besides the send itself, before it is sure to be over.
const SETTLED_AFTER: Duration = Duration::from_secs(5);
/// Tries of an admitted enqueue that failed with a storage error (deadlock, busy).
const ADMIT_ATTEMPTS: u32 = 4;
/// What a request refused because its producer's quota of waiting jobs is full answers.
pub(crate) const BUSY_RETRY: Duration = Duration::from_secs(60);
/// The longest window of the delivery budgets (every recipient's hourly allowance).
const DELIVERY_WINDOW: Duration = Duration::from_secs(3600);

/// The outcome of a request made on a client's behalf ([`Mailer::send_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admitted {
    Queued(Enqueued),
    /// Over the client's or the class's admission limit (or the queue is full): nothing
    /// was written.
    Throttled {
        retry_after: Duration,
    },
}

impl Mailer {
    /// A mailer delivering through `transport`, enqueueing as `producer` (the mail module's
    /// producer, minted with [`grants`](crate::grants)). Registers the [`SendMail`] handler
    /// on `jobs`, so build one mailer per jobs system.
    pub fn new(
        jobs: Jobs,
        producer: Producer,
        transport: Arc<dyn Transport>,
        templates: Templates,
        config: MailerConfig,
    ) -> Result<Self> {
        if config.per_recipient_per_hour == 0
            || config.global_per_minute == 0
            || config.reset_per_minute == 0
            || config.verification_per_minute == 0
            || config.max_attempts == 0
        {
            return Err(Error::config(
                "mail limits and attempts must be greater than zero",
            ));
        }
        config.admission.validate()?;
        if !producer.grants().allows_type(SendMail::TYPE) {
            return Err(Error::config(format!(
                "the mail producer must be granted `{}` (`corlith_mail::grants()`)",
                SendMail::TYPE
            )));
        }
        let delivery = Arc::new(Delivery {
            attempt: jobs.config().timeout,
            db: jobs.db().clone(),
            transport,
            config,
        });
        let handler = Arc::clone(&delivery);
        jobs.register::<SendMail, _>(move |job: SendMail, ctx: JobContext| {
            let delivery = Arc::clone(&handler);
            async move {
                if delivery.already_sent(&job.email.message_id).await? {
                    return Ok(());
                }
                delivery.settle(job.class, &job, &ctx).await?;
                let delivered = delivery.deliver(job.email, job.class, false, &ctx).await;
                delivered.map_err(|failed| failed.error)
            }
        })?;
        Ok(Self {
            jobs,
            producer,
            templates,
            delivery,
        })
    }

    pub fn templates(&self) -> &Templates {
        &self.templates
    }

    pub fn config(&self) -> &MailerConfig {
        &self.delivery.config
    }

    /// A message to `to` from template `name` rendered with `context`, from the configured
    /// sender. `sensitive` marks a body holding a secret (see [`Email::sensitive`]).
    pub fn compose(
        &self,
        name: &str,
        to: Mailbox,
        context: &impl Serialize,
        sensitive: bool,
    ) -> Result<Email> {
        let rendered = self.templates.render(name, context)?;
        let config = &self.delivery.config;
        let mut builder = Email::builder(config.from.clone())
            .to(to)
            .subject(rendered.subject)
            .text(rendered.text);
        if let Some(html) = rendered.html {
            builder = builder.html(html);
        }
        if let Some(reply_to) = &config.reply_to {
            builder = builder.reply_to(reply_to.clone());
        }
        if sensitive {
            builder = builder.sensitive();
        }
        builder.build()
    }

    fn job(&self, email: Email) -> Result<NewJob> {
        email.validate()?;
        if email.recipient_count() > self.delivery.config.global_per_minute as usize {
            return Err(Error::invalid("to", msg!("mail-recipients-limit")));
        }
        let key = format!("mail:{}", email.message_id);
        let sensitive = email.sensitive;
        let job = SendMail {
            email,
            class: MailClass::Notice,
            sender_erased: false,
        };
        let mut job = NewJob::new(&self.producer, &job)?
            .max_attempts(self.delivery.config.max_attempts)
            .unique_key(key);
        if sensitive {
            job = job.sensitive();
        }
        Ok(job)
    }

    /// Send `email` now, from inside the job `ctx` belongs to, through the same steps as a
    /// queued message (suppression, the budgets of `class`, a send claimed once through the
    /// job's lease). For messages that must never be stored, such as account links. `again` says
    /// that an earlier attempt failed: then the server is asked first whether it is there
    /// ([`Transport::reach`]), so that an outage is not taken for a message cut off.
    #[cfg(feature = "auth")]
    pub(crate) async fn deliver_in_job(
        &self,
        email: Email,
        class: MailClass,
        again: bool,
        ctx: &JobContext,
    ) -> std::result::Result<(), Undelivered> {
        self.delivery.deliver(email, class, again, ctx).await
    }

    /// [`Delivery::settle`], for a job that calls [`deliver_in_job`](Self::deliver_in_job).
    #[cfg(feature = "auth")]
    pub(crate) async fn settle_in_job(
        &self,
        class: MailClass,
        after: &impl Serialize,
        ctx: &JobContext,
    ) -> std::result::Result<bool, JobError> {
        self.delivery.settle(class, after, ctx).await
    }

    /// Whether message `id` is recorded as sent.
    #[cfg(feature = "auth")]
    pub(crate) async fn was_sent(&self, id: &str) -> Result<bool> {
        self.delivery.already_sent(id).await
    }

    #[cfg(feature = "auth")]
    pub(crate) fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Queue `email` for delivery (its own transaction), as mail the site itself decided to
    /// send (a digest, an administrator's message). Returns at once; enqueueing the same
    /// message id again while it is queued is a no-op. Mail a client's request causes (a
    /// contact form, an invitation) goes through [`send_for`](Self::send_for) instead.
    pub async fn send(&self, email: Email) -> Result<Enqueued> {
        let job = self.job(email)?;
        self.jobs.enqueue(job).await
    }

    /// Queue `email` inside the caller's transaction: it is sent only if `tx` commits. Like
    /// [`send`](Self::send), for mail the site itself decided to send.
    pub async fn send_in(&self, tx: &mut Tx, email: Email) -> Result<Enqueued> {
        let job = self.job(email)?;
        self.jobs.enqueue_in(tx, job).await
    }

    /// Queue `email` on behalf of `client` (whose request caused it): admitted only within
    /// the client's and the notice class's admission limits, checked and charged in the
    /// enqueue's transaction, so no client can grow the queue or use up the budget others
    /// need.
    pub async fn send_for(&self, client: &ClientKey, email: Email) -> Result<Admitted> {
        let recipients = recipients_digest(email.recipients().map(Mailbox::canonical));
        let job = self.job(email)?;
        self.admit_and_enqueue(MailClass::Notice, client, &recipients, job, None)
            .await
    }

    /// Charge one request of `class` from `client`, then enqueue `job`, in one transaction:
    /// throttled (nothing written) when over a limit or when the producer's quota of
    /// waiting jobs is full. Past the buckets, `overflow` is enqueued instead when given
    /// (bounded by how many wait), otherwise the class's reserve is charged (see
    /// [`admission`](crate::admission)). The same statements whatever the job's recipient.
    pub(crate) async fn admit_and_enqueue(
        &self,
        class: MailClass,
        client: &ClientKey,
        recipient: &str,
        job: NewJob,
        overflow: Option<Overflow>,
    ) -> Result<Admitted> {
        let limits = &self.delivery.config.admission;
        let plan = AdmissionPlan {
            client: limits.client_buckets(class, client),
            global: limits.global_bucket(class),
            past: match &overflow {
                Some(_) => limits.overflow_bucket(class),
                None => limits.reserve_bucket(class),
            },
            shares: match &overflow {
                Some(_) => limits.overflow_shares(class, client),
                None => Vec::new(),
            },
            group: match &overflow {
                Some(_) => limits.overflow_group(class, client),
                None => None,
            },
            recipient: limits.recipient_bucket(class, recipient),
        };
        let mut attempt = 1;
        loop {
            match self.try_admit(&plan, job.clone(), overflow.clone()).await {
                Err(Error::Storage(error)) if attempt < ADMIT_ATTEMPTS => {
                    tracing::debug!(%error, attempt, "admitting a mail request failed; retrying");
                    tokio::time::sleep(Duration::from_millis(10 << attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    /// Charge one request of `class` to `account` alone, then enqueue `job`, in one transaction:
    /// throttled (nothing written) past [`AdmissionLimits::per_client`] of them per window or when
    /// the producer's quota of waiting jobs is full.
    #[cfg(feature = "auth")]
    pub(crate) async fn admit_account_and_enqueue(
        &self,
        class: MailClass,
        account: uuid::Uuid,
        job: NewJob,
    ) -> Result<Admitted> {
        let limits = &self.delivery.config.admission;
        // An account's key has no network, so this is its one bucket.
        let buckets = limits.client_buckets(class, &ClientKey::of_account(account));
        let mut attempt = 1;
        loop {
            match self.try_admit_account(&buckets, job.clone()).await {
                Err(Error::Storage(error)) if attempt < ADMIT_ATTEMPTS => {
                    tracing::debug!(%error, attempt, "admitting a mail request failed; retrying");
                    tokio::time::sleep(Duration::from_millis(10 << attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    #[cfg(feature = "auth")]
    async fn try_admit_account(&self, buckets: &[Bucket], job: NewJob) -> Result<Admitted> {
        let now = self.jobs.now().await?;
        let mut tx = self.delivery.db.begin_write().await?;
        if let Some(retry_after) = limits::charge(&mut tx, buckets.to_vec(), now).await? {
            tx.rollback().await?;
            return Ok(Admitted::Throttled { retry_after });
        }
        self.enqueue_admitted(tx, job).await
    }

    async fn try_admit(
        &self,
        plan: &AdmissionPlan,
        job: NewJob,
        overflow: Option<Overflow>,
    ) -> Result<Admitted> {
        let now = self.jobs.now().await?;
        let mut tx = self.delivery.db.begin_write().await?;
        let mut buckets = plan.client.clone();
        buckets.push(plan.global.clone());
        // Touched (not charged) by every request, so their rows exist before any request needs
        // them: whether a request creates a shared row (the class's overflow, a network's share
        // of it) never depends on who asked or about whom.
        for bucket in std::iter::once(&plan.past)
            .chain(&plan.shares)
            .chain(&plan.group)
        {
            buckets.push(Bucket {
                cost: 0,
                ..bucket.clone()
            });
        }
        let mut job = job;
        if limits::charge_detailed(&mut tx, buckets, now)
            .await?
            .is_some()
        {
            // Whichever bucket blocked (the client's, its network's or the class's ceiling),
            // the per-recipient allowance applies, charged to none of them (sixth review W6):
            // one request per address asked about and window. The same work whether or not the
            // address has an account.
            // Past them, an account request becomes an overflow job and anything else draws
            // from the class's reserve. The overflow is bounded by counts of admissions only
            // (the class's per minute, and each client's and network's share of it; eighth
            // review Y1, Y2): never by how many earlier jobs are unfinished, which would make
            // the answer depend on how long they take.
            let mut past = vec![plan.recipient.clone(), plan.past.clone()];
            past.extend(plan.shares.iter().cloned());
            let mut fallback = limits::charge_detailed(&mut tx, past, now).await?;
            // The overflow itself is full for the minute: the client's prefix group's place
            // instead (ninth review Z2), with the same recipient allowance and shares.
            if let (Some(blocked), Some(group)) = (&fallback, &plan.group)
                && blocked.bucket == plan.past.name
            {
                let mut instead = vec![plan.recipient.clone(), group.clone()];
                instead.extend(plan.shares.iter().cloned());
                fallback = limits::charge_detailed(&mut tx, instead, now).await?;
            }
            if let Some(overflow) = overflow {
                job = overflow.job;
            }
            if let Some(blocked) = fallback {
                tx.rollback().await?;
                return Ok(Admitted::Throttled {
                    retry_after: blocked.wait,
                });
            }
        }
        self.enqueue_admitted(tx, job).await
    }

    /// Enqueue `job` in `tx`, where its request was charged, and commit; roll back when it cannot
    /// be.
    async fn enqueue_admitted(&self, mut tx: Tx, job: NewJob) -> Result<Admitted> {
        match self.jobs.enqueue_in(&mut tx, job).await {
            Ok(enqueued) => {
                tx.commit().await?;
                self.jobs.wake();
                Ok(Admitted::Queued(enqueued))
            }
            // The producer's quota of waiting jobs is full: the same for every address.
            Err(Error::Validation(errors)) if !errors.get("producer").is_empty() => {
                tx.rollback().await?;
                Ok(Admitted::Throttled {
                    retry_after: BUSY_RETRY,
                })
            }
            Err(error) => {
                tx.rollback().await?;
                Err(error)
            }
        }
    }

    /// Stop all mail to `address` (replaces an earlier entry's reason).
    pub async fn suppress(&self, address: &str, reason: SuppressionReason) -> Result<()> {
        let address = Mailbox::parse(address)?.canonical();
        let now = Timestamp::saturating(self.jobs.now().await?);
        self.delivery
            .db
            .execute(
                &Query::insert()
                    .into_table(SUPPRESSIONS)
                    .columns(["address", "reason", "created_at"])
                    .values([address.into(), reason.as_str().into(), now.into()])
                    .map_err(Error::internal)?
                    .on_conflict(upsert(&["address"], &["reason", "created_at"]))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// Allow mail to `address` again. Returns whether it was suppressed.
    pub async fn unsuppress(&self, address: &str) -> Result<bool> {
        let address = Mailbox::parse(address)?.canonical();
        let removed = self
            .delivery
            .db
            .execute(
                &Query::delete()
                    .from_table(SUPPRESSIONS)
                    .and_where(Expr::col("address").eq(address))
                    .to_owned(),
            )
            .await?;
        Ok(removed > 0)
    }

    /// Delete what the mailer keeps only for a while (seventh review X10): rate counters whose
    /// window started more than `counters` ago (give at least the longest window in use: an
    /// hour for delivery, [`AdmissionLimits::window`] for admission), and delivery records
    /// older than `deliveries` (they stop a message being sent twice while its job can still
    /// run again; give more than the jobs' retention). Returns how many rows went. Run on a
    /// schedule by the application.
    pub async fn prune(&self, counters: Duration, deliveries: Duration) -> Result<u64> {
        // Never a counter whose window has not ended, whatever retention the caller gives
        // (eighth review Y6: an admission window over a day would otherwise be reset early).
        let counters = counters
            .max(self.delivery.config.admission.longest_window())
            .max(DELIVERY_WINDOW);
        let now = self.jobs.now().await?;
        let before = |age: Duration| {
            Timestamp::saturating(
                chrono::TimeDelta::from_std(age)
                    .ok()
                    .and_then(|age| now.checked_sub_signed(age))
                    .unwrap_or(DateTime::<Utc>::MIN_UTC),
            )
        };
        let counters = self
            .delivery
            .db
            .execute(
                &Query::delete()
                    .from_table(limits::RATES)
                    .and_where(Expr::col("window_start").lt(before(counters)))
                    .to_owned(),
            )
            .await?;
        let deliveries = self
            .delivery
            .db
            .execute(
                &Query::delete()
                    .from_table(DELIVERIES)
                    .and_where(Expr::col("sent_at").lt(before(deliveries)))
                    .to_owned(),
            )
            .await?;
        Ok(counters + deliveries)
    }

    pub async fn is_suppressed(&self, address: &str) -> Result<bool> {
        let address = Mailbox::parse(address)?.canonical();
        Ok(!self.delivery.suppressed(&[address]).await?.is_empty())
    }

    /// Why and since when mail to `address` is stopped, if it is.
    pub async fn suppression(&self, address: &str) -> Result<Option<Suppression>> {
        let address = Mailbox::parse(address)?.canonical();
        let row: Option<(String, Timestamp)> = self
            .delivery
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["reason", "created_at"])
                    .from(SUPPRESSIONS)
                    .and_where(Expr::col("address").eq(address.as_str()))
                    .to_owned(),
            )
            .await?;
        row.map(|(reason, created_at)| {
            Ok(Suppression {
                address,
                reason: SuppressionReason::parse(&reason).ok_or_else(|| {
                    Error::storage(format!("unknown suppression reason `{reason}`"))
                })?,
                created_at: created_at.as_datetime(),
            })
        })
        .transpose()
    }

    /// Suppressed addresses, newest first.
    pub async fn suppressions(&self, limit: u32, offset: u32) -> Result<Vec<Suppression>> {
        let rows: Vec<(String, String, Timestamp)> = self
            .delivery
            .db
            .fetch_all(
                &Query::select()
                    .columns(["address", "reason", "created_at"])
                    .from(SUPPRESSIONS)
                    .order_by("created_at", Order::Desc)
                    .order_by("address", Order::Asc)
                    .limit(u64::from(limit.clamp(1, 500)))
                    .offset(u64::from(offset))
                    .to_owned(),
            )
            .await?;
        rows.into_iter()
            .map(|(address, reason, created_at)| {
                Ok(Suppression {
                    address,
                    reason: SuppressionReason::parse(&reason).ok_or_else(|| {
                        Error::storage(format!("unknown suppression reason `{reason}`"))
                    })?,
                    created_at: created_at.as_datetime(),
                })
            })
            .collect()
    }
}

/// The buckets one admission is charged to (see [`crate::admission`]).
struct AdmissionPlan {
    /// The client's and its network's.
    client: Vec<Bucket>,
    /// The class's global ceiling.
    global: Bucket,
    /// What bounds the requests admitted past the buckets above: the class's overflow (when
    /// the request has an overflow job) or its reserve.
    past: Bucket,
    /// The client's and its network's shares of the overflow (none for the reserve).
    shares: Vec<Bucket>,
    /// The client's prefix group's place once the overflow is full (ninth review Z2; none
    /// for the reserve, or when the client's address is not known).
    group: Option<Bucket>,
    /// The strict allowance of the address asked about, used when a bucket above blocked.
    recipient: Bucket,
}

/// The job to queue instead when a request is admitted past the buckets.
#[derive(Clone)]
pub(crate) struct Overflow {
    pub job: NewJob,
}

/// A digest of the (canonical) addresses a request asks about, so the table holds no addresses.
pub(crate) fn recipients_digest(canonical: impl IntoIterator<Item = String>) -> String {
    let mut addresses: Vec<String> = canonical.into_iter().collect();
    addresses.sort();
    addresses.dedup();
    hex::encode(Sha256::digest(addresses.join("\n").as_bytes()))
}

/// Why a message did not go out, as far as anybody can tell.
#[derive(Debug)]
pub(crate) struct Undelivered {
    pub error: JobError,
    /// The server may have taken it all the same ([`FailureKind::CutOff`]).
    #[cfg_attr(not(feature = "auth"), allow(dead_code))]
    pub cut_off: bool,
}

impl From<JobError> for Undelivered {
    fn from(error: JobError) -> Self {
        Self {
            error,
            cut_off: false,
        }
    }
}

impl From<Error> for Undelivered {
    fn from(error: Error) -> Self {
        JobError::from(error).into()
    }
}

impl From<SendError> for Undelivered {
    fn from(error: SendError) -> Self {
        Self {
            cut_off: error.kind == FailureKind::CutOff,
            error: match error.kind {
                FailureKind::Permanent => JobError::Permanent(error.message),
                FailureKind::Transient | FailureKind::CutOff => JobError::Retry(error.message),
            },
        }
    }
}

/// The rate bucket of a recipient for one class of mail: a digest, so the table holds no
/// addresses, and one per class, so one class cannot use up a recipient's allowance of
/// another (sign-up notices aimed at a victim's address cannot block their reset).
fn recipient_bucket(class: MailClass, folded: &str) -> String {
    format!(
        "rcpt:{}:{}",
        class.code(),
        hex::encode(Sha256::digest(folded.as_bytes()))
    )
}

impl Delivery {
    /// Send `email` once: see the module documentation for the steps. The send itself is
    /// a side effect claimed through the job's lease ([`JobContext::claim_effect`]), so
    /// a job that two instances run (a lost lease) is sent by one of them.
    pub(crate) async fn deliver(
        &self,
        email: Email,
        class: MailClass,
        again: bool,
        ctx: &JobContext,
    ) -> std::result::Result<(), Undelivered> {
        email
            .validate()
            .map_err(|error| JobError::permanent(format!("invalid message: {error}")))?;
        self.check_global(&email, class)?;
        if self.already_sent(&email.message_id).await? {
            tracing::info!(message_id = %email.message_id, "message already sent; not sending again");
            return Ok(());
        }
        let Some(email) = self.without_suppressed(email).await? else {
            return Ok(());
        };
        if again {
            self.within(class, self.transport.reach(), SendError::transient)
                .await?;
        }
        let now = ctx.now().await?;
        if let Some(wait) = self.admit(&email, class, now).await? {
            return Err(JobError::Defer(wait).into());
        }
        if ctx.claim_effect(SEND_EFFECT).await? == EffectClaim::AlreadyClaimed {
            // `settle` took away what an earlier attempt left, so this is not to be. Whatever it
            // is, the message is not known to be sent.
            return Err(JobError::retry("another attempt is sending this message").into());
        }
        // A send cut off is retried later, like any transient failure.
        let sent = self
            .within(class, self.transport.send(&email), SendError::cut_off)
            .await;
        match sent {
            Ok(()) => {
                if let Err(error) = self.record_sent(&email, now).await {
                    // The message is out; failing the job would send it again.
                    tracing::error!(%error, message_id = %email.message_id, "recording a sent message failed");
                }
                Ok(())
            }
            Err(error) => {
                // Refused for good, so nothing went out: an administrator's retry may send it. Or
                // the server did not accept the message, so a later attempt may.
                ctx.release_effect(SEND_EFFECT).await?;
                if error.kind != FailureKind::CutOff
                    && let Err(error) = self.refund(&email, class, now).await
                {
                    tracing::warn!(%error, "a message that was not sent stays counted");
                }
                Err(error.into())
            }
        }
    }

    /// Before a job of `class` delivers: what an attempt that is gone (eighty-third review BX1) left
    /// behind. `true`: it was stopped with a message under way, which may have arrived; its claim is
    /// gone, and `after` is the job's payload now. While that send could still be going on, the
    /// error puts the job off.
    async fn settle(
        &self,
        class: MailClass,
        after: &impl Serialize,
        ctx: &JobContext,
    ) -> std::result::Result<bool, JobError> {
        let settled = self.patience(class) + SETTLED_AFTER;
        match ctx
            .clear_abandoned_effect(SEND_EFFECT, settled, after)
            .await?
        {
            AbandonedEffect::None => Ok(false),
            AbandonedEffect::Settling(left) => Err(JobError::Defer(left)),
            AbandonedEffect::Cleared => {
                tracing::warn!(job_id = %ctx.id(), "an attempt was stopped while it sent a message, which may have arrived");
                Ok(true)
            }
        }
    }

    /// How long one step with the server may take for mail of `class`: what the transport allows
    /// itself, and never so long that the two steps of an attempt do not fit into its time. A reset
    /// waits on its own lane: no step holds it longer than [`RESET_SEND_DEADLINE`], whatever
    /// `mail.timeout_secs` is (ninth review Z2).
    fn patience(&self, class: MailClass) -> Duration {
        let most = self.transport.patience().min(self.attempt / 3);
        if class == MailClass::Reset {
            most.min(RESET_SEND_DEADLINE)
        } else {
            most
        }
    }

    /// `step` with the server, for mail of `class`; `late` makes the error when it takes too long
    /// ([`patience`](Self::patience)).
    async fn within(
        &self,
        class: MailClass,
        step: impl Future<Output = std::result::Result<(), SendError>>,
        late: fn(String) -> SendError,
    ) -> std::result::Result<(), SendError> {
        let patience = self.patience(class);
        tokio::time::timeout(patience, step)
            .await
            .unwrap_or_else(|_| {
                Err(late(format!(
                    "the {} send did not complete within {}s",
                    class.as_str(),
                    patience.as_secs_f64()
                )))
            })
    }

    /// The per-minute budget of `class`.
    fn per_minute(&self, class: MailClass) -> u32 {
        match class {
            MailClass::Notice => self.config.global_per_minute,
            MailClass::Reset => self.config.reset_per_minute,
            MailClass::Verification | MailClass::OwnAddress | MailClass::NewAddress => {
                self.config.verification_per_minute
            }
        }
    }

    /// A message with more recipients than its class's budget allows per window could
    /// never be admitted: refused for good.
    fn check_global(&self, email: &Email, class: MailClass) -> std::result::Result<(), JobError> {
        let limit = self.per_minute(class);
        if email.recipient_count() > limit as usize {
            return Err(JobError::permanent(format!(
                "the message has more recipients than the {} limit of {limit} per minute",
                class.as_str()
            )));
        }
        Ok(())
    }

    async fn already_sent(&self, message_id: &str) -> Result<bool> {
        let row: Option<(String,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("message_id")
                    .from(DELIVERIES)
                    .and_where(Expr::col("message_id").eq(message_id))
                    .to_owned(),
            )
            .await?;
        Ok(row.is_some())
    }

    async fn record_sent(&self, email: &Email, now: DateTime<Utc>) -> Result<()> {
        self.db
            .execute(
                &Query::insert()
                    .into_table(DELIVERIES)
                    .columns(["message_id", "recipients", "sent_at"])
                    .values([
                        email.message_id.as_str().into(),
                        i32::try_from(email.recipient_count())
                            .unwrap_or(i32::MAX)
                            .into(),
                        Timestamp::saturating(now).into(),
                    ])
                    .map_err(Error::internal)?
                    .on_conflict(insert_ignore(&["message_id"]))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// The folded addresses among `addresses` that are suppressed.
    async fn suppressed(&self, addresses: &[String]) -> Result<Vec<String>> {
        if addresses.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("address")
                    .from(SUPPRESSIONS)
                    .and_where(Expr::col("address").is_in(addresses.iter().map(String::as_str)))
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(address,)| address).collect())
    }

    /// `email` without suppressed recipients; `None` if none are left.
    async fn without_suppressed(&self, mut email: Email) -> Result<Option<Email>> {
        let folded: Vec<String> = email.recipients().map(Mailbox::canonical).collect();
        let suppressed = self.suppressed(&folded).await?;
        if suppressed.is_empty() {
            return Ok(Some(email));
        }
        let keep = |mailbox: &Mailbox| !suppressed.contains(&mailbox.canonical());
        email.to.retain(keep);
        email.cc.retain(keep);
        email.bcc.retain(keep);
        tracing::info!(
            message_id = %email.message_id,
            dropped = suppressed.len(),
            "suppressed recipients dropped"
        );
        Ok((email.recipient_count() > 0).then_some(email))
    }

    fn recipient_buckets(&self, email: &Email, class: MailClass) -> Vec<Bucket> {
        email
            .recipients()
            .map(|mailbox| Bucket {
                name: recipient_bucket(class, &mailbox.canonical()),
                limit: self.config.per_recipient_per_hour,
                window: DELIVERY_WINDOW,
                cost: 1,
            })
            .collect()
    }

    /// The recipients of this message, counted at `charged`, did not get it. The budget of its
    /// class stays spent: the server had the work.
    async fn refund(&self, email: &Email, class: MailClass, charged: DateTime<Utc>) -> Result<()> {
        let mut tx = self.db.begin_write().await?;
        limits::refund(&mut tx, self.recipient_buckets(email, class), charged).await?;
        tx.commit().await
    }

    /// Count this message against every bucket of its class it falls in, or return how
    /// long to wait if any bucket is full (then nothing is counted).
    async fn admit(
        &self,
        email: &Email,
        class: MailClass,
        now: DateTime<Utc>,
    ) -> Result<Option<Duration>> {
        // One bucket per recipient mailbox, and the class's global bucket, which counts
        // recipients (each is a delivery), so a Bcc list cannot multiply it.
        let recipients = i64::try_from(email.recipient_count()).unwrap_or(i64::MAX);
        let mut buckets = self.recipient_buckets(email, class);
        buckets.push(Bucket {
            name: format!("global:{}", class.as_str()),
            limit: self.per_minute(class),
            window: Duration::from_secs(60),
            cost: recipients,
        });
        let mut tx = self.db.begin_write().await?;
        let wait = limits::charge(&mut tx, buckets, now).await?;
        if wait.is_some() {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        Ok(wait)
    }
}

#[cfg(test)]
mod tests {
    use corlith_jobs::Grants;
    use corlith_jobs::testing::{InlineRunner, ManualClock};

    use super::*;
    use crate::testing::MemoryTransport;

    /// A job that delivers while an earlier attempt's claim of the send stands.
    #[derive(Serialize, Deserialize)]
    struct Twice;

    impl Job for Twice {
        const TYPE: &'static str = "test.twice";
    }

    /// A send that is claimed is not made, and does not read as made (eighty-third review BX1).
    #[corlith_db::test]
    async fn a_claimed_send_is_neither_made_nor_done(db: Db) {
        db.migrate(corlith_jobs::SCHEMA).await.expect("jobs schema");
        db.migrate(crate::SCHEMA).await.expect("mail schema");
        let clock = ManualClock::new();
        let transport = MemoryTransport::new();
        let delivery = Arc::new(Delivery {
            db: db.clone(),
            transport: Arc::new(transport.clone()),
            config: MailerConfig {
                from: Mailbox::parse("site@example.com").expect("valid"),
                reply_to: None,
                per_recipient_per_hour: 3,
                global_per_minute: 100,
                reset_per_minute: 100,
                verification_per_minute: 100,
                admission: crate::AdmissionLimits::default(),
                max_attempts: 3,
            },
            attempt: Duration::from_secs(300),
        });
        let (jobs, mint) = Jobs::builder(db).manual_time(clock.shared()).build();
        jobs.register::<Twice, _>(move |_: Twice, ctx: JobContext| {
            let delivery = Arc::clone(&delivery);
            async move {
                if ctx.claim_effect(SEND_EFFECT).await? == EffectClaim::Claimed {
                    return Err(JobError::Retry("stopped".to_owned()));
                }
                let from = Mailbox::parse("site@example.com").expect("valid");
                let email = Email::builder(from)
                    .to(Mailbox::parse("ann@example.com").expect("valid"))
                    .subject("Hello")
                    .text("Text")
                    .build()
                    .expect("valid");
                let sent = delivery.deliver(email, MailClass::Notice, false, &ctx);
                sent.await.map_err(|failed| failed.error)
            }
        })
        .expect("registers");
        let producer = mint.module("test", Grants::new().job::<Twice>());
        let job = NewJob::new(&producer.expect("valid"), &Twice).expect("builds");
        jobs.enqueue(job).await.expect("queued");
        for _ in 0..2 {
            let ran = InlineRunner::new(jobs.clone()).run_due().await;
            assert_eq!(ran.expect("runs").retried, 1);
            clock.advance(Duration::from_secs(3600));
        }
        assert!(transport.sent().is_empty());
    }

    #[test]
    fn buckets_and_reasons() {
        let bucket = recipient_bucket(MailClass::Reset, "alice@example.com");
        assert_eq!(bucket.len(), 71);
        assert!(bucket.starts_with("rcpt:r:") && !bucket.contains("alice"));
        assert_ne!(
            bucket,
            recipient_bucket(MailClass::Verification, "alice@example.com")
        );
        for reason in [
            SuppressionReason::Bounce,
            SuppressionReason::Complaint,
            SuppressionReason::Manual,
        ] {
            assert_eq!(SuppressionReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(SuppressionReason::parse("x"), None);
    }
}
