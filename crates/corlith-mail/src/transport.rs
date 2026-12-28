//! Where messages go: SMTP, the development log, or (feature `testing`) memory.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Result};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::message::Email;
use crate::settings::{MailSettings, TlsMode};

/// Whether retrying a failed send can help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// The server or network had a problem (4xx reply, connection, timeout): retry later.
    Transient,
    /// The server refused the message for good (5xx reply: unknown recipient, failed
    /// authentication, policy): do not retry.
    Permanent,
    /// The server fell silent or the connection broke with the message under way: it may have
    /// taken it. A retry can help, and can make it two messages.
    CutOff,
}

/// A failed send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendError {
    pub kind: FailureKind,
    pub message: String,
}

impl SendError {
    pub fn transient(message: impl fmt::Display) -> Self {
        Self {
            kind: FailureKind::Transient,
            message: message.to_string(),
        }
    }

    pub fn cut_off(message: impl fmt::Display) -> Self {
        Self {
            kind: FailureKind::CutOff,
            message: message.to_string(),
        }
    }

    pub fn permanent(message: impl fmt::Display) -> Self {
        Self {
            kind: FailureKind::Permanent,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Sends one message. Implementations must not log bodies.
#[async_trait]
pub trait Transport: Send + Sync + fmt::Debug {
    async fn send(&self, email: &Email) -> std::result::Result<(), SendError>;

    /// Whether the server answers and lets the site in, without a message. Asked before a message
    /// is tried again where it matters that a failure proves nothing was sent. A transport that
    /// cannot tell says yes.
    async fn reach(&self) -> std::result::Result<(), SendError> {
        Ok(())
    }

    /// The longest that [`send`](Self::send) or [`reach`](Self::reach) may take, each: the mailer
    /// gives up then.
    fn patience(&self) -> Duration {
        DEFAULT_PATIENCE
    }
}

/// [`Transport::patience`] of a transport that says nothing of it, and of the settings.
pub(crate) const DEFAULT_PATIENCE: Duration = Duration::from_secs(60);

/// SMTP over `lettre` with rustls (the platform's certificate verifier, plus an optional
/// extra root from [`MailSettings::ca_file`]). TLS is required unless the settings
/// explicitly chose plaintext.
#[derive(Clone)]
pub struct SmtpTransport {
    inner: AsyncSmtpTransport<Tokio1Executor>,
    /// Limit for one whole send. `lettre`'s own timeout covers only the TCP connect, not
    /// the TLS handshake or the server's replies, so a stalled server would hang forever.
    deadline: Duration,
    host: String,
    port: u16,
    tls: TlsMode,
}

impl fmt::Debug for SmtpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpTransport")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("deadline", &self.deadline)
            .finish_non_exhaustive()
    }
}

impl SmtpTransport {
    /// Build from validated settings (the CA file, if any, is read now).
    pub fn new(settings: &MailSettings) -> Result<Self> {
        let host = settings.host.trim().to_owned();
        let port = settings.port();
        let tls = |host: &str| -> Result<TlsParameters> {
            let mut builder = TlsParameters::builder(host.to_owned());
            if let Some(path) = &settings.ca_file {
                let pem = std::fs::read(path).map_err(|error| {
                    Error::config(format!("mail.ca_file {}: {error}", path.display()))
                })?;
                let certificate = Certificate::from_pem(&pem)
                    .map_err(|error| Error::config(format!("mail.ca_file: {error}")))?;
                builder = builder.add_root_certificate(certificate);
            }
            builder
                .build_rustls()
                .map_err(|error| Error::config(format!("mail TLS: {error}")))
        };
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host.clone())
            .port(port)
            .timeout(Some(Duration::from_secs(settings.timeout_secs)));
        builder = match settings.tls {
            TlsMode::StartTls => builder.tls(Tls::Required(tls(&host)?)),
            TlsMode::Implicit => builder.tls(Tls::Wrapper(tls(&host)?)),
            TlsMode::None => builder.tls(Tls::None),
        };
        if let (Some(user), Some(password)) = (&settings.username, &settings.password) {
            builder = builder.credentials(Credentials::new(user.clone(), password.clone()));
        }
        Ok(Self {
            inner: builder.build(),
            deadline: Duration::from_secs(settings.timeout_secs),
            host,
            port,
            tls: settings.tls,
        })
    }
}

#[async_trait]
impl Transport for SmtpTransport {
    async fn send(&self, email: &Email) -> std::result::Result<(), SendError> {
        let message = email
            .to_message()
            .map_err(|error| SendError::permanent(format!("invalid message: {error}")))?;
        match tokio::time::timeout(self.deadline, self.inner.send(message)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) if error.is_permanent() => Err(SendError::permanent(error)),
            Ok(Err(error)) if surely_not_sent(&error) => Err(SendError::transient(error)),
            Ok(Err(error)) => Err(SendError::cut_off(error)),
            Err(_) => Err(SendError::cut_off(format!(
                "the SMTP server did not complete the send within {}s",
                self.deadline.as_secs()
            ))),
        }
    }

    fn patience(&self) -> Duration {
        self.deadline
    }

    /// Connects, signs in and leaves again.
    async fn reach(&self) -> std::result::Result<(), SendError> {
        match tokio::time::timeout(self.deadline, self.inner.test_connection()).await {
            Ok(Ok(true)) => Ok(()),
            Ok(Ok(false)) => Err(SendError::transient("the SMTP server is not ready")),
            Ok(Err(error)) if error.is_permanent() => Err(SendError::permanent(error)),
            Ok(Err(error)) => Err(SendError::transient(error)),
            Err(_) => Err(SendError::transient(format!(
                "the SMTP server did not answer within {}s",
                self.deadline.as_secs()
            ))),
        }
    }
}

/// Whether a send that ended with `error` certainly left no message with the server: it said so
/// (4xx), the site was not connected yet, or it did not trust the server's certificate.
fn surely_not_sent(error: &lettre::transport::smtp::Error) -> bool {
    if error.is_transient() || error.is_tls() || error.is_client() {
        return true;
    }
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>()
            && (io.kind() == std::io::ErrorKind::ConnectionRefused || refused_certificate(io))
        {
            return true;
        }
        source = cause.source();
    }
    false
}

/// Whether the site refused the server's certificate, which it looks at before it sends any
/// message. Only this error of TLS: others can come with the message under way.
fn refused_certificate(io: &std::io::Error) -> bool {
    io.get_ref()
        .and_then(|inner| inner.downcast_ref::<tokio_rustls::rustls::Error>())
        .is_some_and(|error| {
            matches!(
                error,
                tokio_rustls::rustls::Error::InvalidCertificate(_)
                    | tokio_rustls::rustls::Error::NoCertificatesPresented
            )
        })
}

/// For development: logs that a message would have been sent. Never logs bodies; the
/// subject and recipients only at `debug`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogTransport;

#[async_trait]
impl Transport for LogTransport {
    async fn send(&self, email: &Email) -> std::result::Result<(), SendError> {
        email
            .validate()
            .map_err(|error| SendError::permanent(format!("invalid message: {error}")))?;
        tracing::info!(
            message_id = %email.message_id,
            recipients = email.recipient_count(),
            "mail not sent (log transport)"
        );
        tracing::debug!(
            message_id = %email.message_id,
            subject = %email.subject,
            to = ?email.recipients().map(|m| m.address()).collect::<Vec<_>>(),
            "mail headers (log transport)"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Mailbox;

    #[tokio::test]
    async fn log_transport_validates_and_accepts() {
        let email = Email::builder(Mailbox::parse("a@example.com").expect("valid"))
            .to(Mailbox::parse("b@example.com").expect("valid"))
            .subject("s")
            .text("t")
            .build()
            .expect("valid");
        assert_eq!(LogTransport.send(&email).await, Ok(()));
        let mut bad = email.clone();
        bad.subject = "a\r\nb".into();
        let error = LogTransport.send(&bad).await.expect_err("invalid");
        assert_eq!(error.kind, FailureKind::Permanent);
        assert_eq!(SendError::transient("x").to_string(), "x");
    }
}
