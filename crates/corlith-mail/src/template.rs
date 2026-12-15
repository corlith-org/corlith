//! Named message templates: a subject, a text body and an optional HTML body, rendered with
//! [minijinja](https://docs.rs/minijinja).
//!
//! * Values are data, never template code: they are passed as the render context, and a
//!   value such as `{{ 7 * 7 }}` is printed as written.
//! * The HTML part auto-escapes every value; subject and text are plain text (a subject that
//!   would contain a line break is refused when the message is built).
//! * Undefined variables are errors (a typo in an override is caught at the first render),
//!   and rendering runs on a fuel budget so an override with a runaway loop stops.
//! * `include`, `import` and `extends` do not exist here (minijinja's `multi_template`
//!   feature is off), so a template cannot reach another template or a file.
//!
//! [`Templates::with_defaults`] holds the account templates the auth notifier uses
//! ([`ACCOUNT_TEMPLATES`]); a site replaces any of them with [`Templates::set`] (later, from
//! configuration).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

use corlith_core::{Error, Result};
use minijinja::{AutoEscape, Environment, UndefinedBehavior};
use serde::Serialize;

/// A template's three parts, as source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailTemplate {
    pub subject: String,
    pub text: String,
    pub html: Option<String>,
}

impl MailTemplate {
    pub fn new(subject: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            text: text.into(),
            html: None,
        }
    }

    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }
}

/// A rendered template.
#[derive(Clone, PartialEq, Eq)]
pub struct Rendered {
    pub subject: String,
    pub text: String,
    pub html: Option<String>,
}

/// Bodies may hold tokens: only sizes are shown.
impl fmt::Debug for Rendered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rendered")
            .field("subject_chars", &self.subject.chars().count())
            .field("text_bytes", &self.text.len())
            .field("html_bytes", &self.html.as_ref().map(String::len))
            .finish()
    }
}

/// Instructions one render may execute before it is stopped.
const FUEL: u64 = 50_000;

/// Template names of the account notices (see the `auth` feature's `MailNotifier`):
/// verification link, sign-up attempt for a registered address, password reset link,
/// password changed, the enrolment code of two-step sign-in, and a change of two-step
/// sign-in.
pub const ACCOUNT_TEMPLATES: [&str; 6] = [
    VERIFY_EMAIL,
    ALREADY_REGISTERED,
    PASSWORD_RESET,
    PASSWORD_CHANGED,
    TWO_STEP_ENROLMENT,
    TWO_STEP_CHANGED,
];
/// Variables: `site_name`, `link`, `expires_at`.
pub const VERIFY_EMAIL: &str = "account.verify_email";
/// Variables: `site_name`, `login_link`, `reset_link`.
pub const ALREADY_REGISTERED: &str = "account.already_registered";
/// Variables: `site_name`, `link`, `expires_at`.
pub const PASSWORD_RESET: &str = "account.password_reset";
/// Variables: `site_name`, `reset_link`.
pub const PASSWORD_CHANGED: &str = "account.password_changed";
/// Variables: `site_name`, `code`, `expires_at`.
pub const TWO_STEP_ENROLMENT: &str = "account.two_step_enrolment";
/// Variables: `site_name`, `change` (one sentence), `reset_link`.
pub const TWO_STEP_CHANGED: &str = "account.two_step_changed";

/// The registry of named templates. Cheap to clone; clones share templates.
#[derive(Clone)]
pub struct Templates {
    inner: Arc<RwLock<Inner>>,
}

struct Inner {
    env: Environment<'static>,
    names: BTreeMap<String, bool>,
}

impl fmt::Debug for Templates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Templates")
            .field("names", &self.names())
            .finish()
    }
}

fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_auto_escape_callback(|name| {
        if name.ends_with(".html") {
            AutoEscape::Html
        } else {
            AutoEscape::None
        }
    });
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_fuel(Some(FUEL));
    env
}

/// Template names: dot-separated lower-case `snake_case`.
fn check_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 128
        && name.split('.').all(|segment| {
            segment.starts_with(|c: char| c.is_ascii_lowercase())
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        });
    if valid {
        Ok(())
    } else {
        Err(Error::invalid(
            "template",
            format!("`{name}` must be dot-separated lower-case snake_case"),
        ))
    }
}

fn template_error(name: &str, error: &minijinja::Error) -> Error {
    Error::invalid("template", format!("`{name}`: {error}"))
}

impl Default for Templates {
    fn default() -> Self {
        Self::new()
    }
}

impl Templates {
    /// No templates.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(Inner {
                env: environment(),
                names: BTreeMap::new(),
            })),
        }
    }

    /// The built-in account templates.
    pub fn with_defaults() -> Self {
        let templates = Self::new();
        for (name, template) in defaults() {
            // The built-ins are tested to compile; a failure would be a bug caught by tests.
            if let Err(error) = templates.set(name, template) {
                tracing::error!(%error, "a built-in mail template does not compile");
            }
        }
        templates
    }

    /// Add or replace template `name`. All parts are compiled first; on any error nothing
    /// changes.
    pub fn set(&self, name: &str, template: MailTemplate) -> Result<()> {
        check_name(name)?;
        let parts = [
            (format!("{name}.subject"), Some(template.subject)),
            (format!("{name}.txt"), Some(template.text)),
            (format!("{name}.html"), template.html),
        ];
        let mut scratch = environment();
        for (part, source) in &parts {
            if let Some(source) = source {
                scratch
                    .add_template_owned(part.clone(), source.clone())
                    .map_err(|error| template_error(name, &error))?;
            }
        }
        let mut inner = self.inner.write().unwrap_or_else(PoisonError::into_inner);
        let has_html = parts[2].1.is_some();
        for (part, source) in parts {
            match source {
                Some(source) => inner
                    .env
                    .add_template_owned(part, source)
                    .map_err(|error| template_error(name, &error))?,
                None => {
                    inner.env.remove_template(&part);
                }
            }
        }
        inner.names.insert(name.to_owned(), has_html);
        Ok(())
    }

    /// Names of the registered templates, sorted.
    pub fn names(&self) -> Vec<String> {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .names
            .keys()
            .cloned()
            .collect()
    }

    /// Render template `name` with `context` (any serializable value; values are escaped in
    /// the HTML part).
    pub fn render(&self, name: &str, context: &impl Serialize) -> Result<Rendered> {
        let inner = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        let Some(has_html) = inner.names.get(name).copied() else {
            return Err(Error::not_found(format!("mail template `{name}`")));
        };
        let context = minijinja::Value::from(minijinja::value::Serde(context));
        let render = |part: &str| -> Result<String> {
            inner
                .env
                .get_template(&format!("{name}.{part}"))
                .and_then(|template| template.render(&context))
                .map_err(|error| template_error(name, &error))
        };
        Ok(Rendered {
            subject: render("subject")?.trim().to_owned(),
            text: render("txt")?,
            html: if has_html {
                Some(render("html")?)
            } else {
                None
            },
        })
    }
}

fn defaults() -> Vec<(&'static str, MailTemplate)> {
    vec![
        (
            VERIFY_EMAIL,
            MailTemplate::new(
                "Confirm your email address for {{ site_name }}",
                "Hello,\n\nPlease confirm this email address to finish signing up for \
                 {{ site_name }} (you choose your username and password there):\n\n\
                 {{ link }}\n\nThe link works once and expires at \
                 {{ expires_at }}. If you did not sign up, ignore this message; no account \
                 is created without confirmation.\n",
            )
            .html(
                "<p>Hello,</p>\n<p>Please confirm this email address to finish signing up \
                 for {{ site_name }} (you choose your username and password there):</p>\n\
                 <p><a href=\"{{ link }}\">Confirm my address</a></p>\n\
                 <p>The link works once and expires at {{ expires_at }}. If you did not sign \
                 up, ignore this message; no account is created without confirmation.</p>\n",
            ),
        ),
        (
            ALREADY_REGISTERED,
            MailTemplate::new(
                "Sign-up attempt on {{ site_name }}",
                "Hello,\n\nSomeone tried to sign up for {{ site_name }} with this email \
                 address, which already has an account.\n\nIf it was you, sign in here:\n\
                 {{ login_link }}\n\nForgot your password? Choose a new one here:\n\
                 {{ reset_link }}\n\nIf it was not you, you can ignore this message.\n",
            )
            .html(
                "<p>Hello,</p>\n<p>Someone tried to sign up for {{ site_name }} with this \
                 email address, which already has an account.</p>\n<p>If it was you, \
                 <a href=\"{{ login_link }}\">sign in</a>, or \
                 <a href=\"{{ reset_link }}\">choose a new password</a>.</p>\n<p>If it was \
                 not you, you can ignore this message.</p>\n",
            ),
        ),
        (
            PASSWORD_RESET,
            MailTemplate::new(
                "Reset your {{ site_name }} password",
                "Hello,\n\nA new password was requested for your {{ site_name }} account. \
                 Choose one here:\n\n{{ link }}\n\nThe link works once and expires at \
                 {{ expires_at }}. If you did not ask for this, ignore this message; your \
                 password stays the same.\n",
            )
            .html(
                "<p>Hello,</p>\n<p>A new password was requested for your {{ site_name }} \
                 account.</p>\n<p><a href=\"{{ link }}\">Choose a new password</a></p>\n\
                 <p>The link works once and expires at {{ expires_at }}. If you did not ask \
                 for this, ignore this message; your password stays the same.</p>\n",
            ),
        ),
        (
            PASSWORD_CHANGED,
            MailTemplate::new(
                "Your {{ site_name }} password was changed",
                "Hello,\n\nThe password of your {{ site_name }} account was just changed.\n\n\
                 If this was not you, reset your password now and review your account:\n\
                 {{ reset_link }}\n",
            )
            .html(
                "<p>Hello,</p>\n<p>The password of your {{ site_name }} account was just \
                 changed.</p>\n<p>If this was not you, \
                 <a href=\"{{ reset_link }}\">reset your password now</a> and review your \
                 account.</p>\n",
            ),
        ),
        (
            TWO_STEP_ENROLMENT,
            MailTemplate::new(
                "Your {{ site_name }} sign-in code",
                "Hello,\n\nYour password was just used to sign in to {{ site_name }}, and \
                 your account must set up two-step sign-in. To confirm it is you, enter this \
                 code on the sign-in page:\n\n{{ code }}\n\nIt works once and expires at \
                 {{ expires_at }}. If you did not just sign in, someone knows your password: \
                 do not share this code, and change your password.\n",
            )
            .html(
                "<p>Hello,</p>\n<p>Your password was just used to sign in to \
                 {{ site_name }}, and your account must set up two-step sign-in. To confirm it \
                 is you, enter this code on the sign-in page:</p>\n\
                 <p><strong>{{ code }}</strong></p>\n<p>It works once and expires at \
                 {{ expires_at }}. If you did not just sign in, someone knows your password: \
                 do not share this code, and change your password.</p>\n",
            ),
        ),
        (
            TWO_STEP_CHANGED,
            MailTemplate::new(
                "Two-step sign-in on {{ site_name }}",
                "Hello,\n\n{{ change }}\n\nIf this was not you, someone may know your \
                 password: reset it now and review your account:\n{{ reset_link }}\n",
            )
            .html(
                "<p>Hello,</p>\n<p>{{ change }}</p>\n<p>If this was not you, someone may \
                 know your password: <a href=\"{{ reset_link }}\">reset it now</a> and review \
                 your account.</p>\n",
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_are_data_and_escaped_in_html() {
        let templates = Templates::new();
        templates
            .set(
                "greeting",
                MailTemplate::new("Hi {{ name }}", "Hi {{ name }}!").html("<p>Hi {{ name }}</p>"),
            )
            .expect("compiles");
        let hostile = "{{ 7 * 7 }}<script>alert(1)</script>{% raw %}";
        let rendered = templates
            .render("greeting", &json!({ "name": hostile }))
            .expect("renders");
        assert_eq!(rendered.text, format!("Hi {hostile}!"));
        assert_eq!(rendered.subject, format!("Hi {hostile}"));
        let html = rendered.html.expect("html part");
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("{{ 7 * 7 }}"), "not evaluated: {html}");
        assert!(
            !format!(
                "{:?}",
                Rendered {
                    subject: "s".into(),
                    text: "secret".into(),
                    html: None
                }
            )
            .contains("secret")
        );
    }

    #[test]
    fn undefined_variables_bad_syntax_and_runaway_loops_fail() {
        let templates = Templates::new();
        templates
            .set("strict", MailTemplate::new("x", "{{ missing }}"))
            .expect("compiles");
        assert!(matches!(
            templates.render("strict", &json!({})),
            Err(Error::Validation(_))
        ));
        let broken = templates.set("broken", MailTemplate::new("{{ unclosed", "x"));
        assert!(broken.is_err());
        assert_eq!(templates.names(), ["strict"], "nothing added on error");
        templates
            .set(
                "spin",
                MailTemplate::new("x", "{% for a in range(100000) %}{% for b in range(100000) %}.{% endfor %}{% endfor %}"),
            )
            .expect("compiles");
        assert!(templates.render("spin", &json!({})).is_err(), "out of fuel");
        assert!(matches!(
            templates.render("nope", &json!({})),
            Err(Error::NotFound(_))
        ));
        assert!(
            templates
                .set("Bad Name", MailTemplate::new("x", "y"))
                .is_err()
        );
        // Includes are not even part of the template language here.
        assert!(
            templates
                .set(
                    "include.attempt",
                    MailTemplate::new("x", "{% include 'secrets.txt' %}")
                )
                .is_err()
        );
    }

    #[test]
    fn overrides_replace_parts_and_defaults_render() {
        let templates = Templates::with_defaults();
        assert_eq!(templates.names().len(), ACCOUNT_TEMPLATES.len());
        for name in ACCOUNT_TEMPLATES {
            let rendered = templates
                .render(
                    name,
                    &json!({
                        "site_name": "Example",
                        "link": "https://example.com/l?token=abc",
                        "expires_at": "2026-01-01 00:00 UTC",
                        "login_link": "https://example.com/login",
                        "reset_link": "https://example.com/reset",
                        "signup_link": "https://example.com/signup",
                        "username": "alice",
                        "code": "ABCD-EFGH-JKLM-NPQR",
                        "change": "An authenticator was set up.",
                    }),
                )
                .expect(name);
            assert!(rendered.subject.contains("Example"), "{name}");
            assert!(rendered.html.is_some(), "{name}");
        }
        templates
            .set(
                VERIFY_EMAIL,
                MailTemplate::new("Custom {{ site_name }}", "Go: {{ link }}"),
            )
            .expect("override");
        let custom = templates
            .render(VERIFY_EMAIL, &json!({ "site_name": "S", "link": "L" }))
            .expect("renders");
        assert_eq!(
            (custom.subject.as_str(), custom.text.as_str()),
            ("Custom S", "Go: L")
        );
        assert_eq!(custom.html, None, "the override has no HTML part");
        assert!(format!("{templates:?}").contains(VERIFY_EMAIL));
        assert_eq!(Templates::default().names().len(), 0);
    }
}
