//! Outbound email.
//!
//! * [`Email`] is the message model (from, reply-to, to/cc/bcc, subject, text and HTML
//!   bodies, attachments, extra `X-` headers, a stable message id), validated strictly:
//!   no control or line-break character can reach a header or an address ([`Mailbox`]),
//!   and sizes are bounded (the `MAX_*` constants).
//! * [`Templates`] renders named templates to subject, text and HTML (auto-escaped), with
//!   built-in account templates ([`template::ACCOUNT_TEMPLATES`]) a site can override.
//! * [`Transport`]s: [`SmtpTransport`] (TLS required by default: STARTTLS or implicit,
//!   authentication, timeouts), [`LogTransport`] for development, and
//!   `testing::MemoryTransport`. [`MailSettings`] configures them and refuses unsafe
//!   combinations.
//! * [`Mailer`] delivers through `corlith-jobs`: each message is a [`SendMail`] job on the
//!   [`QUEUE`] queue, retried with backoff on transient failures, dead at once on permanent
//!   ones, never sent twice once recorded as sent, rate-limited per recipient and
//!   globally, and skipped for suppressed addresses ([`Mailer::suppress`]).
//! * With feature `auth`, [`AccountRequests`] serves the self-service account requests
//!   (identical request-path work for every address; tokens never stored) and
//!   [`MailNotifier`] is the `corlith_auth::AccountNotifier` it relies on.

mod address;
pub mod admission;
mod delivery;
mod limits;
mod message;
#[cfg(feature = "auth")]
mod notifier;
mod schema;
mod settings;
pub mod template;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod transport;

pub use crate::address::{MAX_ADDRESS_LEN, MAX_NAME_CHARS, Mailbox};
pub use crate::admission::{
    AdmissionLimits, MailClass, OVERFLOW_GROUP_PER_MINUTE, OVERFLOW_PER_MINUTE,
    OVERFLOW_SHARE_PER_MINUTE, RESERVE_PER_WINDOW,
};
pub use crate::delivery::{
    Admitted, Mailer, MailerConfig, QUEUE, RESET_QUEUE, RESET_SEND_DEADLINE, SUCCEEDED_RETENTION,
    SendMail, Suppression, SuppressionReason,
};
pub use crate::limits::ClientKey;
pub use crate::message::{
    Attachment, Email, EmailBuilder, MAX_ATTACHMENTS, MAX_BODY_BYTES, MAX_HEADER_VALUE_BYTES,
    MAX_HEADERS, MAX_MESSAGE_BYTES, MAX_RECIPIENTS, MAX_SUBJECT_CHARS,
};
#[cfg(feature = "auth")]
pub use crate::notifier::{
    AccountFlows, AccountLinks, AccountRequest, AccountRequests, MailNotifier, RequestKind,
    ResetOverflow, SignUpOverflow, request_stands,
};
pub use crate::schema::SCHEMA;
pub use crate::settings::{MailSettings, TlsMode, TransportKind};
pub use crate::template::{MailTemplate, Rendered, Templates};
pub use crate::transport::{FailureKind, LogTransport, SendError, SmtpTransport, Transport};

/// The provider name of this module's migrations.
pub const PROVIDER: &str = "mail";

/// What the host mints the mail module's producer with (`ProducerMint::module("mail",
/// corlith_mail::grants())`): the mail job types, in the [`QUEUE`] queue, and password-reset
/// requests in [`RESET_QUEUE`].
pub fn grants() -> corlith_jobs::Grants {
    let grants = corlith_jobs::Grants::new().job::<SendMail>();
    #[cfg(feature = "auth")]
    let grants = grants
        .job::<AccountRequest>()
        .job::<ResetOverflow>()
        .job::<SignUpOverflow>()
        .queue(RESET_QUEUE);
    grants
}
