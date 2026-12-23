use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use corlith_core::{Error, Result, ValidationErrors, msg};
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{Attachment as LettreAttachment, MultiPart, SinglePart};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::address::{Mailbox, has_encoded_word, is_deceptive, is_forbidden};

/// Longest subject, in characters.
pub const MAX_SUBJECT_CHARS: usize = 255;
/// Most recipients (to + cc + bcc) of one message.
pub const MAX_RECIPIENTS: usize = 50;
/// Largest text or HTML body, in bytes.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Most attachments of one message.
pub const MAX_ATTACHMENTS: usize = 10;
/// Largest message: bodies plus attachments, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 10 * 1024 * 1024;
/// Most custom headers.
pub const MAX_HEADERS: usize = 20;
/// Longest custom header value, in bytes (the RFC 5322 line limit).
pub const MAX_HEADER_VALUE_BYTES: usize = 998;

/// A file attached to a message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub filename: String,
    /// A MIME type such as `application/pdf`.
    pub content_type: String,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub data: Vec<u8>,
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("filename", &self.filename)
            .field("content_type", &self.content_type)
            .field("bytes", &self.data.len())
            .finish()
    }
}

fn to_base64<S: Serializer>(data: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(data))
}

fn from_base64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    STANDARD.decode(text).map_err(serde::de::Error::custom)
}

/// An outgoing message. Build it with [`Email::builder`]; it is validated when built and
/// again before it is sent (it may have come back from a stored job payload).
///
/// `Debug` shows only the message id, the number of recipients and the sizes: bodies may
/// hold account tokens and must never reach logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    pub from: Mailbox,
    #[serde(default)]
    pub reply_to: Vec<Mailbox>,
    #[serde(default)]
    pub to: Vec<Mailbox>,
    #[serde(default)]
    pub cc: Vec<Mailbox>,
    #[serde(default)]
    pub bcc: Vec<Mailbox>,
    pub subject: String,
    pub text: Option<String>,
    pub html: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Extra `X-…` headers.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// `<unique@domain>`, stable across delivery attempts so receivers can deduplicate.
    pub message_id: String,
    /// The body holds a secret (an account link): its stored copy is erased once sent.
    #[serde(default)]
    pub sensitive: bool,
    /// The address that stops messages like this one (`List-Unsubscribe`): a `POST` to it is
    /// enough (RFC 8058).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_unsubscribe: Option<String>,
}

impl fmt::Debug for Email {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Email")
            .field("message_id", &self.message_id)
            .field("recipients", &self.recipient_count())
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .field("html_bytes", &self.html.as_ref().map(String::len))
            .field("attachments", &self.attachments.len())
            .finish_non_exhaustive()
    }
}

/// Builds an [`Email`].
#[derive(Debug, Clone)]
pub struct EmailBuilder {
    email: Email,
}

impl Email {
    /// A message from `from`, with a fresh message id in the sender's domain.
    pub fn builder(from: Mailbox) -> EmailBuilder {
        let message_id = format!("<{}@{}>", Uuid::now_v7().simple(), from.domain());
        EmailBuilder {
            email: Email {
                from,
                reply_to: Vec::new(),
                to: Vec::new(),
                cc: Vec::new(),
                bcc: Vec::new(),
                subject: String::new(),
                text: None,
                html: None,
                attachments: Vec::new(),
                headers: Vec::new(),
                message_id,
                sensitive: false,
                list_unsubscribe: None,
            },
        }
    }

    pub fn recipient_count(&self) -> usize {
        self.to.len() + self.cc.len() + self.bcc.len()
    }

    /// Every recipient, `to` then `cc` then `bcc`.
    pub fn recipients(&self) -> impl Iterator<Item = &Mailbox> {
        self.to.iter().chain(&self.cc).chain(&self.bcc)
    }

    /// Check every rule (the constants of this module, header safety, address syntax).
    pub fn validate(&self) -> Result<()> {
        let mut errors = ValidationErrors::new();
        let recipients = self.recipient_count();
        if recipients == 0 {
            errors.add("to", msg!("mail-recipients-none"));
        }
        if recipients > MAX_RECIPIENTS {
            errors.add("to", msg!("mail-recipients-many", max = MAX_RECIPIENTS));
        }
        let subject_chars = self.subject.chars().count();
        if self.subject.trim().is_empty() || subject_chars > MAX_SUBJECT_CHARS {
            errors.add(
                "subject",
                msg!("mail-subject-length", max = MAX_SUBJECT_CHARS),
            );
        }
        if self.subject.chars().any(is_forbidden) {
            errors.add("subject", msg!("mail-subject-control"));
        }
        if self.subject.chars().any(is_deceptive) || has_encoded_word(&self.subject) {
            errors.add("subject", msg!("mail-subject-deceptive"));
        }
        if self.text.is_none() && self.html.is_none() {
            errors.add("body", msg!("mail-body-required"));
        }
        for (field, body) in [("text", &self.text), ("html", &self.html)] {
            if let Some(body) = body {
                if body.len() > MAX_BODY_BYTES {
                    errors.add(field, msg!("mail-body-long", max = MAX_BODY_BYTES));
                }
                if body.contains('\0') {
                    errors.add(field, msg!("mail-body-nul"));
                }
            }
        }
        if self.attachments.len() > MAX_ATTACHMENTS {
            errors.add(
                "attachments",
                msg!("mail-attachments-many", max = MAX_ATTACHMENTS),
            );
        }
        for attachment in &self.attachments {
            let name = &attachment.filename;
            if name.is_empty()
                || name.chars().count() > 255
                || name
                    .chars()
                    .any(|c| is_forbidden(c) || matches!(c, '/' | '\\' | '"'))
            {
                errors.add("attachments", msg!("mail-attachment-name"));
            }
            if ContentType::parse(&attachment.content_type).is_err()
                || attachment.content_type.chars().any(is_forbidden)
            {
                errors.add("attachments", msg!("mail-attachment-type"));
            }
        }
        if self.size() > MAX_MESSAGE_BYTES {
            errors.add(
                "attachments",
                msg!("mail-message-long", max = MAX_MESSAGE_BYTES),
            );
        }
        if self.headers.len() > MAX_HEADERS {
            errors.add("headers", msg!("mail-headers-many", max = MAX_HEADERS));
        }
        for (name, value) in &self.headers {
            if !valid_header_name(name) {
                errors.add("headers", msg!("mail-header-name"));
            }
            if value.len() > MAX_HEADER_VALUE_BYTES
                || value.chars().any(|c| is_forbidden(c) || is_deceptive(c))
                || has_encoded_word(value)
            {
                errors.add("headers", msg!("mail-header-value"));
            }
        }
        if let Some(address) = &self.list_unsubscribe
            && !valid_unsubscribe(address)
        {
            errors.add("list_unsubscribe", msg!("mail-header-value"));
        }
        if !valid_message_id(&self.message_id) {
            errors.add(
                "message_id",
                msg!("mail-message-id", format = "<unique@domain>"),
            );
        }
        errors.into_result()
    }

    /// Bodies plus attachments, in bytes.
    pub fn size(&self) -> usize {
        self.text.as_ref().map_or(0, String::len)
            + self.html.as_ref().map_or(0, String::len)
            + self.attachments.iter().map(|a| a.data.len()).sum::<usize>()
    }

    /// The `lettre` message, after validation.
    pub(crate) fn to_message(&self) -> Result<lettre::Message> {
        self.validate()?;
        let mut builder = lettre::Message::builder()
            .from(self.from.to_lettre()?)
            .subject(self.subject.clone())
            .message_id(Some(self.message_id.clone()))
            .date_now();
        for mailbox in &self.reply_to {
            builder = builder.reply_to(mailbox.to_lettre()?);
        }
        for mailbox in &self.to {
            builder = builder.to(mailbox.to_lettre()?);
        }
        for mailbox in &self.cc {
            builder = builder.cc(mailbox.to_lettre()?);
        }
        for mailbox in &self.bcc {
            builder = builder.bcc(mailbox.to_lettre()?);
        }
        for (name, value) in &self.headers {
            let name = HeaderName::new_from_ascii(name.clone())
                .map_err(|_| Error::invalid("headers", "invalid header name"))?;
            builder = builder.raw_header(HeaderValue::new(name, value.clone()));
        }
        if let Some(address) = &self.list_unsubscribe {
            for (name, value) in [
                ("List-Unsubscribe", format!("<{address}>")),
                (
                    "List-Unsubscribe-Post",
                    "List-Unsubscribe=One-Click".to_owned(),
                ),
            ] {
                let name = HeaderName::new_from_ascii(name.to_owned())
                    .map_err(|_| Error::invalid("headers", "invalid header name"))?;
                builder = builder.raw_header(HeaderValue::new(name, value));
            }
        }
        let body = match (&self.text, &self.html) {
            (Some(text), Some(html)) => {
                MultiPart::alternative_plain_html(text.clone(), html.clone())
            }
            (Some(text), None) => MultiPart::mixed().singlepart(SinglePart::plain(text.clone())),
            (None, Some(html)) => MultiPart::mixed().singlepart(SinglePart::html(html.clone())),
            (None, None) => return Err(Error::invalid("body", "a text or HTML body is required")),
        };
        let message = if self.attachments.is_empty() {
            builder.multipart(body)
        } else {
            let mut mixed = MultiPart::mixed().multipart(body);
            for attachment in &self.attachments {
                let content_type = ContentType::parse(&attachment.content_type)
                    .map_err(|_| Error::invalid("attachments", "a content type is invalid"))?;
                mixed = mixed.singlepart(
                    LettreAttachment::new(attachment.filename.clone())
                        .body(attachment.data.clone(), content_type),
                );
            }
            builder.multipart(mixed)
        };
        message.map_err(|error| Error::invalid("email", error.to_string()))
    }
}

/// `X-` followed by letters, digits and `-`, at most 64 characters.
fn valid_header_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("X-").or_else(|| name.strip_prefix("x-")) else {
        return false;
    };
    !rest.is_empty()
        && name.len() <= 64
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A web address of printable ASCII that cannot end the `<…>` it is written in, or the line.
fn valid_unsubscribe(address: &str) -> bool {
    (address.starts_with("https://") || address.starts_with("http://"))
        && address.len() <= MAX_HEADER_VALUE_BYTES - 2
        && address
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>' | b',' | b'"'))
}

/// `<left@right>` made of `atext` characters and dots.
fn valid_message_id(id: &str) -> bool {
    let Some(inner) = id.strip_prefix('<').and_then(|id| id.strip_suffix('>')) else {
        return false;
    };
    let Some((left, right)) = inner.split_once('@') else {
        return false;
    };
    let atext = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    id.len() <= 250
        && !left.is_empty()
        && !right.is_empty()
        && left.chars().all(atext)
        && right.chars().all(atext)
}

impl EmailBuilder {
    pub fn to(mut self, mailbox: Mailbox) -> Self {
        self.email.to.push(mailbox);
        self
    }

    pub fn cc(mut self, mailbox: Mailbox) -> Self {
        self.email.cc.push(mailbox);
        self
    }

    pub fn bcc(mut self, mailbox: Mailbox) -> Self {
        self.email.bcc.push(mailbox);
        self
    }

    pub fn reply_to(mut self, mailbox: Mailbox) -> Self {
        self.email.reply_to.push(mailbox);
        self
    }

    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.email.subject = subject.into();
        self
    }

    pub fn text(mut self, body: impl Into<String>) -> Self {
        self.email.text = Some(body.into());
        self
    }

    pub fn html(mut self, body: impl Into<String>) -> Self {
        self.email.html = Some(body.into());
        self
    }

    pub fn attach(mut self, attachment: Attachment) -> Self {
        self.email.attachments.push(attachment);
        self
    }

    /// An extra `X-…` header.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.email.headers.push((name.into(), value.into()));
        self
    }

    /// Replace the generated message id (`<unique@domain>`).
    pub fn message_id(mut self, id: impl Into<String>) -> Self {
        self.email.message_id = id.into();
        self
    }

    /// See [`Email::list_unsubscribe`].
    pub fn list_unsubscribe(mut self, address: impl Into<String>) -> Self {
        self.email.list_unsubscribe = Some(address.into());
        self
    }

    /// See [`Email::sensitive`].
    pub fn sensitive(mut self) -> Self {
        self.email.sensitive = true;
        self
    }

    pub fn build(self) -> Result<Email> {
        self.email.validate()?;
        Ok(self.email)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn mailbox(text: &str) -> Mailbox {
        Mailbox::parse(text).expect("valid")
    }

    fn base() -> EmailBuilder {
        Email::builder(mailbox("Site <site@example.com>"))
            .to(mailbox("alice@example.com"))
            .subject("Hello")
            .text("Hi Alice")
    }

    #[test]
    fn builds_a_complete_message() {
        let email = base()
            .cc(mailbox("bob@example.com"))
            .bcc(mailbox("audit@example.com"))
            .reply_to(mailbox("help@example.com"))
            .html("<p>Hi Alice</p>")
            .header("X-Campaign", "welcome")
            .attach(Attachment {
                filename: "terms.txt".into(),
                content_type: "text/plain".into(),
                data: b"the terms".to_vec(),
            })
            .build()
            .expect("valid");
        assert!(email.message_id.ends_with("@example.com>"));
        assert_eq!(email.recipient_count(), 3);
        assert_eq!(email.recipients().count(), 3);
        let formatted =
            String::from_utf8(email.to_message().expect("renders").formatted()).expect("utf-8");
        assert!(formatted.contains("Subject: Hello"));
        assert!(formatted.contains("X-Campaign: welcome"));
        assert!(formatted.contains(&format!("Message-ID: {}", email.message_id)));
        assert!(formatted.contains("terms.txt"));
        assert!(!formatted.contains("Bcc:"), "bcc stays out of the headers");
        let json = serde_json::to_string(&email).expect("serializes");
        assert!(
            json.contains("dGhlIHRlcm1z"),
            "attachments travel as base64"
        );
        assert_eq!(serde_json::from_str::<Email>(&json).expect("parses"), email);
        let debug = format!("{email:?}");
        assert!(
            !debug.contains("Hi Alice") && !debug.contains("alice@"),
            "{debug}"
        );
        assert!(format!("{:?}", email.attachments[0]).contains("bytes: 9"));
        // Text only and HTML only both render.
        base()
            .build()
            .expect("valid")
            .to_message()
            .expect("renders");
        let html_only = Email::builder(mailbox("site@example.com"))
            .to(mailbox("a@example.com"))
            .subject("x")
            .html("<b>x</b>")
            .sensitive()
            .message_id("<fixed.id@example.com>")
            .build()
            .expect("valid");
        assert!(html_only.sensitive);
        html_only.to_message().expect("renders");
    }

    #[test]
    fn an_unsubscribe_address_is_announced_for_one_click() {
        let email = base()
            .list_unsubscribe("https://example.com/stop/abc?x=1")
            .build()
            .expect("valid");
        let sent =
            String::from_utf8(email.to_message().expect("renders").formatted()).expect("utf-8");
        assert!(sent.contains("List-Unsubscribe: <https://example.com/stop/abc?x=1>\r\n"));
        assert!(sent.contains("List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n"));
        for address in [
            "https://example.com/>\r\nBcc: x@evil.test",
            "https://example.com/>, <https://evil.test/",
            "https://example.com/a b",
            "mailto:a@example.com",
            "",
        ] {
            assert!(
                base().list_unsubscribe(address).build().is_err(),
                "{address}"
            );
        }
    }

    #[test]
    fn refuses_header_injection_and_limits() {
        let cases: Vec<(&str, EmailBuilder)> = vec![
            ("subject", base().subject("Hi\r\nBcc: attacker@evil.test")),
            ("subject", base().subject("Hi\nBcc: attacker@evil.test")),
            ("subject", base().subject("Hi\u{2028}there")),
            ("subject", base().subject("")),
            ("subject", base().subject("s".repeat(256))),
            (
                "headers",
                base().header("X-Ok", "a\r\nBcc: attacker@evil.test"),
            ),
            ("headers", base().header("Bcc", "attacker@evil.test")),
            ("headers", base().header("X-", "v")),
            ("headers", base().header("X-Bad Name", "v")),
            ("headers", base().header("X-Long", "v".repeat(999))),
            ("message_id", base().message_id("<a@b>\r\nBcc: x@evil.test")),
            ("message_id", base().message_id("no-brackets@example.com")),
            ("message_id", base().message_id("<no-at>")),
            ("text", base().text("nul\0byte")),
            ("text", base().text("x".repeat(MAX_BODY_BYTES + 1))),
            (
                "attachments",
                base().attach(Attachment {
                    filename: "../../etc/passwd".into(),
                    content_type: "text/plain".into(),
                    data: vec![1],
                }),
            ),
            (
                "attachments",
                base().attach(Attachment {
                    filename: "a.txt".into(),
                    content_type: "text/plain\r\nX-Evil: 1".into(),
                    data: vec![1],
                }),
            ),
            (
                "attachments",
                base().attach(Attachment {
                    filename: "big.bin".into(),
                    content_type: "application/octet-stream".into(),
                    data: vec![0; MAX_MESSAGE_BYTES],
                }),
            ),
        ];
        for (field, builder) in cases {
            let error = builder.build().expect_err(field);
            assert!(
                matches!(&error, Error::Validation(errors) if !errors.get(field).is_empty()),
                "{field}: {error}"
            );
        }
        let none = Email::builder(mailbox("site@example.com"))
            .subject("x")
            .text("y");
        assert!(none.build().is_err(), "no recipients");
        let no_body = Email::builder(mailbox("site@example.com"))
            .to(mailbox("a@example.com"))
            .subject("x");
        assert!(no_body.build().is_err(), "no body");
        let mut many = base();
        for n in 0..MAX_RECIPIENTS {
            many = many.bcc(mailbox(&format!("r{n}@example.com")));
        }
        assert!(many.build().is_err(), "too many recipients");
        let mut headers = base();
        for n in 0..=MAX_HEADERS {
            headers = headers.header(format!("X-H{n}"), "v");
        }
        assert!(headers.build().is_err());
        let mut files = base();
        for n in 0..=MAX_ATTACHMENTS {
            files = files.attach(Attachment {
                filename: format!("f{n}.txt"),
                content_type: "text/plain".into(),
                data: vec![1],
            });
        }
        assert!(files.build().is_err());
        // A stored payload is checked again: an injected address does not deserialize.
        let mut json: serde_json::Value =
            serde_json::to_value(base().build().expect("valid")).expect("serializes");
        json["to"] = serde_json::json!(["a@example.com\r\nBcc: x@evil.test"]);
        assert!(serde_json::from_value::<Email>(json.clone()).is_err());
        json["to"] = serde_json::json!(["a@example.com"]);
        json["subject"] = serde_json::json!("Hi\r\nBcc: x@evil.test");
        let parsed: Email = serde_json::from_value(json).expect("structurally fine");
        assert!(
            parsed.to_message().is_err(),
            "validated again before sending"
        );
    }

    proptest! {
        #[test]
        fn any_line_break_in_a_header_value_is_refused(
            before in "\\PC{0,20}",
            breaker in prop::sample::select(vec!["\r", "\n", "\r\n", "\u{85}", "\u{2028}", "\u{0}", "\u{1b}"]),
            after in "\\PC{0,20}",
        ) {
            let value = format!("{before}{breaker}{after}");
            prop_assert!(base().subject(value.clone()).build().is_err());
            prop_assert!(base().header("X-Test", value.clone()).build().is_err());
            let id = format!("<{value}@example.com>");
            prop_assert!(base().message_id(id).build().is_err());
        }

        #[test]
        fn rendered_headers_never_gain_a_line(subject in "\\PC{1,100}") {
            if let Ok(email) = base().subject(subject).build() {
                let formatted = email.to_message().expect("renders").formatted();
                let text = String::from_utf8_lossy(&formatted);
                let (head, _) = text.split_once("\r\n\r\n").expect("has a body");
                for line in head.split("\r\n") {
                    // Every header line is a header or a folded continuation.
                    prop_assert!(
                        line.starts_with(' ') || line.starts_with('\t') || line.contains(": "),
                        "{line}"
                    );
                }
                prop_assert_eq!(head.matches("\r\nBcc:").count(), 0);
            }
        }
    }
}
