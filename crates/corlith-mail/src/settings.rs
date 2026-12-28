//! `MailSettings`: the `[mail]` section the kernel will embed in its settings.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use corlith_core::settings::is_loopback_host;
use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::address::Mailbox;
use crate::admission::AdmissionLimits;
use crate::delivery::MailerConfig;
use crate::transport::{LogTransport, SmtpTransport, Transport};

/// Which transport delivers mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    /// Log instead of sending (development).
    #[default]
    Log,
    Smtp,
}

/// How the SMTP connection is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// Plain connection upgraded with `STARTTLS`, which is required (port 587).
    #[default]
    StartTls,
    /// TLS from the first byte (port 465).
    Implicit,
    /// No encryption. Refused in production unless `allow_plaintext`; never with
    /// credentials, unless the server is this machine.
    None,
}

/// Outbound mail configuration.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailSettings {
    pub transport: TransportKind,
    pub host: String,
    /// Default by TLS mode: 587, 465 or 25.
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tls: TlsMode,
    /// Permit `tls = "none"` in production.
    pub allow_plaintext: bool,
    /// An extra trusted root certificate (PEM), for a relay with a private CA.
    pub ca_file: Option<PathBuf>,
    /// Limit for one whole send: connecting, TLS, every command and the data.
    pub timeout_secs: u64,
    /// The sender of every message, e.g. `Example <no-reply@example.com>`.
    pub from: String,
    pub reply_to: Option<String>,
    /// Messages one address may receive per hour, per class of mail.
    pub per_recipient_per_hour: u32,
    /// Module mail sent per minute, all recipients together.
    pub global_per_minute: u32,
    /// Password-reset mail sent per minute: a budget of its own.
    pub reset_per_minute: u32,
    /// Sign-up mail sent per minute: a budget of its own.
    pub verification_per_minute: u32,
    /// Requests one client (IPv4 address or IPv6 /64) may make per class and window.
    pub admission_per_client: u32,
    /// Requests all clients of one network (IPv4 /24, IPv6 /48) may make per class and window.
    pub admission_per_network: u32,
    /// Requests all clients together may make per class and window.
    pub admission_global: u32,
    pub admission_window_secs: u64,
    /// Delivery attempts before a message is dead.
    pub max_attempts: u32,
}

impl Default for MailSettings {
    fn default() -> Self {
        Self {
            transport: TransportKind::Log,
            host: String::new(),
            port: None,
            username: None,
            password: None,
            tls: TlsMode::StartTls,
            allow_plaintext: false,
            ca_file: None,
            timeout_secs: crate::transport::DEFAULT_PATIENCE.as_secs(),
            from: "Corlith <no-reply@localhost.localdomain>".to_owned(),
            reply_to: None,
            per_recipient_per_hour: 20,
            global_per_minute: 600,
            reset_per_minute: 120,
            verification_per_minute: 120,
            admission_per_client: AdmissionLimits::default().per_client,
            admission_per_network: AdmissionLimits::default().per_network,
            admission_global: AdmissionLimits::default().global,
            admission_window_secs: AdmissionLimits::default().window.as_secs(),
            max_attempts: 8,
        }
    }
}

/// The password is never shown.
impl fmt::Debug for MailSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailSettings")
            .field("transport", &self.transport)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("tls", &self.tls)
            .field("allow_plaintext", &self.allow_plaintext)
            .field("ca_file", &self.ca_file)
            .field("timeout_secs", &self.timeout_secs)
            .field("from", &self.from)
            .field("reply_to", &self.reply_to)
            .field("per_recipient_per_hour", &self.per_recipient_per_hour)
            .field("global_per_minute", &self.global_per_minute)
            .field("reset_per_minute", &self.reset_per_minute)
            .field("verification_per_minute", &self.verification_per_minute)
            .field("admission_per_client", &self.admission_per_client)
            .field("admission_per_network", &self.admission_per_network)
            .field("admission_global", &self.admission_global)
            .field("admission_window_secs", &self.admission_window_secs)
            .field("max_attempts", &self.max_attempts)
            .finish()
    }
}

impl MailSettings {
    /// The configured port, or the TLS mode's standard one.
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(match self.tls {
            TlsMode::StartTls => 587,
            TlsMode::Implicit => 465,
            TlsMode::None => 25,
        })
    }

    /// Reject unusable or unsafe settings. `production` refuses plaintext SMTP unless
    /// `allow_plaintext` is set.
    pub fn validate(&self, production: bool) -> Result<()> {
        Mailbox::parse(&self.from)
            .map_err(|_| Error::config("mail.from must be a valid address"))?;
        if let Some(reply_to) = &self.reply_to {
            Mailbox::parse(reply_to)
                .map_err(|_| Error::config("mail.reply_to must be a valid address"))?;
        }
        if self.per_recipient_per_hour == 0
            || self.global_per_minute == 0
            || self.reset_per_minute == 0
            || self.verification_per_minute == 0
            || self.max_attempts == 0
        {
            return Err(Error::config(
                "mail.per_recipient_per_hour, mail.global_per_minute, mail.reset_per_minute, mail.verification_per_minute and mail.max_attempts must be greater than zero",
            ));
        }
        self.admission().validate()?;
        if self.transport == TransportKind::Log {
            return Ok(());
        }
        let host = self.host.trim();
        if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(Error::config(
                "mail.host is required for the SMTP transport",
            ));
        }
        if self.timeout_secs == 0 {
            return Err(Error::config("mail.timeout_secs must be greater than zero"));
        }
        if self.username.is_some() != self.password.is_some() {
            return Err(Error::config(
                "mail.username and mail.password must be set together",
            ));
        }
        if self.tls == TlsMode::None {
            if production && !self.allow_plaintext {
                return Err(Error::config(
                    "mail.tls = \"none\" sends mail unencrypted; it is refused in production \
                     unless mail.allow_plaintext is set",
                ));
            }
            if self.username.is_some() && !is_loopback_host(host) {
                return Err(Error::config(
                    "mail credentials are never sent over an unencrypted connection; use \
                     mail.tls = \"start_tls\" or \"implicit\"",
                ));
            }
        }
        Ok(())
    }

    /// The transport these settings describe (validate first).
    pub fn transport(&self) -> Result<Arc<dyn Transport>> {
        Ok(match self.transport {
            TransportKind::Log => Arc::new(LogTransport),
            TransportKind::Smtp => Arc::new(SmtpTransport::new(self)?),
        })
    }

    /// The delivery options these settings describe.
    pub fn mailer_config(&self) -> Result<MailerConfig> {
        Ok(MailerConfig {
            from: Mailbox::parse(&self.from)
                .map_err(|_| Error::config("mail.from must be a valid address"))?,
            reply_to: self
                .reply_to
                .as_deref()
                .map(Mailbox::parse)
                .transpose()
                .map_err(|_| Error::config("mail.reply_to must be a valid address"))?,
            per_recipient_per_hour: self.per_recipient_per_hour,
            global_per_minute: self.global_per_minute,
            reset_per_minute: self.reset_per_minute,
            verification_per_minute: self.verification_per_minute,
            admission: self.admission(),
            max_attempts: self.max_attempts,
        })
    }

    fn admission(&self) -> AdmissionLimits {
        AdmissionLimits {
            per_client: self.admission_per_client,
            per_network: self.admission_per_network,
            global: self.admission_global,
            window: std::time::Duration::from_secs(self.admission_window_secs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smtp() -> MailSettings {
        MailSettings {
            transport: TransportKind::Smtp,
            host: "smtp.example.com".into(),
            username: Some("user".into()),
            password: Some("hunter2".into()),
            ..MailSettings::default()
        }
    }

    #[test]
    fn defaults_are_valid_and_ports_follow_the_tls_mode() {
        let defaults = MailSettings::default();
        defaults.validate(true).expect("log transport is fine");
        assert_eq!(defaults.port(), 587);
        let implicit = MailSettings {
            tls: TlsMode::Implicit,
            ..smtp()
        };
        assert_eq!(implicit.port(), 465);
        let plain = MailSettings {
            tls: TlsMode::None,
            ..MailSettings::default()
        };
        assert_eq!(plain.port(), 25);
        assert_eq!(
            MailSettings {
                port: Some(2525),
                ..smtp()
            }
            .port(),
            2525
        );
        smtp().validate(true).expect("valid");
        let config = smtp().mailer_config().expect("valid");
        assert_eq!(config.from.address(), "no-reply@localhost.localdomain");
        assert!(smtp().transport().is_ok());
        assert!(defaults.transport().is_ok());
    }

    #[test]
    fn unsafe_or_incomplete_settings_are_refused() {
        let plaintext = MailSettings {
            tls: TlsMode::None,
            username: None,
            password: None,
            ..smtp()
        };
        assert!(
            plaintext.validate(false).is_ok(),
            "development may use a local catcher"
        );
        assert!(
            plaintext.validate(true).is_err(),
            "production refuses plaintext"
        );
        let allowed = MailSettings {
            allow_plaintext: true,
            ..plaintext.clone()
        };
        assert!(allowed.validate(true).is_ok(), "unless explicitly allowed");
        let leaky = MailSettings {
            tls: TlsMode::None,
            allow_plaintext: true,
            ..smtp()
        };
        assert!(leaky.validate(true).is_err(), "credentials over plaintext");
        let local = MailSettings {
            host: "127.0.0.1".into(),
            ..leaky
        };
        assert!(local.validate(false).is_ok(), "except to this machine");
        let bad = [
            MailSettings {
                host: String::new(),
                ..smtp()
            },
            MailSettings {
                host: "a b".into(),
                ..smtp()
            },
            MailSettings {
                timeout_secs: 0,
                ..smtp()
            },
            MailSettings {
                password: None,
                ..smtp()
            },
            MailSettings {
                from: "not an address".into(),
                ..smtp()
            },
            MailSettings {
                from: "a@example.com\r\nBcc: x@evil.test".into(),
                ..smtp()
            },
            MailSettings {
                reply_to: Some("nope".into()),
                ..smtp()
            },
            MailSettings {
                per_recipient_per_hour: 0,
                ..smtp()
            },
        ];
        for settings in bad {
            assert!(
                matches!(settings.validate(false), Err(Error::Config(_))),
                "{settings:?}"
            );
        }
        let missing_ca = MailSettings {
            ca_file: Some("does/not/exist.pem".into()),
            ..smtp()
        };
        assert!(matches!(missing_ca.transport(), Err(Error::Config(_))));
        let debug = format!("{:?}", smtp());
        assert!(!debug.contains("hunter2") && debug.contains("[redacted]"));
        let parsed: MailSettings =
            serde_json::from_str(r#"{"transport":"smtp","tls":"implicit","host":"h"}"#)
                .expect("parses");
        assert_eq!(
            (parsed.transport, parsed.tls),
            (TransportKind::Smtp, TlsMode::Implicit)
        );
    }
}
