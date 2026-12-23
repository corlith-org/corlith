//! Mail and other services as interface 0.3 extends them: messages to people the package does
//! not know, attachments and what became of a message; accounts at other services whose tokens
//! the package never sees; hosts an administrator typed; what the core found out about links.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::content::{ItemRef, MAX_ITEMS};
use crate::records::is_name;
use crate::services::{Mail, ServiceError, check_address, check_file_name, check_key, check_line};
use crate::ui::check_link;

/// Most copies of a message (`cc` and `bcc` each), and files attached to it.
pub const MAX_COPIES: usize = 10;
pub const MAX_ATTACHMENTS: usize = 10;
/// Largest size of the files attached to one message, together; the host adds them up.
pub const MAX_ATTACHED_BYTES: u64 = 5 * 1024 * 1024;
/// Largest picture `media-read` returns.
pub const MAX_PICTURE_BYTES: usize = 1024 * 1024;
/// Most hosts and scopes of one connection.
pub const MAX_CONNECTION_HOSTS: usize = 10;
pub const MAX_SCOPES: usize = 20;

type Checked<T = ()> = Result<T, ServiceError>;

fn invalid<T>(message: impl Into<String>) -> Checked<T> {
    Err(ServiceError::invalid(message))
}

/// Whom a message is for. The host finds the addresses of an account or a role itself, sends
/// each person a message of their own, and tells the package neither who nor how many.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recipient {
    Address { address: String },
    Account { id: String },
    Role { name: String },
}

/// A file sent along.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case", deny_unknown_fields)]
pub enum Attachment {
    /// A file a visitor sent to this package (`uploads`).
    Upload { id: String, name: String },
    /// A media item (`media:read`).
    Media { id: String, name: String },
}

/// A message with everything `mail-deliver` can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub recipient: Recipient,
    /// Its own `to` stays empty.
    pub mail: Mail,
    /// Where an answer goes: the visitor who filled in a form, say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// Copies, only of a message to an address and never of one of many.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bcc: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// One of `mail::senders`; the site's own when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    /// Count whether it is opened and its links are followed. The message says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tracking: bool,
}

impl Delivery {
    pub fn new(recipient: Recipient, mail: Mail) -> Self {
        Self {
            recipient,
            mail,
            reply_to: None,
            cc: Vec::new(),
            bcc: Vec::new(),
            attachments: Vec::new(),
            sender: None,
            tracking: false,
        }
    }

    pub fn check(&self) -> Checked {
        if !self.mail.to.is_empty() {
            return invalid("the recipient is `recipient`, not the message's `to`");
        }
        let mut mail = self.mail.clone();
        mail.to = "reader@example.org".to_owned();
        mail.check()?;
        match &self.recipient {
            Recipient::Address { address } => check_address(address)?,
            Recipient::Account { id } => check_key("the account", id)?,
            Recipient::Role { name } if is_name(name) => {}
            Recipient::Role { .. } => return invalid("not a role"),
        }
        let copies = !self.cc.is_empty() || !self.bcc.is_empty();
        // Whoever gets a copy would read the address of somebody the package does not know, or
        // hold their way to unsubscribe.
        if copies && (mail.bulk || !matches!(self.recipient, Recipient::Address { .. })) {
            return invalid("copies go with a single message to an address only");
        }
        if self.cc.len() > MAX_COPIES || self.bcc.len() > MAX_COPIES {
            return invalid(format!("at most {MAX_COPIES} copies of each kind"));
        }
        let mut addresses = self
            .cc
            .iter()
            .chain(&self.bcc)
            .chain(&self.reply_to)
            .chain(&self.sender);
        addresses.try_for_each(|address| check_address(address))?;
        if self.attachments.len() > MAX_ATTACHMENTS {
            return invalid(format!("at most {MAX_ATTACHMENTS} files"));
        }
        for attachment in &self.attachments {
            let (Attachment::Upload { id, name } | Attachment::Media { id, name }) = attachment;
            check_key("a file", id)?;
            check_file_name(name)?;
        }
        Ok(())
    }
}

/// `mail.result`: what became of a message of `mail-deliver`. For one to a role there is one
/// `sent` for all of it, and nothing about any single person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailResult {
    pub at: String,
    /// What `mail-deliver` answered.
    pub message: String,
    pub result: MailOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailOutcome {
    Sent,
    Failed,
    Bounced,
    Complained,
    /// Only with `tracking`.
    Opened,
    Followed,
}

/// One `[[connections]]` entry: an account of the site at another service. An administrator
/// signs in there once; the host keeps the tokens sealed, renews them, and adds them to the
/// package's requests to `hosts` and to nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub name: String,
    pub title: String,
    /// `https` addresses of the provider, without a query.
    pub authorize_url: String,
    pub token_url: String,
    /// The hosts the token is sent to.
    pub hosts: Vec<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// The settings holding what the provider gave the site: any text, and a `secret`.
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    /// Nobody signed in there yet.
    None,
    Connected,
    /// The service took the access back: an administrator signs in again.
    Ended,
}

/// Which links `links-query` tells of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LinkQuery {
    /// Only links that did not work.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub broken: bool,
    /// Only those of one item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemRef>,
    /// 1 to [`MAX_ITEMS`]; 50 when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl LinkQuery {
    pub fn check(&self) -> Checked {
        self.item.as_ref().map_or(Ok(()), ItemRef::check)?;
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

/// A link the core found in published content and tried.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundLink {
    pub address: String,
    pub items: Vec<ItemRef>,
    /// `None`: no answer at all.
    pub status: Option<u16>,
    /// Where a redirect led.
    #[serde(default)]
    pub leads_to: Option<String>,
    /// When it was tried, as [`is_time`](crate::records::is_time) text.
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPage {
    pub links: Vec<FoundLink>,
    #[serde(default)]
    pub next: Option<String>,
}

/// Whether `bytes` begin like a picture the media library takes. The library checks the whole
/// file; this keeps everything else a host may answer from getting that far.
pub fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

impl Connection {
    /// What is wrong with the declaration, for the manifest check. (The host names and the
    /// settings are checked there.)
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !is_name(&self.name) {
            problems.push("not a name".to_owned());
        }
        problems.extend(
            check_line("the title", &self.title, true)
                .err()
                .map(|e| e.message),
        );
        for url in [&self.authorize_url, &self.token_url] {
            if !url.starts_with("https://") || check_link(url).is_err() || url.contains(['?', '#'])
            {
                problems.push(format!("`{url}` is not an https address without a query"));
            }
        }
        if !(1..=MAX_CONNECTION_HOSTS).contains(&self.hosts.len()) {
            problems.push(format!("1 to {MAX_CONNECTION_HOSTS} `hosts`"));
        }
        let scope = |scope: &String| {
            (1..=200).contains(&scope.len())
                && scope
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
        };
        if self.scopes.len() > MAX_SCOPES || !self.scopes.iter().all(scope) {
            problems.push(format!(
                "at most {MAX_SCOPES} `scopes` without spaces or quotes"
            ));
        }
        problems
    }
}

/// Other services as a [`crate::services::MemoryServices`] has them.
#[derive(Debug, Clone, Default)]
pub struct MemoryOutside {
    /// What a delivery may name as its sender.
    pub senders: Vec<String>,
    pub deliveries: Vec<Delivery>,
    /// The token of each connection an administrator signed in to.
    pub tokens: BTreeMap<String, String>,
    pub pictures: BTreeMap<String, Vec<u8>>,
    pub found: Vec<FoundLink>,
    pub rechecked: Vec<ItemRef>,
}

impl MemoryOutside {
    pub fn deliver(&mut self, delivery: Delivery) -> String {
        self.deliveries.push(delivery);
        format!("message-{}", self.deliveries.len())
    }

    pub fn state(&self, connection: &str) -> ConnectionState {
        if self.tokens.contains_key(connection) {
            ConnectionState::Connected
        } else {
            ConnectionState::None
        }
    }

    pub fn token(&self, connection: &str) -> Checked<String> {
        let token = self.tokens.get(connection).cloned();
        token.ok_or_else(|| ServiceError::unavailable("nobody is signed in there"))
    }

    pub fn picture(&self, id: &str) -> Checked<Vec<u8>> {
        let picture = self.pictures.get(id).cloned();
        picture.ok_or_else(|| ServiceError::not_found("no such picture"))
    }

    /// Everything on one page.
    pub fn links(&self, query: &LinkQuery) -> LinkPage {
        let broken = |link: &&FoundLink| link.status.is_none_or(|status| status >= 400);
        let links = self
            .found
            .iter()
            .filter(|link| !query.broken || broken(link))
            .filter(|link| {
                query
                    .item
                    .as_ref()
                    .is_none_or(|item| link.items.contains(item))
            });
        LinkPage {
            links: links.cloned().collect(),
            next: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail() -> Mail {
        Mail::new("", "Hello").text("Hi")
    }

    fn to(address: &str) -> Recipient {
        Recipient::Address {
            address: address.into(),
        }
    }

    #[test]
    fn deliveries_are_checked() {
        let good = Delivery {
            reply_to: Some("ann@example.org".into()),
            cc: vec!["b@example.org".into()],
            attachments: vec![Attachment::Upload {
                id: "1".into(),
                name: "cv.pdf".into(),
            }],
            ..Delivery::new(to("a@example.org"), mail())
        };
        assert_eq!(good.check(), Ok(()));
        let role = Recipient::Role {
            name: "editor".into(),
        };
        assert_eq!(Delivery::new(role.clone(), mail()).check(), Ok(()));

        let with = |change: &dyn Fn(&mut Delivery)| {
            let mut delivery = good.clone();
            change(&mut delivery);
            delivery.check()
        };
        type Change<'a> = &'a dyn Fn(&mut Delivery);
        let bad: [(&str, Change<'_>); 11] = [
            ("two recipients", &|d| d.mail.to = "c@example.org".into()),
            ("a header", &|d| {
                d.reply_to = Some("a@example.org\r\nBcc: b@example.org".into())
            }),
            ("a list in one address", &|d| {
                d.recipient = to("a@example.org, b@example.org")
            }),
            ("copies to a role", &|d| {
                d.recipient = Recipient::Role {
                    name: "editor".into(),
                }
            }),
            ("copies to an account", &|d| {
                d.recipient = Recipient::Account { id: "7".into() }
            }),
            ("a role that is none", &|d| {
                d.cc.clear();
                d.recipient = Recipient::Role {
                    name: "Editor;".into(),
                };
            }),
            ("copies of many", &|d| {
                d.mail = d.mail.clone().bulk("stop");
            }),
            ("too many copies", &|d| {
                d.bcc = vec!["b@example.org".into(); MAX_COPIES + 1]
            }),
            ("a path", &|d| {
                d.attachments = vec![Attachment::Media {
                    id: "1".into(),
                    name: "../x".into(),
                }];
            }),
            ("a sender", &|d| d.sender = Some("somebody".into())),
            ("nothing", &|d| d.mail.body.clear()),
        ];
        for (what, change) in bad {
            assert!(with(change).is_err(), "{what}");
        }
    }

    #[test]
    fn pictures_begin_like_pictures() {
        for good in [
            &b"\x89PNG\r\n\x1a\n..."[..],
            b"\xff\xd8\xff\xe0",
            b"GIF89a",
            b"RIFF\0\0\0\0WEBPVP8 ",
        ] {
            assert!(is_picture(good));
        }
        for bad in [
            &b""[..],
            b"<svg xmlns=",
            b"<!doctype html>",
            b"RIFF\0\0\0\0WAVE",
            b"%PDF-1.7",
        ] {
            assert!(!is_picture(bad));
        }
    }
}
