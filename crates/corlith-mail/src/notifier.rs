//! Account mail (feature `auth`): self-service requests that do identical work on the
//! request path whatever the address, and account links that are never stored.
//!
//! **The request path.** [`AccountRequests::request_password_reset`] and
//! [`AccountRequests::request_registration`] check the shape of the input, then enqueue one
//! [`AccountRequest`] job and return. They never look at accounts, so the database writes,
//! the code path and therefore the response time are the same for an address with an
//! account and one without (T12 of the third security review). The job, in a worker, runs
//! the auth flow through the application's [`AccountFlows`] (the authority gate, which audits
//! what it writes), which decides whether there is anything to send.
//!
//! **Tokens are never stored.** The auth flow issues the token inside the job and hands its
//! notice to [`MailNotifier`], which only captures it for the job; the job renders the
//! message and sends it at once through the mailer's delivery steps (suppression, rate
//! limits, a send claimed once through the job's lease). The token exists in the worker's
//! memory and in the sent message, never in a job payload, a dead-letter record or a log
//! (the auth crate stores only its hash). A job that fails before sending is retried and
//! issues a fresh token, which replaces the earlier one; a job that claimed its send is
//! never repeated, so a reset link is mailed at most once per request.
//!
//! **Confirming an address** of an account that is there already
//! ([`AccountRequests::request_address`]) is such a request too: whether the address belongs to
//! somebody else is found out in the job, whose answer nobody sees. Whoever asks is signed in, so
//! the account is counted, not its client, and the mail has classes of its own
//! ([`MailClass::OwnAddress`], [`MailClass::NewAddress`]): no visitor's or other account's requests
//! stand in the way of an account that confirms the address it has (eighty-second review BW1).
//!
//! **Past the admission buckets** (seventh review X2, eighth review Y1, Y2): a request that
//! the client's, its network's or the class's bucket blocks is still admitted once per address
//! asked about and window, as an *overflow* job of its own type ([`ResetOverflow`],
//! [`SignUpOverflow`]), within the class's overflow per minute and the client's and its
//! network's share of it ([`admission`](crate::admission)). Only admissions are counted, never
//! unfinished jobs, so how long a job takes (longer for an address with an account) never
//! decides another request's answer, and no client or network can fill the overflow for the
//! others. Whether a request overflows depends on the client and the buckets, never on the
//! address, and the job's own per-address budget (in the auth flow) bounds what an address
//! with an account receives. Password resets, admitted either way, wait on their own lane
//! ([`RESET_QUEUE`](crate::RESET_QUEUE)).
//!
//! **The language of the mail** is the requester's: the
//! request records the language of the request it was made in
//! ([`corlith_i18n::current_language`], the language the site resolved for it — never a raw
//! header), and the job composes each message in the language the application's
//! [`AccountFlows::messages`] gives for it — the account's own choice, when the address has an
//! account that made one, else the recorded language while the site still has it enabled, else
//! the site language. The value is data from a request: it is checked for shape here (else
//! dropped) and against the site's enabled languages when the job runs, so it can choose only
//! among them; it changes the wording of a message, never what the message is, whom it goes to
//! or whether it is sent, and the request path does the same work whatever it is.
//!
//! The kernel plugs [`MailNotifier`] into `UserService::with_self_service` and serves the
//! sign-up and reset routes with [`AccountRequests`], never by calling the `UserService`
//! request methods on the request path (a notice raised outside an [`AccountRequest`] job is
//! refused and logged).

use std::cell::RefCell;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Weak};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_auth::{
    AccountNotice, AccountNotifier, AddressAsk, RequestOutcome, SecretToken, SignUp,
    fold_identifier, same_address, validate_email, validate_sign_up_email,
};
use corlith_core::{Error, Result};
use corlith_jobs::{EffectClaim, Job, JobContext, JobError, NewJob, Producer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::address::Mailbox;
use crate::admission::MailClass;
use crate::delivery::{
    Admitted, Mailer, Overflow, QUEUE, RESET_QUEUE, SUCCEEDED_RETENTION, recipients_digest,
};
use crate::limits::ClientKey;
use crate::message::Email;
use crate::template;

/// Where the account pages live, for the links in account messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLinks {
    /// The public base URL, no trailing slash (`Settings::app.base_url`).
    pub base_url: String,
    /// Confirms an address; gets `?token=`.
    pub verify_path: String,
    /// Sets a new password; gets `?token=`.
    pub reset_path: String,
    /// Confirms the address of an account that is there already; gets `?token=`.
    pub address_path: String,
    /// Asks for a reset link (no token).
    pub forgot_path: String,
    pub login_path: String,
    pub signup_path: String,
}

impl AccountLinks {
    /// The default paths under `base_url`.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            verify_path: "/account/verify".to_owned(),
            reset_path: "/account/reset".to_owned(),
            address_path: "/account/address/confirm".to_owned(),
            forgot_path: "/account/forgot".to_owned(),
            login_path: "/login".to_owned(),
            signup_path: "/account/register".to_owned(),
        }
    }

    fn page(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Tokens are hex digits and a dot, so they need no encoding.
    fn with_token(&self, path: &str, token: &SecretToken) -> String {
        format!("{}{path}?token={}", self.base_url, token.expose())
    }
}

tokio::task_local! {
    /// The notices raised by the auth flow an [`AccountRequest`] job is running.
    static CAPTURED: RefCell<Vec<AccountNotice>>;
    /// The page a sign-up asked to return to, kept on the mailed links.
    static ONWARD: RefCell<Option<String>>;
}

fn safe_onward(to: Option<String>) -> Option<String> {
    to.filter(|to| {
        to.len() <= 2_000
            && to.starts_with('/')
            && !to.starts_with("//")
            && !to.contains('\\')
            && !to.chars().any(char::is_control)
    })
}

fn query_value(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn current_onward() -> Option<String> {
    ONWARD.try_with(|slot| slot.borrow().clone()).ok().flatten()
}

fn with_onward(url: String) -> String {
    match current_onward() {
        Some(to) if url.contains('?') => format!("{url}&to={}", query_value(&to)),
        Some(to) => format!("{url}?to={}", query_value(&to)),
        None => url,
    }
}

/// The `corlith_auth::AccountNotifier` to plug into `UserService::with_self_service`. It
/// sends nothing itself: it hands each notice to the [`AccountRequest`] job whose auth flow
/// raised it. A notice raised anywhere else (the request path calling `UserService`
/// directly) is refused, because sending it there would make the request path's work
/// depend on the address, and storing it would store the token.
#[derive(Debug, Clone, Copy, Default)]
pub struct MailNotifier;

impl MailNotifier {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl AccountNotifier for MailNotifier {
    async fn notify(&self, notice: AccountNotice) -> Result<()> {
        CAPTURED
            .try_with(|captured| captured.borrow_mut().push(notice))
            .map_err(|_| {
                Error::config(
                    "account notices are delivered only by `AccountRequests` jobs; serve the \
                     self-service routes with `AccountRequests`",
                )
            })
    }
}

/// The auth flows a queued request runs, in the worker: the application runs them through
/// its authority gate (they write accounts and tokens, and are audited there), with a
/// `UserService` built `with_self_service(…, MailNotifier)`. Each answers what the requester
/// would see; the job only uses it to tell success from failure.
#[async_trait]
pub trait AccountFlows: Send + Sync {
    /// `UserService::start_password_reset`, through the gate.
    async fn request_password_reset(&self, email: &str) -> Result<RequestOutcome>;
    /// `UserService::start_registration`, through the gate.
    async fn request_registration(&self, sign_up: SignUp) -> Result<RequestOutcome>;
    /// `UserService::start_address_confirmation`, through the gate.
    async fn request_address(&self, ask: AddressAsk) -> Result<RequestOutcome>;

    /// A digest of `text`, which names an address, under a key of the site's: the same for the same
    /// text. Requests are told apart by it. Who sees it, in the queue or a copy of it, cannot try
    /// addresses against it (eighty-second review BW5).
    async fn digest(&self, text: &str) -> Result<String>;

    /// The messages `notice` is composed in, given the language its request was made in
    /// (`requested`, checked for shape only: the application must accept only its own enabled
    /// languages): the account's own language choice when the notice is about an account that
    /// made one, else `requested`, else the site language. `None`: English (the default for
    /// applications without languages).
    async fn messages(
        &self,
        _requested: Option<&str>,
        _notice: &AccountNotice,
    ) -> Option<corlith_i18n::Messages> {
        None
    }
}

/// Longest language code a request records (a BCP 47 tag as the site stores them).
pub const MAX_LANGUAGE_CHARS: usize = 35;

/// `code` if it has the shape of a stored language code (lower-case letters, digits and inner
/// hyphens, at most [`MAX_LANGUAGE_CHARS`]); anything else is dropped. Whether the site has it
/// is the application's decision, when the job runs.
pub fn language_shape(code: &str) -> Option<&str> {
    let fits = !code.is_empty()
        && code.len() <= MAX_LANGUAGE_CHARS
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !code.starts_with('-')
        && !code.ends_with('-');
    fits.then_some(code)
}

/// A self-service request, as queued. The payload holds the address (and client IP) but
/// never a token; it is sensitive, so it is erased once the job is final.
#[derive(Clone, Serialize, Deserialize)]
pub struct AccountRequest {
    pub kind: RequestKind,
    pub client_ip: Option<IpAddr>,
    /// The language of the request it was made in ([`language_shape`]; none for requests
    /// queued before languages were recorded, or outside a request).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// A same-origin page to keep on the mailed link, so sign-up can return there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onward: Option<String>,
}

impl AccountRequest {
    /// A request of `kind` from `client_ip`, in the language of the request this task serves.
    fn new(kind: RequestKind, client_ip: Option<IpAddr>) -> Self {
        Self {
            kind,
            client_ip,
            language: corlith_i18n::current_language()
                .as_deref()
                .and_then(language_shape)
                .map(str::to_owned),
            onward: None,
        }
    }
}

/// What was requested. (A sign-up queued by an earlier version also carried a username; it
/// is ignored.)
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RequestKind {
    PasswordReset {
        email: String,
    },
    Registration {
        email: String,
        /// Default off. Older queued jobs omit it.
        #[serde(default)]
        updates_opt_in: bool,
    },
    /// Account `account` asks to confirm `email`: its own address, or one to change to.
    Address {
        account: Uuid,
        credential_epoch: i64,
        email: String,
        /// The address the account has. It tells whether the request is for that one, and whoever
        /// erases what is kept about a person finds the request by it, for the new address says
        /// nothing of whose it is.
        of: String,
    },
}

/// Shows the kind only.
impl fmt::Debug for RequestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PasswordReset { .. } => "PasswordReset",
            Self::Registration { .. } => "Registration",
            Self::Address { .. } => "Address",
        })
    }
}

impl fmt::Debug for AccountRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountRequest")
            .field("kind", &self.kind_name())
            .finish_non_exhaustive()
    }
}

impl AccountRequest {
    fn kind_name(&self) -> &'static str {
        match self.kind {
            RequestKind::PasswordReset { .. } => "password_reset",
            RequestKind::Registration { .. } => "registration",
            RequestKind::Address { .. } => "address",
        }
    }

    /// The class of mail the request may cause, whose admission and send budgets it uses.
    fn class(&self) -> MailClass {
        match &self.kind {
            RequestKind::PasswordReset { .. } => MailClass::Reset,
            RequestKind::Registration { .. } => MailClass::Verification,
            RequestKind::Address { email, of, .. } if same_address(email, of) => {
                MailClass::OwnAddress
            }
            RequestKind::Address { .. } => MailClass::NewAddress,
        }
    }

    fn email(&self) -> &str {
        match &self.kind {
            RequestKind::PasswordReset { email }
            | RequestKind::Registration { email, .. }
            | RequestKind::Address { email, .. } => email,
        }
    }
}

impl Job for AccountRequest {
    const TYPE: &'static str = "mail.account_request";
    const QUEUE: &'static str = QUEUE;
    const SENSITIVE: bool = true;
    const SUCCEEDED_RETENTION: Option<Duration> = Some(SUCCEEDED_RETENTION);

    /// Only the kind: no address or IP.
    fn summary(&self) -> Value {
        json!({ "kind": self.kind_name() })
    }
}

/// A password-reset [`AccountRequest`] admitted past the admission buckets (see the module
/// documentation): its own type, so how many of them wait can be bounded.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResetOverflow(pub AccountRequest);

/// A sign-up [`AccountRequest`] admitted past the admission buckets.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SignUpOverflow(pub AccountRequest);

impl fmt::Debug for ResetOverflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ResetOverflow").field(&self.0).finish()
    }
}

impl fmt::Debug for SignUpOverflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SignUpOverflow").field(&self.0).finish()
    }
}

impl Job for ResetOverflow {
    const TYPE: &'static str = "mail.reset_overflow";
    const QUEUE: &'static str = RESET_QUEUE;
    const SENSITIVE: bool = true;
    const SUCCEEDED_RETENTION: Option<Duration> = Some(SUCCEEDED_RETENTION);

    fn summary(&self) -> Value {
        self.0.summary()
    }
}

impl Job for SignUpOverflow {
    const TYPE: &'static str = "mail.sign_up_overflow";
    const QUEUE: &'static str = QUEUE;
    const SENSITIVE: bool = true;
    const SUCCEEDED_RETENTION: Option<Duration> = Some(SUCCEEDED_RETENTION);

    fn summary(&self) -> Value {
        self.0.summary()
    }
}

/// The side effect an [`AccountRequest`] job claims before it runs the auth flow, so a
/// re-delivered job never issues (and mails) a second token.
const ACCOUNT_EFFECT: &str = "mail.account_request";

/// Serves the self-service account requests (see the module documentation). Cheap to
/// clone.
///
/// The job handlers it registers on the mailer's jobs system hold it only weakly, so the
/// jobs system (which the mailer holds) never keeps it alive: dropping the last clone frees
/// it, the mailer and its database pool (seventh review X10). A request job that runs after
/// that fails and is retried by whoever serves the queue then.
#[derive(Clone)]
pub struct AccountRequests {
    inner: Arc<Inner>,
}

struct Inner {
    mailer: Mailer,
    producer: Producer,
    flows: Arc<dyn AccountFlows>,
    site_name: String,
    links: AccountLinks,
}

impl fmt::Debug for AccountRequests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountRequests")
            .field("producer", &self.inner.producer)
            .field("site_name", &self.inner.site_name)
            .finish_non_exhaustive()
    }
}

impl AccountRequests {
    /// Registers the request handlers on the mailer's jobs system. `flows` runs the auth
    /// flows (through the application's authority gate) with a `UserService` built
    /// `with_self_service(…, Arc::new(MailNotifier::new()))`. `producer` is the module
    /// producer the requests are enqueued as; give it a [`Quota`](corlith_jobs::Quota)
    /// (`Jobs::set_quota`) to bound how many requests may wait at once.
    pub fn new(
        mailer: Mailer,
        producer: Producer,
        flows: Arc<dyn AccountFlows>,
        site_name: impl Into<String>,
        links: AccountLinks,
    ) -> Result<Self> {
        for job_type in [
            AccountRequest::TYPE,
            ResetOverflow::TYPE,
            SignUpOverflow::TYPE,
        ] {
            if !producer.grants().allows_type(job_type) {
                return Err(Error::config(format!(
                    "the account request producer must be granted `{job_type}` \
                     (`corlith_mail::grants()`)"
                )));
            }
        }
        let requests = Self {
            inner: Arc::new(Inner {
                mailer,
                producer,
                flows,
                site_name: site_name.into(),
                links,
            }),
        };
        let jobs = requests.inner.mailer.jobs();
        let weak = Arc::downgrade(&requests.inner);
        jobs.register::<AccountRequest, _>(handler(weak.clone(), |job: AccountRequest| job))?;
        jobs.register::<ResetOverflow, _>(handler(weak.clone(), |job: ResetOverflow| job.0))?;
        jobs.register::<SignUpOverflow, _>(handler(weak, |job: SignUpOverflow| job.0))?;
        Ok(requests)
    }

    /// Start a password reset for `email`: shape errors are reported; otherwise the request
    /// is queued and [`RequestOutcome::Accepted`] returned, whether or not the address has
    /// an account. The job sends the link only to an active, confirmed account.
    pub async fn request_password_reset(
        &self,
        email: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<RequestOutcome> {
        let email = email.trim();
        validate_email(email).into_result()?;
        self.enqueue(AccountRequest::new(
            RequestKind::PasswordReset {
                email: email.to_owned(),
            },
            client_ip,
        ))
        .await
    }

    /// Start a self-registration: a shape error in the address is reported; otherwise the
    /// request is queued and [`RequestOutcome::Accepted`] returned. The job runs the auth
    /// flow, which decides which notice (if any) the address receives. No username is asked
    /// for: its holder chooses one when confirming the address (seventh review X1).
    pub async fn request_registration(
        &self,
        sign_up: SignUp,
        client_ip: Option<IpAddr>,
    ) -> Result<RequestOutcome> {
        let email = sign_up.email.trim();
        validate_sign_up_email(email).into_result()?;
        self.request_registration_keeping(sign_up, client_ip, None)
            .await
    }

    /// The same as [`Self::request_registration`], keeping `onward` on the mailed links.
    pub async fn request_registration_keeping(
        &self,
        sign_up: SignUp,
        client_ip: Option<IpAddr>,
        onward: Option<String>,
    ) -> Result<RequestOutcome> {
        let email = sign_up.email.trim();
        validate_sign_up_email(email).into_result()?;
        let mut request = AccountRequest::new(
            RequestKind::Registration {
                email: email.to_owned(),
                updates_opt_in: sign_up.updates_opt_in,
            },
            client_ip,
        );
        request.onward = safe_onward(onward);
        self.enqueue(request).await
    }

    /// Send `ask.address` a link that confirms it for an account whose address is `of`: a shape
    /// error is reported; otherwise the request is queued and [`RequestOutcome::Accepted`]
    /// returned, whether or not another account has the address. The job decides what is sent.
    /// Counted by the account (see the module documentation).
    pub async fn request_address(&self, ask: AddressAsk, of: &str) -> Result<RequestOutcome> {
        let email = ask.address.trim();
        validate_email(email).into_result()?;
        let request = AccountRequest::new(
            RequestKind::Address {
                account: ask.account,
                credential_epoch: ask.credential_epoch,
                email: email.to_owned(),
                of: of.to_owned(),
            },
            None,
        );
        let key = self.key(&request).await?;
        let job = NewJob::new(&self.inner.producer, &request)?.unique_key(key);
        self.inner
            .mailer
            .admit_account_and_enqueue(request.class(), ask.account, job)
            .await
            .map(outcome)
    }

    /// The deduplication key of a request: its kind and a digest of whom it is about
    /// ([`told_apart_by`]), so a flood of requests for one address holds one waiting job, and the
    /// key shows no address.
    async fn key(&self, request: &AccountRequest) -> Result<String> {
        let digest = self.inner.flows.digest(&told_apart_by(request)).await?;
        Ok(format!("{}:{digest}", request.kind_name()))
    }

    /// The same statements for every request whatever the address: the client's admission
    /// for the request's class (its own limit and the class's global ceiling, keyed by the
    /// client, never the address), then one insert, deduplicated while an earlier request
    /// for the same folded address and kind is still waiting, all in one transaction. Past
    /// the buckets, the request is queued as an overflow job instead (module documentation).
    async fn enqueue(&self, request: AccountRequest) -> Result<RequestOutcome> {
        let client = ClientKey::from(request.client_ip);
        let class = request.class();
        let key = self.key(&request).await?;
        let recipient = recipients_digest([canonical_address(request.email())]);
        let producer = &self.inner.producer;
        let job = NewJob::new(producer, &request)?.unique_key(key.clone());
        let (job, overflow) = match class {
            // Resets wait on their own lane (eighth review Y1).
            MailClass::Reset => (
                job.queue(RESET_QUEUE),
                Overflow {
                    job: NewJob::new(producer, &ResetOverflow(request))?.unique_key(key),
                },
            ),
            _ => (
                job,
                Overflow {
                    job: NewJob::new(producer, &SignUpOverflow(request))?.unique_key(key),
                },
            ),
        };
        self.inner
            .mailer
            .admit_and_enqueue(class, &client, &recipient, job, Some(overflow))
            .await
            .map(outcome)
    }

    /// The job: claim the request once, run the auth flow capturing its notices, then send
    /// each at once.
    async fn run(&self, request: AccountRequest, ctx: JobContext) -> Result<(), JobError> {
        if ctx.claim_effect(ACCOUNT_EFFECT).await? == EffectClaim::AlreadyClaimed {
            // An earlier attempt ran the flow (and may have mailed a link): running it again
            // would void that link and mail another.
            return Ok(());
        }
        let flows = &self.inner.flows;
        // The client was admitted (and charged) when the request was queued, by buckets sized
        // for the whole site; the auth flow's own per-address budget still applies, but its
        // per-client one is not charged again here: behind one shared client key it would drop
        // a real user's request that admission let through (sixth review W6).
        let notices = ONWARD
            .scope(RefCell::new(request.onward.clone()), async {
                CAPTURED
                    .scope(RefCell::new(Vec::new()), async {
                        let outcome = match &request.kind {
                            RequestKind::PasswordReset { email } => {
                                flows.request_password_reset(email).await
                            }
                            RequestKind::Registration {
                                email,
                                updates_opt_in,
                            } => {
                                flows
                                    .request_registration(
                                        SignUp::new(email.clone()).updates_opt_in(*updates_opt_in),
                                    )
                                    .await
                            }
                            RequestKind::Address {
                                account,
                                credential_epoch,
                                email,
                                ..
                            } => {
                                let ask = AddressAsk {
                                    account: *account,
                                    credential_epoch: *credential_epoch,
                                    address: email.clone(),
                                };
                                flows.request_address(ask).await
                            }
                        };
                        (outcome, CAPTURED.with(RefCell::take))
                    })
                    .await
            })
            .await;
        let (outcome, notices) = notices;
        if let Err(error) = outcome {
            ctx.release_effect(ACCOUNT_EFFECT).await?;
            return Err(error.into());
        }
        let requested = request.language.as_deref().and_then(language_shape);
        let onward = request.onward.clone();
        for notice in notices {
            let email = ONWARD
                .scope(RefCell::new(onward.clone()), async {
                    match flows.messages(requested, &notice).await {
                        Some(messages) => {
                            corlith_i18n::within(messages, async { self.compose(&notice) }).await
                        }
                        None => self.compose(&notice),
                    }
                })
                .await
                .map_err(JobError::from)?;
            if let Err(error) = self
                .inner
                .mailer
                .deliver_in_job(email, request.class(), &ctx)
                .await
            {
                // Nothing went out: a later attempt (or an administrator's retry) runs the
                // flow again, with a fresh token.
                ctx.release_effect(ACCOUNT_EFFECT).await?;
                return Err(error);
            }
        }
        tracing::debug!(kind = request.kind_name(), "account request handled");
        Ok(())
    }

    /// The message for `notice`, rendered now. It is sensitive ([`Email::sensitive`]): the job
    /// that carries it, with the address and any token, is erased once final. A flow's notices
    /// are delivered by its job and never stored; a notice the application raises itself
    /// ([`AccountNotice::PasswordChanged`]) is composed here and queued by it.
    pub fn compose(&self, notice: &AccountNotice) -> Result<Email> {
        let to = Mailbox::parse(notice.email())?;
        let links = &self.inner.links;
        let site = self.inner.site_name.as_str();
        let (name, context) = match notice {
            AccountNotice::VerifyEmail {
                token, expires_at, ..
            } => (
                template::VERIFY_EMAIL,
                json!({
                    "site_name": site,
                    "link": with_onward(links.with_token(&links.verify_path, token)),
                    "expires_at": expiry(expires_at),
                }),
            ),
            AccountNotice::AlreadyRegistered { .. } => (
                template::ALREADY_REGISTERED,
                json!({
                    "site_name": site,
                    "login_link": with_onward(links.page(&links.login_path)),
                    "reset_link": links.page(&links.forgot_path),
                }),
            ),
            AccountNotice::PasswordReset {
                token, expires_at, ..
            } => (
                template::PASSWORD_RESET,
                json!({
                    "site_name": site,
                    "link": links.with_token(&links.reset_path, token),
                    "expires_at": expiry(expires_at),
                }),
            ),
            AccountNotice::PasswordChanged { .. } => (
                template::PASSWORD_CHANGED,
                json!({
                    "site_name": site,
                    "reset_link": links.page(&links.forgot_path),
                }),
            ),
            AccountNotice::ConfirmAddress {
                token, expires_at, ..
            } => (
                template::CONFIRM_ADDRESS,
                json!({
                    "site_name": site,
                    "link": links.with_token(&links.address_path, token),
                    "expires_at": expiry(expires_at),
                }),
            ),
            AccountNotice::AddressInUse { .. } => {
                (template::ADDRESS_IN_USE, json!({ "site_name": site }))
            }
            _ => {
                return Err(Error::internal(
                    "an account notice without a mail template was not sent",
                ));
            }
        };
        self.inner.mailer.compose(name, to, &context, true)
    }
}

/// What a request job's handler returns.
type Handled = std::pin::Pin<Box<dyn Future<Output = Result<(), JobError>> + Send>>;

/// The handler of one request job type: runs the request while the [`AccountRequests`] it
/// was registered by is alive (held weakly, see there).
fn handler<J, F>(weak: Weak<Inner>, request: F) -> impl Fn(J, JobContext) -> Handled + Send + Sync
where
    J: Job,
    F: Fn(J) -> AccountRequest + Send + Sync + 'static,
{
    move |job: J, ctx: JobContext| {
        let inner = weak.upgrade();
        let request = request(job);
        Box::pin(async move {
            let Some(inner) = inner else {
                return Err(JobError::retry(
                    "the account requests of this application are gone",
                ));
            };
            AccountRequests { inner }.run(request, ctx).await
        })
    }
}

/// The address as asked, in the form every comparison of addresses uses (an unparsable one is
/// only lower-cased: it is refused later, and costs the same here).
fn canonical_address(email: &str) -> String {
    Mailbox::parse(email).map_or_else(|_| email.to_lowercase(), |mailbox| mailbox.canonical())
}

/// What tells a request from others of its kind: the canonical address, one per mailbox. Of
/// accounts that ask to confirm one address each has its own: a request that is dropped for another
/// account's would show the second that there is a first. There the address counts as it is written,
/// letter case aside: an account that corrects a `+tag` asks for something else.
fn told_apart_by(request: &AccountRequest) -> String {
    match &request.kind {
        RequestKind::Address {
            account,
            credential_epoch,
            email,
            ..
        } => format!("{account}/{credential_epoch}/{}", fold_identifier(email)),
        _ => canonical_address(request.email()),
    }
}

fn outcome(admitted: Admitted) -> RequestOutcome {
    match admitted {
        Admitted::Queued(_) => RequestOutcome::Accepted,
        Admitted::Throttled { retry_after } => RequestOutcome::Throttled { retry_after },
    }
}

fn expiry(at: &DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_built_under_the_base_url() {
        let links = AccountLinks::new("https://example.com/");
        assert_eq!(links.base_url, "https://example.com");
        assert_eq!(links.page(&links.login_path), "https://example.com/login");
        let utc = DateTime::from_timestamp(1_800_000_000, 0).expect("valid");
        assert_eq!(expiry(&utc), "2027-01-15 08:00 UTC");
    }

    #[test]
    fn requests_show_no_address() {
        let request = AccountRequest {
            kind: RequestKind::Registration {
                email: "Alice+x@Example.com".into(),
                updates_opt_in: false,
            },
            client_ip: None,
            language: None,
            onward: None,
        };
        assert!(!format!("{request:?}").contains("lice"));
        assert!(!format!("{:?}", SignUpOverflow(request.clone())).contains("lice"));
        assert!(!format!("{:?}", ResetOverflow(request.clone())).contains("lice"));
        assert_eq!(format!("{:?}", request.kind), "Registration");
        assert_eq!(
            format!("{:?}", RequestKind::PasswordReset { email: "a".into() }),
            "PasswordReset"
        );
        assert_eq!(request.summary(), json!({ "kind": "registration" }));
        assert_eq!(
            SignUpOverflow(request.clone()).summary(),
            json!({ "kind": "registration" })
        );
        let key = told_apart_by(&request);
        let same = AccountRequest {
            kind: RequestKind::Registration {
                email: "alice@example.com".into(),
                updates_opt_in: false,
            },
            client_ip: None,
            language: None,
            onward: None,
        };
        assert_eq!(told_apart_by(&same), key, "one key per mailbox");
        let unparsable = AccountRequest {
            kind: RequestKind::PasswordReset {
                email: "not an address".into(),
            },
            client_ip: None,
            language: None,
            onward: None,
        };
        assert_eq!(told_apart_by(&unparsable), "not an address");
        // Each account that asks to confirm an address has a request of its own.
        let ask = |account: u128, epoch, email: &str| AccountRequest {
            kind: RequestKind::Address {
                account: Uuid::from_u128(account),
                credential_epoch: epoch,
                email: email.into(),
                of: "Alice@example.com".into(),
            },
            client_ip: None,
            language: None,
            onward: None,
        };
        let own = ask(1, 0, "alice@example.com");
        let key = told_apart_by(&own);
        assert_eq!(key, told_apart_by(&ask(1, 0, "ALICE@example.com")));
        assert_ne!(key, told_apart_by(&ask(2, 0, "alice@example.com")));
        assert_ne!(key, told_apart_by(&ask(1, 1, "alice@example.com")));
        assert_ne!(key, told_apart_by(&ask(1, 0, "alice+x@example.com")));
        assert_eq!(own.class(), MailClass::OwnAddress);
        assert_eq!(
            ask(1, 0, "alice+x@example.com").class(),
            MailClass::NewAddress
        );
        assert_eq!(format!("{:?}", own.kind), "Address");
        assert_eq!(own.summary(), json!({ "kind": "address" }));
        // A sign-up queued by an earlier version (with a username) is still read.
        let old: AccountRequest = serde_json::from_value(json!({
            "kind": { "kind": "registration", "username": "bob", "email": "b@example.com" },
            "client_ip": null
        }))
        .expect("reads");
        assert_eq!(old.email(), "b@example.com");
        assert!(
            matches!(
                old.kind,
                RequestKind::Registration {
                    updates_opt_in: false,
                    ..
                }
            ),
            "an older queued sign-up reads the updates choice as off"
        );
        assert!(
            old.language.is_none(),
            "requests queued before languages read as none"
        );
        // The overflow types carry the request itself.
        let wrapped = serde_json::to_value(ResetOverflow(old.clone())).expect("serializes");
        assert_eq!(wrapped, serde_json::to_value(&old).expect("serializes"));
    }

    #[test]
    fn only_the_shape_of_a_language_code_is_recorded() {
        for good in ["en", "fr", "pt-br", "zh-hant-tw", "de-1996"] {
            assert_eq!(language_shape(good), Some(good));
        }
        for bad in [
            "",
            "FR",
            "fr\r\nBcc: x@evil.example",
            "fr_FR",
            "-fr",
            "fr-",
            "<script>",
            "fr;q=1",
            &"a".repeat(MAX_LANGUAGE_CHARS + 1),
        ] {
            assert_eq!(language_shape(bad), None, "{bad:?}");
        }
        // Outside a request nothing is recorded; inside, the request's language.
        let request = AccountRequest::new(
            RequestKind::PasswordReset {
                email: "a@example.com".into(),
            },
            None,
        );
        assert!(request.language.is_none());
        assert!(
            !serde_json::to_string(&request)
                .expect("json")
                .contains("language")
        );
    }

    #[tokio::test]
    async fn a_request_records_the_language_it_was_made_in() {
        let french = corlith_i18n::messages("fr", false, &corlith_i18n::Additions::default());
        let request = corlith_i18n::within(french, async {
            AccountRequest::new(
                RequestKind::Registration {
                    email: "a@example.com".into(),
                    updates_opt_in: false,
                },
                None,
            )
        })
        .await;
        assert_eq!(request.language.as_deref(), Some("fr"));
        let read: AccountRequest =
            serde_json::from_value(serde_json::to_value(&request).expect("json")).expect("reads");
        assert_eq!(read.language.as_deref(), Some("fr"));
        // The deduplication key is the same whatever the language: one waiting job per address.
        let english = AccountRequest {
            language: Some("en".into()),
            ..request.clone()
        };
        assert_eq!(told_apart_by(&request), told_apart_by(&english));
    }

    #[tokio::test]
    async fn notices_outside_a_request_job_are_refused() {
        let notice = AccountNotice::AlreadyRegistered {
            user_id: uuid::Uuid::nil(),
            email: "a@example.com".into(),
        };
        assert!(matches!(
            MailNotifier::new().notify(notice.clone()).await,
            Err(Error::Config(_))
        ));
        let captured = CAPTURED
            .scope(RefCell::new(Vec::new()), async {
                MailNotifier.notify(notice).await.expect("captured");
                CAPTURED.with(RefCell::take)
            })
            .await;
        assert_eq!(captured.len(), 1);
    }
}
