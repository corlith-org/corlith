//! Telling people from machines before a package sees a form (`challenge = true` on a route),
//! with nothing from any other site.
//!
//! A form's challenge is a question anyone can read, hear and answer with a keyboard — an
//! ordinary text field — and a piece of work a browser can do instead: whoever has scripts need
//! not answer. **Either** is enough. It does not replace what every form of a package has beside
//! it (a field nobody sees, the time it took, a limit of forms per minute), but makes each form a
//! machine sends cost it something, once per form.
//!
//! What is drawn ([`ask`]) carries a token sealed by the site: for one package, address and form,
//! for [`LIFETIME`], and good once, right or wrong. The answer is inside, where nobody can read
//! it.
//!
//! The work: find a text `n` of at most [`MAX_WORK_BYTES`] bytes for which the SHA-256 digest of
//! `<salt>:<n>` starts with `bits` zero bits.

use chrono::TimeDelta;
use corlith_core::{Error, Identifier, Message, Result, msg};
use corlith_i18n::Text;
use corlith_plugin::manifest::{Method, Route};
use corlith_plugin::{Manifest, PluginManager, PluginRequest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Keys, Submission, Visit, after, here, locked, spend, submissions};
use crate::context::AppContext;

/// The fields of a form this module reads. No package's own field can have such a name.
pub const TOKEN_FIELD: &str = "_challenge";
pub const ANSWER_FIELD: &str = "_answer";
pub const WORK_FIELD: &str = "_work";

/// How long a form may be filled in, as [`ask`] was called.
pub const LIFETIME: TimeDelta = TimeDelta::hours(48);
pub const MAX_WORK_BYTES: usize = 32;
const PURPOSE: &str = "corlith-plugin-challenge-v1";
/// About a tenth of a second of a browser's time; sixteen times that for a client that sends many
/// forms.
const BITS: u32 = 16;
const MORE_BITS: u32 = 20;
const MANY_AN_HOUR: u32 = 10;
/// Clocks of two servers may differ by this much.
const SKEW_SECS: i64 = 60;

/// What to draw with a form. `token` goes into a hidden field, `question` is the label of a text
/// field with `hint` as its description, and a script may put its result into a third.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Challenge {
    pub token: String,
    pub question: String,
    pub hint: String,
    pub work: Work,
    pub fields: Fields,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Work {
    pub salt: String,
    pub bits: u32,
}

/// The names of the three fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Fields {
    pub token: &'static str,
    pub answer: &'static str,
    pub work: &'static str,
}

#[derive(Debug, Serialize, Deserialize)]
struct Token {
    id: Uuid,
    /// The address and the form.
    path: String,
    form: String,
    issued: i64,
    /// Every way to write the answer.
    answers: Vec<String>,
    bits: u32,
}

/// `path` as a request for it says it: no query, no slash at the start.
fn plain(path: &str) -> &str {
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_start_matches('/')
}

fn route<'a>(manifest: &'a Manifest, path: &str) -> Option<&'a Route> {
    manifest.routes.iter().find(|route| {
        !route.audience.is_admin() && !route.webhook && route.matches(Method::Post, plain(path))
    })
}

/// Whether a form sent to `path` (below the mount) must meet a challenge.
pub fn wanted(manifest: &Manifest, path: &str) -> bool {
    route(manifest, path).is_some_and(|route| route.challenge)
}

fn said(message: Message) -> String {
    Text::from(message).current()
}

fn number(n: u32) -> String {
    said(msg!("kernel-plugin-challenge-number", n = n))
}

fn normal(answer: &str) -> String {
    answer
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The challenge of a form of `plugin` sent to `path` (below the mount), or `None` where the
/// route wants none. `form` is any text that names the form, the same in [`Submission::form`].
/// Made for one response, after every cache.
pub async fn ask(
    ctx: &AppContext,
    plugin: &Identifier,
    path: &str,
    form: &str,
) -> Result<Option<Challenge>> {
    let manifest = ctx.plugins.manager().running_manifest(plugin);
    if !manifest.is_some_and(|manifest| wanted(&manifest, path)) {
        return Ok(None);
    }
    let keys = Keys::of(ctx).await?;
    let visit = here();
    let client = keys.client(plugin, visit.client());
    let sent = submissions(ctx, plugin, &client, TimeDelta::hours(1)).await?;
    let bits = if sent >= MANY_AN_HOUR {
        MORE_BITS
    } else {
        BITS
    };
    let (a, b) = (rand::random_range(1..=9_u32), rand::random_range(1..=9_u32));
    let id = Uuid::new_v4();
    let token = Token {
        id,
        path: plain(path).to_owned(),
        form: form.to_owned(),
        issued: ctx.clock.now().timestamp(),
        answers: vec![(a + b).to_string(), normal(&number(a + b))],
        bits,
    };
    Ok(Some(Challenge {
        token: keys.seal(PURPOSE, plugin.as_str(), &token)?,
        question: said(msg!(
            "kernel-plugin-challenge-question",
            a = number(a),
            b = number(b)
        )),
        hint: said(msg!("kernel-plugin-challenge-hint")),
        work: Work {
            salt: id.simple().to_string(),
            bits,
        },
        fields: Fields {
            token: TOKEN_FIELD,
            answer: ANSWER_FIELD,
            work: WORK_FIELD,
        },
    }))
}

/// Whether `found` is the work asked for.
fn done(salt: &str, bits: u32, found: &str) -> bool {
    if found.is_empty() || found.len() > MAX_WORK_BYTES {
        return false;
    }
    let digest = Sha256::digest(format!("{salt}:{found}"));
    let mut zeros = 0;
    for byte in digest {
        zeros += byte.leading_zeros();
        if byte != 0 {
            break;
        }
    }
    zeros >= bits
}

/// See [`super::admit`].
pub(super) async fn check(
    ctx: &AppContext,
    plugin: &Identifier,
    visit: &Visit,
    sent: &Submission<'_>,
) -> Result<Option<Message>> {
    let value = |name: &str| {
        let mut values = sent.values.iter();
        values
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    };
    let again = || Ok(Some(msg!("kernel-plugin-challenge-again")));
    let now = ctx.clock.now().timestamp();
    let token = Keys::of(ctx)
        .await?
        .open::<Token>(PURPOSE, plugin.as_str(), value(TOKEN_FIELD))
        .filter(|token| token.path == plain(sent.path) && token.form == sent.form)
        .filter(|token| (-SKEW_SECS..LIFETIME.num_seconds()).contains(&(now - token.issued)));
    let Some(token) = token else {
        return again();
    };
    // Right or wrong, once: neither can answers be tried nor a right one be used again.
    let until = after(ctx, LIFETIME + TimeDelta::hours(1));
    if spend(ctx, &format!("challenge:{}", token.id), until)
        .await?
        .is_none()
    {
        return again();
    }
    let worked = done(
        &token.id.simple().to_string(),
        token.bits,
        value(WORK_FIELD),
    );
    if !worked && !token.answers.contains(&normal(value(ANSWER_FIELD))) {
        return Ok(Some(msg!("kernel-plugin-challenge-wrong")));
    }
    *locked(&visit.passed) = Some((plugin.clone(), token.path));
    Ok(None)
}

/// Refuse a request to a route that wants a challenge unless [`super::admit`] let this very
/// request through: whoever forgets to ask serves nothing, rather than everyone.
pub(crate) fn require(
    manager: &PluginManager,
    plugin: &Identifier,
    request: &PluginRequest,
) -> Result<()> {
    if request.method != Method::Post.as_str() {
        return Ok(());
    }
    let manifest = manager.running_manifest(plugin);
    if !manifest.is_some_and(|manifest| wanted(&manifest, &request.path)) {
        return Ok(());
    }
    let visit = here();
    let passed = locked(&visit.passed)
        .as_ref()
        .is_some_and(|(whose, path)| whose == plugin && path == plain(&request.path));
    if passed {
        Ok(())
    } else {
        Err(Error::access_denied("the form's challenge was not met"))
    }
}

/// The work of `challenge`, as a browser's script does it (tests).
#[cfg(any(test, feature = "testing"))]
pub fn work(challenge: &Challenge) -> String {
    let mut n = 0_u64;
    loop {
        let found = n.to_string();
        if done(&challenge.work.salt, challenge.work.bits, &found) {
            return found;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_counted_in_bits_and_kept_short() {
        assert!(done("s", 0, "0"));
        assert!(!done("s", 0, ""));
        assert!(!done("s", 0, &"0".repeat(MAX_WORK_BYTES + 1)));
        assert!(!done("s", 257, "0"));
        let found = (0..).map(|n: u32| n.to_string()).find(|n| done("s", 9, n));
        let digest = Sha256::digest(format!("s:{}", found.expect("some")));
        assert_eq!((digest[0], digest[1] >> 7), (0, 0));
    }

    #[test]
    fn an_answer_is_read_as_people_write_it() {
        assert_eq!(normal(" Seven. "), "seven");
        assert_eq!(normal("DIX-SEPT"), "dix-sept");
        assert_eq!(plain("/order?x=1#y"), "order");
    }
}
