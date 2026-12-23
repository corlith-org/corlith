//! Mail plugins send (`mail:send`, interface 0.3).
//!
//! A message goes through the site's own mailer, from the site's sender (`mail-deliver` may name
//! another the site confirmed, [`crate::plugin_outside::senders`]): queued durably,
//! dropped for suppressed addresses when it is delivered, held to the site's limits per
//! recipient. What is added here:
//!
//! * **The hourly quota** of each plugin (`plugins.quotas.mail_per_hour`), counted over the
//!   messages of the last sixty minutes under the plugin's row lock
//!   ([`crate::plugin_records::lock`]), so messages sent at once are counted one after another.
//!   A suppressed address counts like any other and is answered like any other: the plugin
//!   cannot tell.
//! * **Keys.** A message with the key of an earlier one of the plugin is not sent again: the
//!   answer is the earlier one's id. Keys are remembered for [`KEPT`].
//! * **The document** ([`corlith_plugin::services::MailBlock`]) becomes text and HTML here;
//!   everything in it is escaped, and an address on this site is made absolute.
//! * **Stopping bulk mail.** Each bulk message announces an address of the host with a random
//!   token (`List-Unsubscribe`, one click, RFC 8058; also a link at the end of the message).
//!   Only a `POST` there calls the plugin's route: programs that open every link of a message
//!   to check it must not unsubscribe its reader. The table holds the token's digest.

use std::sync::LazyLock;
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::TimeDelta;
use corlith_core::{Error, Identifier, Message, Result, Text, msg};
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_db::{Db, Timestamp, Tx};
use corlith_mail::{Email, MailTemplate, Mailbox, Rendered, Templates};
use corlith_plugin::services::{Mail, MailBlock, ServiceError};
use corlith_plugin::{PluginPrincipal, PluginRequest, ServiceResult};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::context::AppContext;
use crate::plugin_services::{PLUGIN_SERVICES_MODULE, transact};

/// How long a message's key and unsubscribe address are remembered.
const KEPT: TimeDelta = TimeDelta::days(400);
/// How long any other message is: the quota's window.
const HOUR: TimeDelta = TimeDelta::hours(1);
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// Where the host answers for the unsubscribe routes (`-` is no plugin's id).
pub(crate) const UNSUBSCRIBE: &str = "/plugins/-/unsubscribe/";

pub(crate) const MESSAGES: &str = "plugin_messages";

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// One row per message a plugin sent. Never whom it went to, nor what it says.
const MESSAGES_TABLE: Table = Table::new(MESSAGES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("plugin", text(64)),
        Column::new(
            "message_key",
            text(corlith_plugin::services::MAX_KEY_BYTES as u32),
        )
        .nullable(),
        // The digest of its unsubscribe token, and the plugin's route it calls.
        Column::new("token", text(64)).nullable(),
        Column::new("route", text(1024)).nullable(),
        Column::new("sent_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0002_messages",
    &[
        Step::CreateTable(MESSAGES_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_messages_sent_idx",
            MESSAGES,
            &["plugin", "sent_at"],
        )),
        Step::CreateIndex(Index::new(
            "plugin_messages_key_idx",
            MESSAGES,
            &["plugin", "message_key"],
        )),
        Step::CreateIndex(Index::new(
            "plugin_messages_token_idx",
            MESSAGES,
            &["token"],
        )),
    ],
);

/// Which queued message each row is, so what waits for a person can be found and erased.
pub(crate) const JOBS_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0006_message_jobs",
    &[Step::AddColumn {
        table: MESSAGES,
        column: Column::new("job_id", Type::Uuid).nullable(),
    }],
);

const TEMPLATE: &str = "plugin_message";

/// Every value is escaped in the HTML part ([`Templates`]).
static TEMPLATES: LazyLock<Result<Templates>> = LazyLock::new(|| {
    let templates = Templates::new();
    let source = MailTemplate::new(
        "{{ subject }}",
        "{% for block in blocks %}{% if block.type == 'image' %}{% if block.alt %}[{{ block.alt }}]\n\n{% endif %}\
         {% elif block.href %}{{ block.text }}: {{ block.href }}\n\n\
         {% else %}{{ block.text }}\n\n{% endif %}{% endfor %}\
         {% if stop %}-- \n{{ stop.text }}: {{ stop.href }}\n{% endif %}",
    )
    .html(
        "<!doctype html><html><body style=\"font-family:sans-serif;line-height:1.5\">\
         {% for block in blocks %}\
         {% if block.type == 'heading' %}<h2>{{ block.text }}</h2>\
         {% elif block.type == 'text' %}<p style=\"white-space:pre-line\">{{ block.text }}</p>\
         {% elif block.type == 'link' %}<p><a href=\"{{ block.href }}\">{{ block.text }}</a></p>\
         {% elif block.type == 'button' %}<p><a href=\"{{ block.href }}\" style=\"display:inline-block;\
         padding:10px 18px;background:#1f2937;color:#ffffff;text-decoration:none;border-radius:4px\">{{ block.text }}</a></p>\
         {% elif block.type == 'image' %}<p><img src=\"{{ block.src }}\" alt=\"{{ block.alt }}\" style=\"max-width:100%\"></p>\
         {% endif %}{% endfor %}\
         {% if stop %}<hr><p><small><a href=\"{{ stop.href }}\">{{ stop.text }}</a></small></p>{% endif %}\
         </body></html>",
    );
    templates.set(TEMPLATE, source)?;
    Ok(templates)
});

pub(crate) fn say(message: Message) -> String {
    Text::from(message).current()
}

/// `mail` as a message, with the address that stops it if it has one.
pub(crate) fn render(mail: &Mail, base: &str, stop: Option<&str>) -> Result<Rendered> {
    let base = base.trim_end_matches('/');
    // The broker let through paths of this site and `https://` addresses only.
    let absolute = |address: &str| {
        if address.starts_with('/') {
            format!("{base}{address}")
        } else {
            address.to_owned()
        }
    };
    let blocks: Vec<Value> = mail
        .body
        .iter()
        .map(|block| match block {
            MailBlock::Heading { text } => json!({"type": "heading", "text": text}),
            MailBlock::Text { text } => json!({"type": "text", "text": text}),
            MailBlock::Link { text, href } => {
                json!({"type": "link", "text": text, "href": absolute(href)})
            }
            MailBlock::Button { text, href } => {
                json!({"type": "button", "text": text, "href": absolute(href)})
            }
            MailBlock::Image { src, alt } => {
                json!({"type": "image", "src": absolute(src), "alt": alt})
            }
        })
        .map(|mut block| {
            // Absent values are errors in a template.
            if let Value::Object(fields) = &mut block {
                for name in ["href", "text", "alt"] {
                    fields.entry(name).or_insert_with(|| "".into());
                }
            }
            block
        })
        .collect();
    let stop = stop
        .map(|href| json!({ "text": say(msg!("kernel-plugin-mail-unsubscribe")), "href": href }));
    let templates = TEMPLATES
        .as_ref()
        .map_err(|error| Error::internal(error.to_string()))?;
    templates.render(
        TEMPLATE,
        &json!({ "subject": mail.subject, "blocks": blocks, "stop": stop }),
    )
}

pub(crate) fn token_digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// An unguessable token: 32 random bytes.
pub(crate) fn new_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What `mail-deliver` adds to a message ([`crate::plugin_outside::mail`]).
pub(crate) struct Extras {
    /// One message each.
    pub to: Vec<Mailbox>,
    /// Whom it is from: the site, or a sender an administrator added.
    pub from: Mailbox,
    pub reply_to: Option<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub bcc: Vec<Mailbox>,
    pub files: Vec<corlith_mail::Attachment>,
    /// Whether the plugin may be told that it failed.
    pub single: bool,
}

/// Queue `mail` for `plugin`; returns its id.
pub(crate) async fn send(
    ctx: &AppContext,
    plugin: &Identifier,
    mail: &Mail,
) -> ServiceResult<String> {
    let to = Mailbox::parse(&mail.to)?;
    queue(ctx, plugin, mail, vec![to], None).await
}

/// [`send`] to the readers of `extras`, each of whom gets a message of their own; it counts
/// once against the quota, and is noted for `mail.result`.
pub(crate) async fn send_with(
    ctx: &AppContext,
    plugin: &Identifier,
    mail: &Mail,
    mut extras: Extras,
) -> ServiceResult<String> {
    let to = std::mem::take(&mut extras.to);
    queue(ctx, plugin, mail, to, Some(extras)).await
}

async fn queue(
    ctx: &AppContext,
    plugin: &Identifier,
    mail: &Mail,
    readers: Vec<Mailbox>,
    extras: Option<Extras>,
) -> ServiceResult<String> {
    let base = ctx.settings.app.base_url.trim_end_matches('/').to_owned();
    let token = mail.unsubscribe.as_ref().map(|_| new_token());
    let stop = token
        .as_ref()
        .map(|token| format!("{base}{UNSUBSCRIBE}{token}"));
    let rendered = render(mail, &base, stop.as_deref())?;
    let config = ctx.mail.mailer().config();
    let reply_to = extras.as_ref().and_then(|extras| extras.reply_to.as_ref());
    let reply_to = reply_to.or(config.reply_to.as_ref());
    let from = extras.as_ref().map_or(&config.from, |extras| &extras.from);
    let mut emails = Vec::with_capacity(readers.len());
    for to in readers {
        let mut email = Email::builder(from.clone())
            .to(to)
            .subject(rendered.subject.clone())
            .text(rendered.text.clone());
        if let Some(html) = &rendered.html {
            email = email.html(html.clone());
        }
        if let Some(reply_to) = reply_to {
            email = email.reply_to(reply_to.clone());
        }
        if let Some(stop) = &stop {
            email = email.list_unsubscribe(stop.clone());
        }
        if let Some(extras) = &extras {
            for cc in &extras.cc {
                email = email.cc(cc.clone());
            }
            for bcc in &extras.bcc {
                email = email.bcc(bcc.clone());
            }
            for file in &extras.files {
                email = email.attach(file.clone());
            }
        }
        emails.push(email.build()?);
    }
    let id = Uuid::now_v7();
    let row = Row {
        id,
        plugin,
        key: mail.key.as_deref(),
        token: token.as_deref().map(token_digest),
        route: mail.unsubscribe.as_deref(),
    };
    let sent = transact(&ctx.db, || async {
        let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
        crate::plugin_records::lock(&mut tx, plugin).await?;
        if let Some(key) = &mail.key
            && let Some(earlier) = with_key(&mut tx, plugin, key).await?
        {
            return Ok(earlier);
        }
        let now = ctx.clock.now();
        let limit = ctx.settings.plugins.quotas.mail_per_hour;
        if sent_since(&mut tx, plugin, now - HOUR).await? >= limit {
            return Err(ServiceError::limit("the plugin's hourly mail quota is used up").into());
        }
        let mut queued = Vec::with_capacity(emails.len());
        for email in &emails {
            let job = ctx.mail.mailer().send_in(&mut tx, email.clone()).await?;
            queued.push(job.id);
        }
        // A message without a reader is remembered all the same: it counts.
        row.insert(&mut tx, queued.first().copied(), Timestamp::saturating(now))
            .await?;
        if let Some(extras) = &extras {
            let at = Timestamp::saturating(now);
            crate::plugin_outside::mail::note(&mut tx, plugin, id, &queued, extras.single, at)
                .await?;
        }
        tx.commit().await?;
        Ok(id)
    })
    .await?;
    ctx.jobs.jobs().wake();
    Ok(sent.to_string())
}

struct Row<'a> {
    id: Uuid,
    plugin: &'a Identifier,
    key: Option<&'a str>,
    token: Option<String>,
    route: Option<&'a str>,
}

impl Row<'_> {
    async fn insert(&self, tx: &mut Tx, job: Option<Uuid>, at: Timestamp) -> Result<()> {
        tx.execute(
            &Query::insert()
                .into_table(MESSAGES)
                .columns([
                    "id",
                    "plugin",
                    "message_key",
                    "token",
                    "route",
                    "sent_at",
                    "job_id",
                ])
                .values([
                    self.id.into(),
                    self.plugin.as_str().into(),
                    self.key.map(str::to_owned).into(),
                    self.token.clone().into(),
                    self.route.map(str::to_owned).into(),
                    at.into(),
                    job.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await
        .map(drop)
    }
}

async fn with_key(tx: &mut Tx, plugin: &Identifier, key: &str) -> Result<Option<Uuid>> {
    let row: Option<(Uuid,)> = tx
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(MESSAGES)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("message_key").eq(key))
                .limit(1)
                .to_owned(),
        )
        .await?;
    Ok(row.map(|(id,)| id))
}

async fn sent_since(
    tx: &mut Tx,
    plugin: &Identifier,
    since: chrono::DateTime<chrono::Utc>,
) -> Result<u64> {
    let (count,): (i64,) = tx
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from(MESSAGES)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("sent_at").gt(Timestamp::saturating(since)))
                .to_owned(),
        )
        .await?;
    Ok(u64::try_from(count).unwrap_or(0))
}

/// Rows whose queued message, the one `column` names, is not in the queue any more. While it is,
/// it has to be known whose it is ([`crate::plugin_personal`]).
pub(crate) fn left_the_queue(column: &'static str) -> Expr {
    Expr::col(column)
        .is_null()
        .or(Expr::col(column).not_in_subquery(Query::select().column("id").from("jobs").to_owned()))
}

/// Delete the messages nothing needs any more. How many went.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    let now = ctx.clock.now();
    let old = Query::delete()
        .from_table(MESSAGES)
        .and_where(Expr::col("sent_at").lt(Timestamp::saturating(now - KEPT)))
        .to_owned();
    let counted = Query::delete()
        .from_table(MESSAGES)
        .and_where(Expr::col("sent_at").lt(Timestamp::saturating(now - HOUR)))
        .and_where(Expr::col("message_key").is_null())
        .and_where(Expr::col("token").is_null())
        .and_where(left_the_queue("job_id"))
        .to_owned();
    Ok(ctx.db.execute(&old).await? + ctx.db.execute(&counted).await?)
}

/// Forget every message of `plugin`: its keys, and the addresses that called its routes.
pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    db.execute(
        &Query::delete()
            .from_table(MESSAGES)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .to_owned(),
    )
    .await
}

/// The unsubscribe addresses: outside the session and the CSRF check, since a mail program
/// calls them; the token is what allows it, and all it allows is this one call.
pub(crate) fn router(ctx: AppContext) -> Router {
    Router::new()
        .route(
            &format!("{UNSUBSCRIBE}{{token}}"),
            get(ask).post(unsubscribe),
        )
        .with_state(ctx)
}

/// The plugin and route `token` stands for.
async fn find(ctx: &AppContext, token: &str) -> Result<Option<(Identifier, String)>> {
    let row: Option<(String, String)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["plugin", "route"])
                .from(MESSAGES)
                .and_where(Expr::col("token").eq(token_digest(token)))
                .and_where(Expr::col("route").is_not_null())
                .to_owned(),
        )
        .await?;
    row.map(|(plugin, route)| Ok((Identifier::new(plugin)?, route)))
        .transpose()
}

/// A page that asks before it unsubscribes. It looks the same whatever the token is: opening
/// it says nothing about a message.
async fn ask() -> Response {
    page(
        StatusCode::OK,
        &say(msg!("kernel-plugin-mail-unsubscribe-question")),
        Some(&say(msg!("kernel-plugin-mail-unsubscribe"))),
    )
}

async fn unsubscribe(State(ctx): State<AppContext>, Path(token): Path<String>) -> Response {
    let done = async {
        let (plugin, route) = find(&ctx, &token)
            .await?
            .ok_or_else(|| Error::not_found("page"))?;
        let request = PluginRequest {
            method: "POST".to_owned(),
            path: route,
            headers: vec![(
                "content-type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            )],
            body: b"List-Unsubscribe=One-Click".to_vec(),
            principal: PluginPrincipal::default(),
            ..PluginRequest::default()
        };
        let answer = ctx.plugins.handle_public_request(&plugin, request).await?;
        if answer.status >= 400 {
            return Err(Error::plugin(format!(
                "`{plugin}` answered an unsubscription with {}",
                answer.status
            )));
        }
        Ok::<_, Error>(())
    };
    match done.await {
        Ok(()) => page(
            StatusCode::OK,
            &say(msg!("kernel-plugin-mail-unsubscribed")),
            None,
        ),
        Err(error) => {
            // The mail program or the reader may try again; the token stays good.
            let status = match error {
                Error::NotFound(_) => StatusCode::NOT_FOUND,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            tracing::warn!(%error, "an unsubscription failed");
            page(
                status,
                &say(msg!("kernel-plugin-mail-unsubscribe-failed")),
                None,
            )
        }
    }
}

/// A page of one sentence, and a button that posts to the page's own address. Both texts are
/// the catalogue's.
pub(crate) fn page(status: StatusCode, sentence: &str, button: Option<&str>) -> Response {
    let form = button.map_or_else(String::new, |button| {
        format!(
            "<form method=\"post\"><button type=\"submit\">{}</button></form>",
            escape(button)
        )
    });
    let sentence = escape(sentence);
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <meta name=\"robots\" content=\"noindex\"><title>{sentence}</title></head>\
         <body><main><p>{sentence}</p>{form}</main></body></html>"
    );
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_becomes_text_and_escaped_html() {
        let mail = Mail::new("a@example.com", "Sale {{ 1 + 1 }}")
            .heading("<b>Big</b> sale")
            .text("one\n<script>alert(1)</script> {{ blocks }}")
            .button("Shop \"now\"", "/shop?a=1&b=2");
        let mut mail = mail;
        mail.body.push(MailBlock::Link {
            text: "Elsewhere".into(),
            href: "https://example.org/x".into(),
        });
        mail.body.push(MailBlock::Image {
            src: "/media/a.png".into(),
            alt: "\"><img src=x>".into(),
        });
        let made =
            render(&mail, "https://site.test/", Some("https://site.test/stop")).expect("renders");
        assert_eq!(made.subject, "Sale {{ 1 + 1 }}");
        let html = made.html.expect("html");
        assert!(
            !html.contains("<script>") && !html.contains("<b>"),
            "{html}"
        );
        assert!(!html.contains("<img src=x>"), "{html}");
        assert!(html.contains("&lt;b&gt;Big"), "{html}");
        assert_eq!(html.matches("<a ").count(), 3, "{html}");
        for part in ["https://site.test/shop", "https://example.org/x"] {
            assert!(made.text.contains(part), "{}", made.text);
        }
        assert!(made.text.contains("https://site.test/stop"));
        let plain = render(&mail, "https://site.test", None).expect("renders");
        assert!(!plain.text.contains("stop"));
    }

    #[test]
    fn tokens_are_long_and_never_the_same() {
        let (one, two) = (new_token(), new_token());
        assert_eq!(one.len(), 43);
        assert_ne!(one, two);
        assert_eq!(token_digest(&one).len(), 64);
    }
}
