//! What a plugin's form or action carries back to the site: a **ticket**, sealed by the site when
//! it draws the form and opened when the form arrives.
//!
//! A ticket is why a form of a plugin works for a visitor without a cookie and without scripts,
//! and why its answer is still held to what was drawn:
//!
//! * It names the plugin, the address it posts to and the account the page was drawn for. A
//!   request of someone signed in is accepted only with a ticket drawn for that account, which no
//!   other site can obtain: with the browser's own word that the request comes from this site
//!   ([`corlith_http::csrf::HandlerChecks`]) that is the protection against forged requests.
//! * It holds the form without its texts, so the conditions, limits, choices and hidden values are
//!   checked against what the plugin asked, not against what the browser says it asked.
//! * It says when the form was drawn: one sent back faster than a person could is refused, and so
//!   is one drawn too long ago.
//!
//! Tickets are made for each response, after every cache.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use corlith_auth::SealingKey;
use corlith_core::{Error, Identifier, Result};
use corlith_plugin::ui::{Form, FormField, Grid, Input, SelectOption};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::context::AppContext;

/// The field a form carries its ticket in. Neither this nor the two below can be the name of a
/// plugin's own field (those start with a letter and hold no `-`).
pub const TICKET_FIELD: &str = "_ticket";
/// The field nobody sees: whoever fills it in is a program.
pub const TRAP_FIELD: &str = "contact-website";
/// Set once the visitor confirmed an action that asks first.
pub const CONFIRMED_FIELD: &str = "_confirmed";
/// The page an action was asked for on, which its question leads back to.
pub const BACK_FIELD: &str = "_back";
/// How long a form may be filled in.
const LIFETIME_SECS: i64 = 48 * 60 * 60;
/// The least time between drawing a form and sending it.
pub const LEAST_SECS: i64 = 2;
/// Clocks of two servers may differ by this much.
const SKEW_SECS: i64 = 60;

const KEY_NAME: &str = "form_ticket_key";
const LABEL: &[u8] = b"corlith-plugin-form-v1";

/// What an action asks before it is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirm {
    pub text: String,
    pub label: String,
    #[serde(default)]
    pub danger: bool,
}

/// The content of a ticket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    plugin: String,
    /// The address below the plugin's mount, with its query.
    pub action: String,
    issued: i64,
    /// Which drawing it is: random, and the same however often it is sent. `None` in tickets of
    /// an earlier version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    /// Which form it is ([`form_key`]).
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Confirm>,
    /// What may be sent; none for an action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    /// A table to edit, instead of `form`: its cells may be sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<Grid>,
}

/// Why a ticket is not accepted.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// None, a forged one, or one for another form or account.
    Unknown,
    /// Drawn too long ago; what it held, to draw the form again with what was filled in.
    Expired(Box<Ticket>),
}

/// The site's key for tickets.
pub(super) async fn key(ctx: &AppContext) -> Result<SealingKey> {
    crate::governance::site_key(
        ctx,
        crate::plugin_secrets::KEY_NAMESPACE,
        KEY_NAME,
        SealingKey::from_hex,
        SealingKey::generate,
        SealingKey::to_hex,
    )
    .await
}

/// A name for a form, the same each time it is drawn: errors and earlier values find their way
/// back to it by this.
pub fn form_key(plugin: &Identifier, form: &Form) -> String {
    let mut hash = Sha256::new();
    hash.update(plugin.as_str());
    hash.update([0]);
    hash.update(&form.action);
    for field in &form.fields {
        hash.update([0]);
        hash.update(&field.name);
    }
    hex::encode(&hash.finalize()[..6])
}

/// [`form_key`] of a table to edit.
pub fn grid_key(plugin: &Identifier, grid: &Grid) -> String {
    let mut form = Form::new(grid.action.clone(), "");
    form.fields.clone_from(&grid.columns);
    form_key(plugin, &form)
}

/// `href` below `mount`, as a request for it says it: without the mount and a fragment.
pub(super) fn below<'a>(href: &'a str, mount: &str) -> &'a str {
    let href = href.split('#').next().unwrap_or_default();
    href.strip_prefix(mount).unwrap_or(href)
}

/// A name for one drawing. It says nothing, not even when it was made.
fn new_drawing() -> Option<String> {
    let mut bytes = [0_u8; 16];
    rand::fill(&mut bytes);
    Some(hex::encode(bytes))
}

fn stripped_options(options: &mut [SelectOption]) {
    for option in options {
        option.label.clear();
    }
}

/// Only what is checked when the form arrives.
fn stripped_fields(fields: &mut [FormField]) {
    for field in fields {
        field.label.clear();
        field.description.clear();
        field.placeholder.clear();
        field.layout = Default::default();
        field.marks.clear();
        field.links.clear();
        if field.readonly {
            // Its value is passed on, whatever the browser sends.
            continue;
        }
        match &mut field.input {
            Input::Text { value, .. }
            | Input::Textarea { value }
            | Input::Email { value }
            | Input::Url { value }
            | Input::Date { value, .. }
            | Input::Time { value }
            | Input::Datetime { value }
            | Input::Tel { value }
            | Input::Colour { value }
            | Input::Masked { value, .. } => value.clear(),
            Input::Select { options, value } | Input::Radio { options, value } => {
                stripped_options(options);
                *value = None;
            }
            Input::Checkboxes { options, values } => {
                stripped_options(options);
                values.clear();
            }
            Input::Repeat { fields, .. } => stripped_fields(fields),
            Input::Range { value, .. } => *value = None,
            // An account's value is kept: whoever may not list accounts may send it back.
            Input::Account { .. }
            | Input::Connection { .. }
            | Input::Number { .. }
            | Input::Checkbox { .. }
            | Input::Hidden { .. }
            | Input::File { .. }
            | Input::Rating { .. }
            | Input::Password {}
            | Input::Note {}
            | Input::Signature {}
            | Input::Item { .. } => {}
        }
    }
}

/// Who and what tickets are made for.
#[derive(Debug)]
pub(super) struct Issuer<'a> {
    pub key: &'a SealingKey,
    pub plugin: &'a Identifier,
    pub mount: &'a str,
    pub account: Option<String>,
    pub now: i64,
}

impl Issuer<'_> {
    fn seal(&self, ticket: &Ticket) -> Result<String> {
        let plain = serde_json::to_vec(ticket).map_err(Error::internal)?;
        let sealed = self
            .key
            .seal(LABEL, self.plugin.as_str().as_bytes(), &plain)?;
        Ok(URL_SAFE_NO_PAD.encode(sealed))
    }

    pub fn form(&self, form: &Form) -> Result<String> {
        let mut checked = form.clone();
        stripped_fields(&mut checked.fields);
        checked.submit_label.clear();
        checked.steps.clear();
        checked.totals.clear();
        checked.look = None;
        self.seal(&Ticket {
            plugin: self.plugin.to_string(),
            action: below(&form.action, self.mount).to_owned(),
            issued: self.now,
            drawn: new_drawing(),
            account: self.account.clone(),
            key: form_key(self.plugin, form),
            confirm: None,
            form: Some(checked),
            grid: None,
        })
    }

    /// A ticket for a table to edit.
    pub fn grid(&self, grid: &Grid) -> Result<String> {
        let mut checked = grid.clone();
        stripped_fields(&mut checked.columns);
        checked.submit_label.clear();
        for row in &mut checked.rows {
            row.label.clear();
            row.values.clear();
        }
        self.seal(&Ticket {
            plugin: self.plugin.to_string(),
            action: below(&grid.action, self.mount).to_owned(),
            issued: self.now,
            drawn: new_drawing(),
            account: self.account.clone(),
            key: grid_key(self.plugin, grid),
            confirm: None,
            form: None,
            grid: Some(checked),
        })
    }

    /// A ticket for an action, sent with the values `form` takes (none: nothing).
    pub fn action(
        &self,
        action: &str,
        confirm: Option<Confirm>,
        form: Option<Form>,
    ) -> Result<String> {
        self.seal(&Ticket {
            plugin: self.plugin.to_string(),
            action: below(action, self.mount).to_owned(),
            issued: self.now,
            drawn: new_drawing(),
            account: self.account.clone(),
            key: String::new(),
            confirm,
            form,
            grid: None,
        })
    }
}

/// Open `text`, sent to `action` (below the mount, with its query) of `plugin` by `account`.
pub(super) fn open(
    key: &SealingKey,
    text: &str,
    plugin: &Identifier,
    action: &str,
    account: Option<&str>,
    now: i64,
) -> std::result::Result<Ticket, Refusal> {
    let ticket: Ticket = URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .and_then(|sealed| key.open(LABEL, plugin.as_str().as_bytes(), &sealed))
        .and_then(|plain| serde_json::from_slice(&plain).ok())
        .ok_or(Refusal::Unknown)?;
    let same = |a: &str, b: &str| a.trim_end_matches('?') == b.trim_end_matches('?');
    if ticket.plugin != plugin.as_str() || !same(&ticket.action, action) {
        return Err(Refusal::Unknown);
    }
    // Someone signed in acts only through a page drawn for them. (A page drawn for an account
    // that has signed out since is sent as a visitor, who has no more than anyone.)
    if account.is_some() && ticket.account.as_deref() != account {
        return Err(Refusal::Unknown);
    }
    let age = now - ticket.issued;
    if !(-SKEW_SECS..=LIFETIME_SECS).contains(&age) {
        return Err(Refusal::Expired(Box::new(ticket)));
    }
    Ok(ticket)
}

impl Ticket {
    /// What names this form to its challenge: the same when it is drawn and when it comes back.
    pub fn name(&self) -> &str {
        if self.key.is_empty() {
            &self.action
        } else {
            &self.key
        }
    }

    /// One that holds `form` (tests).
    #[cfg(test)]
    pub fn holding(form: Form) -> Self {
        Self {
            form: Some(form),
            ..Self::default()
        }
    }

    /// Whether a form comes back at `now` sooner than a person could have filled it in.
    pub fn too_fast(&self, now: i64) -> bool {
        !self.key.is_empty()
            && !self.is_a_button()
            && (0..LEAST_SECS).contains(&(now - self.issued))
    }

    /// Whether the visitor can only press it: every field is hidden, so every value the plugin
    /// gets is the one this ticket holds.
    pub fn is_a_button(&self) -> bool {
        let hidden = |field: &FormField| matches!(field.input, Input::Hidden { .. });
        self.form
            .as_ref()
            .is_some_and(|form| form.fields.iter().all(hidden))
    }
}

#[cfg(test)]
mod tests {
    use corlith_plugin::ui::{Is, ShowIf};

    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn shop() -> Identifier {
        Identifier::new("shop").expect("id")
    }

    fn form() -> Form {
        let mut form = Form::new("/plugins/shop/order?from=home#top", "Send").field(
            "size",
            "Which size?",
            Input::Select {
                options: vec![SelectOption {
                    value: "s".into(),
                    label: "Small".into(),
                }],
                value: Some("s".into()),
            },
        );
        form.fields.push(FormField::new(
            "sku",
            "",
            Input::Hidden {
                value: "A-1".into(),
            },
        ));
        form
    }

    fn sealed(key: &SealingKey, account: Option<&str>) -> String {
        Issuer {
            key,
            plugin: &shop(),
            mount: "/plugins/shop/",
            account: account.map(str::to_owned),
            now: NOW,
        }
        .form(&form())
        .expect("sealed")
    }

    #[test]
    fn a_drawing_has_one_name_however_often_it_is_sent_and_no_other_has_it() {
        let key = SealingKey::generate();
        let plugin = shop();
        let issuer = Issuer {
            key: &key,
            plugin: &plugin,
            mount: "/plugins/shop/",
            account: None,
            now: NOW,
        };
        let drawn = |text: &str| {
            let action = "order?from=home";
            let opened = open(&key, text, &plugin, action, None, NOW + 5).expect("opens");
            opened.drawn.expect("named")
        };
        let (one, two) = (issuer.form(&form()), issuer.form(&form()));
        let (one, two) = (one.expect("sealed"), two.expect("sealed"));
        assert_eq!(drawn(&one), drawn(&one));
        assert_ne!(drawn(&one), drawn(&two));
        assert_eq!(drawn(&one).len(), 32);
    }

    #[test]
    fn a_ticket_opens_only_for_its_form_site_account_and_time() {
        let key = SealingKey::generate();
        let at = NOW + 30;
        let text = sealed(&key, None);
        let action = "order?from=home";
        let ticket = open(&key, &text, &shop(), action, None, at).expect("opens");
        assert!(!ticket.key.is_empty());
        let kept = ticket.form.expect("the form");
        assert_eq!(kept.fields[0].label, "", "no texts are carried");
        assert!(matches!(&kept.fields[1].input, Input::Hidden { value } if value == "A-1"));

        let refused = |text: &str, action: &str, account, now| {
            open(&key, text, &shop(), action, account, now).expect_err("refused")
        };
        assert_eq!(refused(&text, "refund", None, at), Refusal::Unknown);
        assert_eq!(refused("", action, None, at), Refusal::Unknown);
        assert_eq!(
            refused(&text[..text.len() - 2], action, None, at),
            Refusal::Unknown
        );
        let at_once = open(&key, &text, &shop(), action, None, NOW).expect("opens");
        assert!(at_once.too_fast(NOW) && !at_once.too_fast(at));
        for wrong in [NOW + LIFETIME_SECS + 1, NOW - 3_600] {
            let refusal = refused(&text, action, None, wrong);
            assert!(matches!(refusal, Refusal::Expired(_)), "{refusal:?}");
        }
        // Another key: another site.
        let other = SealingKey::generate();
        assert!(open(&other, &text, &shop(), action, None, at).is_err());
        let blog = Identifier::new("blog").expect("id");
        assert!(open(&key, &text, &blog, action, None, at).is_err());
    }

    #[test]
    fn only_a_form_with_nothing_to_fill_in_may_come_back_at_once() {
        let hidden = || Input::Hidden { value: "1".into() };
        let at_once = |change: &dyn Fn(&mut Form)| {
            let mut form = Form::new("vote", "Helpful").field("comment", "", hidden());
            change(&mut form);
            let ticket = Ticket {
                key: "k".into(),
                issued: NOW,
                ..Ticket::holding(form)
            };
            !ticket.too_fast(NOW)
        };
        assert!(at_once(&|_| {}));
        let grid = Grid {
            action: "save".into(),
            submit_label: "Save".into(),
            columns: Vec::new(),
            rows: Vec::new(),
            cards: false,
        };
        for input in [
            Input::Text {
                value: String::new(),
                max_length: None,
            },
            Input::Checkbox { checked: true },
            Input::File {
                accept: Vec::new(),
                max_bytes: 1,
                max_files: 1,
            },
            Input::Account { value: None },
        ] {
            let with = |change: &dyn Fn(&mut FormField)| {
                at_once(&|form: &mut Form| {
                    let mut field = FormField::new("more", "", input.clone());
                    change(&mut field);
                    form.fields.push(field);
                })
            };
            assert!(!with(&|_| {}), "{input:?}");
            assert!(!with(&|field| field.readonly = true), "{input:?}");
            assert!(
                !with(&|field| field.show_if = vec![ShowIf {
                    field: "comment".into(),
                    is: Is::Equal,
                    value: "2".into(),
                }]),
                "{input:?}"
            );
        }
        // A table to edit has cells to fill in.
        let grid = Ticket {
            key: "k".into(),
            issued: NOW,
            grid: Some(grid),
            ..Ticket::default()
        };
        assert!(grid.too_fast(NOW));
    }

    #[test]
    fn an_account_acts_only_through_its_own_pages() {
        let key = SealingKey::generate();
        let at = NOW + 30;
        let open = |text: &str, account| open(&key, text, &shop(), "order?from=home", account, at);
        let mine = sealed(&key, Some("ada"));
        assert!(open(&mine, Some("ada")).is_ok());
        assert_eq!(open(&mine, Some("eve")), Err(Refusal::Unknown));
        // What everyone can fetch is worth nothing against someone signed in.
        assert_eq!(
            open(&sealed(&key, None), Some("ada")),
            Err(Refusal::Unknown)
        );
        assert!(open(&mine, None).is_ok());
    }
}
