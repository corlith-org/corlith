//! Outbound mail and account self-service, wired from `corlith-mail`.
//!
//! * **One [`Mailer`]** per application, delivering through the jobs system on the `mail`
//!   queue, with a producer the kernel mints granted exactly the mail job types
//!   ([`corlith_mail::grants`]). It never leaves this module's [`MailService`]; modules that
//!   want to send mail use [`MailService::mailer`], plugins get no access to mail at all.
//! * **Sign-up and password reset** are served only through [`AccountRequests`], whose
//!   request path does the same work for every address. The `UserService` is built
//!   `with_self_service(…, MailNotifier)`; its `start_*` methods run only in the mail worker's
//!   request jobs, through the authority gate ([`crate::governance::start_registration`],
//!   audited), never on the request path.
//! * **The transport** comes from `[mail]` (log in development, SMTP otherwise) unless the
//!   builder supplies one ([`AppBuilder::mail_transport`](crate::AppBuilder::mail_transport)).
//!   `[mail]` is validated with the environment before anything starts: production refuses
//!   plaintext SMTP unless `mail.allow_plaintext` says so.
//! * **Which pages exist**: password reset needs a configured transport (SMTP, or one
//!   supplied by the builder) and `accounts.password_reset`; registration additionally needs
//!   `accounts.registration = "open"`, and a site that opens it without a transport does not
//!   start.
//! * **Confirming an account's address** ([`crate::governance::address`]) needs a configured
//!   transport and nothing else: whoever has an account may have a confirmed address.
//! * **Client addresses** passed to the mail crate come from the proxy-aware resolution of
//!   [`crate::client`], never from a header the site does not control.
//! * **The language of account mail** ([`MailLanguages`]): the account's own language choice
//!   when the mail is about an account that made one (and the language is still enabled), else
//!   the language of the request that caused it — recorded in the request job for mail composed
//!   later (sign-up, password reset: `corlith_mail::AccountRequest::language`), checked against
//!   the site's enabled languages when the job runs — else the site language. It changes only
//!   the wording: never what is sent, to whom, or whether, so it is no way to learn whether an
//!   address has an account (the request path is the same whatever it names).

use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_auth::{
    AccountNotice, AccountNotifier, AddressAsk, RequestOutcome, Requested, SealingKey,
    SelfServiceConfig, SignUp, Standing, User, UserService,
};
use corlith_core::settings::{Registration, Settings};
use corlith_core::{Error, Message, Result, Text};
use corlith_jobs::{Grants, Jobs, Producer};
use corlith_mail::{
    AccountFlows, AccountLinks, AccountRequests, Admitted, ClientKey, Email, MailNotifier,
    MailSettings, Mailbox, Mailer, Templates, Transport, TransportKind, template,
};
use serde_json::{Value, json};

use crate::module::Module;

/// The mail module's name and job producer: also the provider of its tables.
pub const MAIL_MODULE: &str = corlith_mail::PROVIDER;

/// Where the account pages live (the links in account mail point at these).
pub const REGISTER_PATH: &str = "/register";
pub const VERIFY_PATH: &str = "/verify";
pub const FORGOT_PATH: &str = "/forgot-password";
pub const RESET_PATH: &str = "/reset-password";
/// An account's own address: what it is, confirming it and changing it.
pub const ADDRESS_PATH: &str = "/account/address";
/// Where the link in a message that confirms such an address leads.
pub const ADDRESS_LINK_PATH: &str = "/account/address/confirm";
pub const LOGIN_PATH: &str = "/login";

/// The mail tables, applied like any module's schema (after the jobs tables they use).
#[derive(Debug, Clone, Copy, Default)]
pub struct MailModule;

impl Module for MailModule {
    fn name(&self) -> &'static str {
        MAIL_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::jobs::JOBS_MODULE]
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        corlith_mail::SCHEMA
    }
}

/// The grants of the mail producer (the kernel mints it; see [`crate::jobs`]).
pub(crate) fn grants() -> Grants {
    corlith_mail::grants()
}

/// `[mail]` as the mail crate's settings, validated for this environment. The error is a
/// configuration error naming the setting, surfaced at startup.
pub fn mail_settings(settings: &Settings) -> Result<MailSettings> {
    // A misspelt key would otherwise be ignored silently (the section is read by name).
    if let (Value::Object(known), Value::Object(given)) = (
        serde_json::to_value(MailSettings::default()).map_err(Error::internal)?,
        settings.mail.to_value(),
    ) && let Some(unknown) = given.keys().find(|key| !known.contains_key(*key))
    {
        return Err(Error::config(format!(
            "mail.{unknown} is not a mail setting"
        )));
    }
    let given = settings.mail.to_value();
    // A mistyped password (a number, say) must not be echoed: serde's message quotes the value
    // (seventh review X11). Anything wrong with it gets a fixed message.
    if let Some(password) = given.get("password")
        && !password.is_string()
        && !password.is_null()
    {
        return Err(Error::config(
            "mail.password must be a string (quote it); its value is not shown",
        ));
    }
    let parsed: MailSettings = serde_json::from_value(given).map_err(|error| {
        // Never more than the setting it is about: serde's message can quote a value.
        Error::config(format!("mail: {}", redact_values(&error.to_string())))
    })?;
    parsed.validate(settings.app.environment.is_production())?;
    Ok(parsed)
}

/// `message` with every quoted value (between `` ` `` or `"`) blanked, so no setting's value
/// reaches the start-up error or the log.
pub(crate) fn redact_values(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut open: Option<char> = None;
    for c in message.chars() {
        match open {
            Some(quote) if c == quote => {
                out.push('…');
                out.push(c);
                open = None;
            }
            Some(_) => {}
            None => {
                out.push(c);
                if c == '`' || c == '"' {
                    open = Some(c);
                }
            }
        }
    }
    out
}

/// The validated `[mail]` settings and whether mail really leaves the site (`has_transport`: the
/// builder supplies one). Refuses a site that opens registration without a way to send the
/// verification links. Checked before anything starts.
/// Whether the site could start with the `[mail]` of `settings`: what is wrong with it.
pub fn check(settings: &Settings) -> Result<()> {
    plan(settings, false).map(drop)
}

pub(crate) fn plan(settings: &Settings, has_transport: bool) -> Result<(MailSettings, bool)> {
    let mail = mail_settings(settings)?;
    // A preview sends none, whatever there is to send it with ([`crate::preview`]).
    let configured =
        !settings.preview.is_on() && (has_transport || mail.transport == TransportKind::Smtp);
    if settings.accounts.registration == Registration::Open && !configured {
        return Err(Error::config(
            "accounts.registration = \"open\" needs a mail transport to send the verification \
             links: set mail.transport = \"smtp\" (and mail.host)",
        ));
    }
    Ok((mail, configured))
}

/// Mail and the account requests of one application (cheap to clone).
#[derive(Clone)]
pub struct MailService {
    mailer: Mailer,
    requests: AccountRequests,
    transport: Arc<dyn Transport>,
    users: UserService,
    settings: MailSettings,
    configured: bool,
    custom_transport: bool,
    registration: bool,
    password_reset: bool,
    links: AccountLinks,
    site_name: String,
    languages: MailLanguages,
}

impl std::fmt::Debug for MailService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailService")
            .field("transport", &self.transport)
            .field("configured", &self.configured)
            .field("registration", &self.registration)
            .field("password_reset", &self.password_reset)
            .finish_non_exhaustive()
    }
}

/// Chooses the language account mail is written in (see the module documentation).
#[derive(Clone)]
pub(crate) struct MailLanguages {
    pub languages: crate::language::LanguageService,
    pub interface: crate::language::interface::InterfaceService,
    pub kv: corlith_entity::KvStore,
}

impl MailLanguages {
    /// The messages of mail about `account` caused by a request in `requested`: the account's
    /// own choice, else `requested`, else the site language — each only while it is one of the
    /// site's enabled languages (anything else is passed over).
    pub(crate) async fn messages(
        &self,
        account: Option<uuid::Uuid>,
        requested: Option<&str>,
    ) -> corlith_i18n::Messages {
        let settings = match self.languages.settings().await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(%error, "could not read the languages; mail is written in the site defaults");
                crate::language::LanguageSettings::default()
            }
        };
        let enabled = |code: &str| settings.enabled().find(|language| language.code == code);
        let mut chosen = None;
        if let Some(account) = account {
            match crate::language::resolve::preference_in(&self.kv, account).await {
                Ok(Some(code)) => chosen = enabled(&code),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "could not read an account's language"),
            }
        }
        let language = chosen
            .or_else(|| requested.and_then(enabled))
            .unwrap_or_else(|| settings.default_language());
        self.interface
            .messages(
                &language.code,
                language.direction == crate::language::Direction::Rtl,
            )
            .await
    }
}

/// The account a notice is about (`None` for a kind this module does not know).
fn notice_account(notice: &AccountNotice) -> Option<uuid::Uuid> {
    match notice {
        AccountNotice::VerifyEmail { user_id, .. }
        | AccountNotice::AlreadyRegistered { user_id, .. }
        | AccountNotice::PasswordReset { user_id, .. }
        | AccountNotice::ConfirmAddress { user_id, .. }
        | AccountNotice::AddressInUse { user_id, .. }
        | AccountNotice::PasswordChanged { user_id, .. } => Some(*user_id),
        _ => None,
    }
}

/// What [`MailService::build`] needs besides the settings.
pub(crate) struct MailWiring {
    pub jobs: Jobs,
    pub producer: Producer,
    pub users: UserService,
    /// The authority gate the request jobs' account writes go through.
    pub governance: crate::governance::Governance,
    /// A transport supplied by the builder instead of `[mail]`'s.
    pub transport: Option<Arc<dyn Transport>>,
    /// What account mail is written in.
    pub languages: MailLanguages,
}

/// The account flows of the request jobs: through the authority gate, and only while the
/// site still offers them (a request queued before the setting changed is dropped).
struct GateFlows {
    governance: crate::governance::Governance,
    /// For reads.
    users: UserService,
    registration: bool,
    password_reset: bool,
    addresses: bool,
    languages: MailLanguages,
}

#[async_trait]
impl AccountFlows for GateFlows {
    async fn request_password_reset(
        &self,
        email: &str,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        if !self.password_reset {
            tracing::info!("a queued password-reset request was dropped: resets are off");
            return Ok(Requested::nothing(RequestOutcome::Accepted));
        }
        crate::governance::start_password_reset(&self.governance, email, earlier).await
    }

    async fn request_registration(
        &self,
        sign_up: SignUp,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        if !self.registration {
            tracing::info!("a queued sign-up request was dropped: sign-up is closed");
            return Ok(Requested::nothing(RequestOutcome::Accepted));
        }
        crate::governance::start_registration(&self.governance, sign_up, earlier).await
    }

    async fn request_address(
        &self,
        ask: AddressAsk,
        earlier: Option<&Standing>,
    ) -> Result<Requested> {
        if !self.addresses {
            tracing::info!("a queued request to confirm an address was dropped: no mail is sent");
            return Ok(Requested::nothing(RequestOutcome::Accepted));
        }
        crate::governance::address::start(&self.governance, ask, earlier).await
    }

    /// What is turned off since is dropped by the flow, so it stands as long as its account does.
    async fn stands(&self, kind: &corlith_mail::RequestKind, earlier: &Standing) -> Result<bool> {
        corlith_mail::request_stands(&self.users, kind, earlier).await
    }

    /// Under a key derived from the one of listing continuations, which an operator may replace
    /// without losing anything that lasts: a request that waits then may be queued once more.
    async fn digest(&self, text: &str) -> Result<String> {
        let key = crate::governance::site_key_in(
            &self.languages.kv,
            &self.governance,
            (crate::listings::KEY_NAMESPACE, crate::listings::KEY_NAME),
            SealingKey::from_hex,
            SealingKey::generate,
            SealingKey::to_hex,
        )
        .await?;
        Ok(key.digest(b"account-request", text.as_bytes()))
    }

    async fn messages(
        &self,
        requested: Option<&str>,
        notice: &AccountNotice,
    ) -> Option<corlith_i18n::Messages> {
        Some(
            self.languages
                .messages(notice_account(notice), requested)
                .await,
        )
    }
}

/// The user service with the self-service flows enabled: their notices go to the mail
/// crate's notifier, which hands them to the request jobs.
pub(crate) fn with_self_service(users: UserService) -> UserService {
    let notifier: Arc<dyn AccountNotifier> = Arc::new(MailNotifier::new());
    users.with_self_service(SelfServiceConfig::default(), notifier)
}

impl MailService {
    pub(crate) fn build(settings: &Settings, wiring: MailWiring) -> Result<Self> {
        let (mail, configured) = plan(settings, wiring.transport.is_some())?;
        let registration = settings.accounts.registration == Registration::Open;
        let preview = settings.preview.is_on();
        let custom_transport = wiring.transport.is_some() && !preview;
        let transport = match wiring.transport {
            _ if preview => Arc::new(corlith_mail::LogTransport),
            Some(transport) => transport,
            None => mail.transport()?,
        };
        let name = settings.app.name.clone();
        let mailer = Mailer::new(
            wiring.jobs,
            wiring.producer.clone(),
            Arc::clone(&transport),
            Templates::with_defaults(),
            mail.mailer_config()?,
        )?;
        let mut links = AccountLinks::new(settings.app.base_url.clone());
        links.verify_path = VERIFY_PATH.to_owned();
        links.reset_path = RESET_PATH.to_owned();
        links.address_path = ADDRESS_LINK_PATH.to_owned();
        links.forgot_path = FORGOT_PATH.to_owned();
        links.login_path = LOGIN_PATH.to_owned();
        links.signup_path = REGISTER_PATH.to_owned();
        // The request jobs' handlers are registered whatever the settings (they hold the
        // requests weakly, so nothing outlives a dropped application, seventh review X10): a
        // request queued before sign-up closed is then dropped by its job, not left without a
        // handler. Only the pages decide whether new requests can be made.
        let password_reset = configured && settings.accounts.password_reset;
        let flows = Arc::new(GateFlows {
            governance: wiring.governance,
            users: wiring.users.clone(),
            registration,
            password_reset,
            addresses: configured,
            languages: wiring.languages.clone(),
        });
        let requests = AccountRequests::new(
            mailer.clone(),
            wiring.producer,
            flows,
            name.clone(),
            links.clone(),
        )?;
        Ok(Self {
            mailer,
            requests,
            transport,
            users: wiring.users,
            custom_transport,
            password_reset,
            registration,
            configured,
            settings: mail,
            links,
            site_name: name,
            languages: wiring.languages,
        })
    }

    /// The messages of mail to `user` now: its own language choice, else the language of the
    /// request this task serves, else the site language ([`MailLanguages`]).
    async fn messages_for(&self, user: &User) -> corlith_i18n::Messages {
        self.languages
            .messages(Some(user.id), corlith_i18n::current_language().as_deref())
            .await
    }

    /// The mailer, for mail the site itself decides to send (`send`), and for mail a
    /// client's request causes (`send_for` with [`client_key`]).
    pub fn mailer(&self) -> &Mailer {
        &self.mailer
    }

    /// The self-service request path (the only one sign-up and reset are served through). A
    /// site with no account pages has none: the answer is the one of an unknown page.
    pub fn requests(&self) -> Result<&AccountRequests> {
        (self.registration || self.password_reset)
            .then_some(&self.requests)
            .ok_or_else(|| Error::not_found("page"))
    }

    /// Send `address` a link that confirms it for `account`, which asked with the credential epoch
    /// `credential_epoch`: queued, whoever has the address. There are such links wherever mail
    /// leaves the site ([`is_configured`](Self::is_configured)); elsewhere the answer is the one
    /// of an unknown page. For [`crate::governance::address`], which checks who asks.
    pub(crate) async fn request_address(
        &self,
        account: &User,
        credential_epoch: i64,
        address: &str,
    ) -> Result<RequestOutcome> {
        if !self.configured {
            return Err(Error::not_found("page"));
        }
        let ask = AddressAsk {
            account: account.id,
            credential_epoch,
            address: address.to_owned(),
        };
        self.requests.request_address(ask, &account.email).await
    }

    /// The transport messages are delivered through (the operator's test message goes
    /// straight through it).
    pub fn transport(&self) -> &Arc<dyn Transport> {
        &self.transport
    }

    /// The validated `[mail]` settings.
    pub fn settings(&self) -> &MailSettings {
        &self.settings
    }

    /// Whether mail really leaves the site: an SMTP transport, or one supplied by the
    /// builder. With the log transport it only appears in the log.
    pub fn is_configured(&self) -> bool {
        self.configured
    }

    /// Which transport delivers: `smtp`, `log` (development: messages only appear in the log)
    /// or `custom` (supplied by the builder).
    pub fn transport_kind(&self) -> &'static str {
        if self.custom_transport {
            "custom"
        } else if self.settings.transport == TransportKind::Smtp {
            "smtp"
        } else {
            "log"
        }
    }

    /// Whether public sign-up pages exist (`accounts.registration = "open"`).
    pub fn registration_open(&self) -> bool {
        self.registration
    }

    /// Whether the password-reset pages exist.
    pub fn password_reset_enabled(&self) -> bool {
        self.password_reset
    }

    /// The links account mail carries.
    pub fn links(&self) -> &AccountLinks {
        &self.links
    }

    /// Tell the owner of `user` that the password changed (and where to go if it was not
    /// them). Sent to active accounts with a confirmed address only; a failure is logged,
    /// never returned: the change has happened. With `client` the mail is charged to that
    /// client's admission (the request caused it), without it the site sends it itself.
    pub async fn password_changed(&self, user: &User, client: Option<&ClientKey>) {
        if !self.configured {
            return;
        }
        let notice = AccountNotice::PasswordChanged {
            user_id: user.id,
            email: user.email.clone(),
        };
        let sent = corlith_i18n::within(self.messages_for(user).await, async {
            if !self.may_notify(user).await? {
                return Ok(());
            }
            // A sensitive message: the address leaves the queue with its job.
            let email = self.requests.compose(&notice)?;
            self.queue(email, template::PASSWORD_CHANGED, client).await
        })
        .await;
        if let Err(error) = sent {
            tracing::warn!(%error, template = template::PASSWORD_CHANGED, "could not queue an account notice");
        }
    }

    /// Tell the owner of `before`, an account as it was, that its address changed: at the address
    /// it had, for the new one may be somebody else's (sixteenth review G10). Changing an address
    /// takes its confirmation away, so whether the old one was confirmed and the account active
    /// ([`may_notify`](Self::may_notify)) is asked by the caller before the change.
    pub async fn address_changed(&self, before: &User) {
        if !self.configured {
            return;
        }
        let sent = corlith_i18n::within(self.messages_for(before).await, async {
            self.queue_notice(before, template::ADDRESS_CHANGED, json!({}), None)
                .await
        })
        .await;
        if let Err(error) = sent {
            tracing::warn!(%error, "could not queue the notice of a changed address");
        }
    }

    /// Tell the owner of `user` about a change of its two-step sign-in, or wrong second steps
    /// after its correct password (`change`, one sentence), like [`password_changed`](Self::password_changed).
    pub async fn two_step_changed(&self, user: &User, change: Message, client: Option<&ClientKey>) {
        self.notice(
            user,
            template::TWO_STEP_CHANGED,
            move || json!({ "change": Text::from(change).current() }),
            client,
        )
        .await;
    }

    /// Send `user` the enrolment code of its two-step sign-in (`code`, expiring at
    /// `expires_at`), charged to `client`. Only to an active account with a confirmed address;
    /// whether it was queued is returned (the sign-in page says where to find the code).
    pub async fn two_step_enrolment(
        &self,
        user: &User,
        code: &str,
        expires_at: &str,
        client: &ClientKey,
    ) -> Result<bool> {
        if !self.configured || !self.may_notify(user).await? {
            return Ok(false);
        }
        let to = Mailbox::parse(&user.email)?;
        let context = json!({
            "site_name": self.site_name,
            "code": code,
            "expires_at": expires_at,
        });
        // Sensitive: the code is erased from the job once delivered, never kept in the queue or
        // its backups (sixteenth review G22).
        let email = corlith_i18n::within(self.messages_for(user).await, async {
            self.mailer
                .compose(template::TWO_STEP_ENROLMENT, to, &context, true)
        })
        .await?;
        Ok(match self.mailer.send_for(client, email).await? {
            Admitted::Queued(_) => true,
            Admitted::Throttled { .. } => {
                tracing::info!("an enrolment code was throttled");
                false
            }
        })
    }

    /// Tell `user`, an administrator, that the site's scheduled backup failed (run `run`); `good`
    /// is when the last good one was made.
    pub(crate) async fn backup_failed(
        &self,
        user: &User,
        run: uuid::Uuid,
        good: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<()> {
        let name = if good.is_some() {
            template::BACKUP_FAILED
        } else {
            template::BACKUP_FAILED_FIRST
        };
        let context = json!({
            "link": format!("{}/admin", self.links.base_url),
            "last_good": good.map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string()),
        });
        self.site_notice(user, name, &format!("backup-{run}"), context)
            .await
            .map(drop)
    }

    /// Tell `user` of `count` requests that wait for a decision they may make, with a `links` to
    /// the page of each (not all, when there are many) and `inbox` to the list. `key` names this
    /// message: queued twice, it is sent once. Whether it was queued.
    pub(crate) async fn requests_waiting(
        &self,
        user: &User,
        key: &str,
        count: usize,
        links: &[String],
        inbox: &str,
    ) -> Result<bool> {
        let base = &self.links.base_url;
        let context = json!({
            "count": count,
            "links": links.iter().map(|path| format!("{base}{path}")).collect::<Vec<_>>(),
            "inbox": format!("{base}{inbox}"),
        });
        self.site_notice(user, template::REQUESTS_WAITING, key, context)
            .await
    }

    /// Queue `name` for `user`, as mail the site decides to send, in their own language or the
    /// site's: `false` when mail does not leave the site or they get none ([`Self::may_notify`]).
    /// The same `key` for the same person is one message.
    async fn site_notice(
        &self,
        user: &User,
        name: &str,
        key: &str,
        mut context: Value,
    ) -> Result<bool> {
        if !self.configured || !self.may_notify(user).await? {
            return Ok(false);
        }
        if let Value::Object(context) = &mut context {
            context.insert("site_name".to_owned(), json!(self.site_name));
        }
        let to = Mailbox::parse(&user.email)?;
        let messages = self.languages.messages(Some(user.id), None).await;
        // Sensitive too: it goes to somebody's address.
        let mut email = corlith_i18n::within(messages, async {
            self.mailer.compose(name, to, &context, true)
        })
        .await?;
        let unique = crate::tools::digest(&format!("corlith.notice.1\n{name}\n{}\n{key}", user.id));
        if let Some((_, domain)) = email.message_id.split_once('@') {
            email.message_id = format!("<{unique}@{domain}");
        }
        self.mailer.send(email).await?;
        Ok(true)
    }

    /// Whether `user` gets account mail: active, with an address its owner confirmed (an
    /// administrator-created account counts as confirmed; changing the address clears it).
    pub async fn may_notify(&self, user: &User) -> Result<bool> {
        Ok(user.is_active() && self.users.email_verified_at(user.id).await?.is_some())
    }

    /// Send notice `name` to `user` (with `site_name` and `reset_link` besides `extra`, made in
    /// the mail's language); a failure is logged, never returned.
    async fn notice(
        &self,
        user: &User,
        name: &str,
        extra: impl FnOnce() -> Value,
        client: Option<&ClientKey>,
    ) {
        if !self.configured {
            return;
        }
        let sent = corlith_i18n::within(self.messages_for(user).await, async {
            self.send_notice(user, name, extra(), client).await
        })
        .await;
        if let Err(error) = sent {
            tracing::warn!(%error, template = name, "could not queue an account notice");
        }
    }

    async fn send_notice(
        &self,
        user: &User,
        name: &str,
        extra: Value,
        client: Option<&ClientKey>,
    ) -> Result<()> {
        if !self.may_notify(user).await? {
            return Ok(());
        }
        self.queue_notice(user, name, extra, client).await
    }

    /// Queue notice `name` for the address in `user`, whoever that is by now.
    async fn queue_notice(
        &self,
        user: &User,
        name: &str,
        extra: Value,
        client: Option<&ClientKey>,
    ) -> Result<()> {
        let to = Mailbox::parse(&user.email)?;
        let mut context = json!({
            "site_name": self.site_name,
            "reset_link": format!("{}{}", self.links.base_url, self.links.forgot_path),
        });
        if let (Value::Object(context), Value::Object(extra)) = (&mut context, extra) {
            context.extend(extra);
        }
        // Sensitive, as every mail about an account: the address leaves the queue with its job.
        let email = self.mailer.compose(name, to, &context, true)?;
        self.queue(email, name, client).await
    }

    /// Queue the notice `email` (of template `name`), charged to `client` if a request caused it.
    async fn queue(&self, email: Email, name: &str, client: Option<&ClientKey>) -> Result<()> {
        match client {
            Some(client) => match self.mailer.send_for(client, email).await? {
                Admitted::Queued(_) => {}
                Admitted::Throttled { .. } => {
                    tracing::info!(template = name, "an account notice was throttled");
                }
            },
            None => {
                self.mailer.send(email).await?;
            }
        }
        Ok(())
    }
}

/// The mail client key of a request: its proxy-aware address ([`crate::client`]), or the
/// shared key of address-less callers.
pub fn client_key(ip: Option<IpAddr>) -> ClientKey {
    ClientKey::from(ip)
}
