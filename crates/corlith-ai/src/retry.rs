//! The one retry and failure-classification mechanism shared by every HTTP model provider.
//!
//! * [`RetryPolicy`] — bounded exponential backoff with jitter; a server's `retry-after`
//!   (seconds, an HTTP date, or `retry-after-ms`) takes precedence, capped at
//!   [`RetryPolicy::max_backoff`].
//! * [`Retrier`] — the loop state each provider drives (`should_retry` sleeps when another
//!   attempt is worthwhile).
//! * [`http_client`] — the one HTTP client, which follows no redirect.
//! * [`Failure`], [`status_failure`], [`transport_failure`] — how a failed attempt becomes a
//!   framework [`Error`], in one place, without ever echoing the API key.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use corlith_core::{Error, Result};
use reqwest::header::HeaderMap;

use crate::provider::{Completion, StopReason};

/// Longest API error message carried into an [`Error`]; the rest is dropped.
pub(crate) const MAX_ERROR_MESSAGE_CHARS: usize = 300;

/// The HTTP client of every provider. It follows no redirect: a 307 or 308 sends the body again,
/// so a prompt — and an `x-api-key` header, which is not dropped on the way to another host —
/// would go where neither the settings nor the data policy said (seventy-second review BM1).
pub(crate) fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| Error::internal(format!("cannot build HTTP client: {error}")))
}

/// Bounded exponential backoff for retryable failures (429, 408, 409, 5xx, 529, timeouts and
/// connection errors). A `retry-after` header from the server takes precedence, capped at
/// `max_backoff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after the first attempt; `0` disables retrying.
    pub max_retries: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            initial_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(30),
        }
    }
}

impl RetryPolicy {
    /// Delay before retry number `retry` (0-based).
    pub(crate) fn delay(&self, retry: u32, retry_after: Option<Duration>) -> Duration {
        if let Some(retry_after) = retry_after {
            return retry_after.min(self.max_backoff);
        }
        let exponential = self
            .initial_backoff
            .saturating_mul(2u32.saturating_pow(retry))
            .min(self.max_backoff);
        // Jitter in [75%, 100%] so concurrent clients do not retry in lockstep.
        exponential.mul_f64(1.0 - jitter() * 0.25)
    }
}

/// A uniformly distributed value in `[0, 1)`, drawn from the OS-seeded UUID generator to
/// avoid an extra dependency.
fn jitter() -> f64 {
    let bits = uuid::Uuid::new_v4().as_u128() >> 75; // 53 random bits
    bits as f64 / (1u64 << 53) as f64
}

/// A failed attempt and whether it is worth repeating.
#[derive(Debug)]
pub(crate) struct Failure {
    pub error: Error,
    pub retryable: bool,
    pub retry_after: Option<Duration>,
}

impl Failure {
    /// A failure that must not be retried.
    pub(crate) fn fatal(error: Error) -> Self {
        Self {
            error,
            retryable: false,
            retry_after: None,
        }
    }
}

/// Retry bookkeeping for one logical request.
#[derive(Debug)]
pub(crate) struct Retrier {
    policy: RetryPolicy,
    retries: u32,
}

impl Retrier {
    pub(crate) fn new(policy: RetryPolicy) -> Self {
        Self { policy, retries: 0 }
    }

    /// Whether `failure` should be retried; sleeps for the backoff first when it should.
    pub(crate) async fn should_retry(&mut self, failure: &Failure) -> bool {
        if !failure.retryable || self.retries >= self.policy.max_retries {
            return false;
        }
        let delay = self.policy.delay(self.retries, failure.retry_after);
        self.retries += 1;
        tracing::warn!(
            retry = self.retries,
            delay_ms = delay.as_millis() as u64,
            error = %failure.error,
            "model API call failed; retrying"
        );
        tokio::time::sleep(delay).await;
        true
    }
}

/// Shorten an API-supplied message and strip anything that could be the key.
pub(crate) fn sanitize(message: &str, api_key: &str) -> String {
    // Control characters first: taken out afterwards, they could put a key together again.
    let mut cleaned: String = message.chars().filter(|c| !c.is_control()).collect();
    if !api_key.is_empty() {
        cleaned = cleaned.replace(api_key, "[redacted]");
    }
    let mut short: String = cleaned.chars().take(MAX_ERROR_MESSAGE_CHARS).collect();
    if cleaned.chars().count() > MAX_ERROR_MESSAGE_CHARS {
        short.push('…');
    }
    short
}

/// How long the server asked us to wait: `retry-after-ms`, else `retry-after` as seconds or
/// as an HTTP date (relative to `now`; a date in the past means "now").
pub(crate) fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let header = |name: &str| headers.get(name)?.to_str().ok().map(str::trim);
    if let Some(ms) = header("retry-after-ms").and_then(|v| v.parse::<f64>().ok())
        && ms.is_finite()
        && ms >= 0.0
    {
        return Some(Duration::from_secs_f64(ms / 1000.0));
    }
    let value = header("retry-after")?;
    if let Ok(seconds) = value.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds));
    }
    let at = UNIX_EPOCH + Duration::from_secs(parse_http_date(value)?);
    Some(at.duration_since(now).unwrap_or(Duration::ZERO))
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Seconds since the Unix epoch of an HTTP date in any of the three formats recipients must
/// accept (RFC 9110 §5.6.7): IMF-fixdate, obsolete RFC 850 and ANSI C `asctime`.
pub(crate) fn parse_http_date(value: &str) -> Option<u64> {
    let (day, month, year, time) = match value.split_once(',') {
        Some((_, rest)) => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            match parts.as_slice() {
                // IMF-fixdate: `Sun, 06 Nov 1994 08:49:37 GMT`
                [day, month, year, time, "GMT"] => (*day, *month, year.parse().ok()?, *time),
                // RFC 850: `Sunday, 06-Nov-94 08:49:37 GMT`
                [date, time, "GMT"] => {
                    let mut fields = date.split('-');
                    let (day, month, year) = (fields.next()?, fields.next()?, fields.next()?);
                    if fields.next().is_some() || year.len() != 2 {
                        return None;
                    }
                    let year: u64 = year.parse().ok()?;
                    (
                        day,
                        month,
                        if year < 70 { 2000 + year } else { 1900 + year },
                        *time,
                    )
                }
                _ => return None,
            }
        }
        // asctime: `Sun Nov  6 08:49:37 1994`
        None => match value.split_whitespace().collect::<Vec<_>>().as_slice() {
            [_, month, day, time, year] => (*day, *month, year.parse().ok()?, *time),
            _ => return None,
        },
    };
    let day: u64 = day.parse().ok()?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(month))? as u64 + 1;
    let mut clock = time.split(':').map(|part| {
        (part.len() == 2)
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    if clock.next().is_some()
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
        || !(1970..=9999).contains(&year)
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Days from 1970-01-01 to a proleptic Gregorian date (year ≥ 1970).
fn days_from_civil(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12; // March = 0
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Whether a status is worth retrying, honouring an `x-should-retry` override.
fn retryable(status: u16, headers: &HeaderMap) -> bool {
    match headers
        .get("x-should-retry")
        .and_then(|value| value.to_str().ok())
    {
        Some("true") => true,
        Some("false") => false,
        _ => matches!(status, 408 | 409 | 429) || status >= 500,
    }
}

/// Map a non-2xx response to a framework error. The only place HTTP statuses are
/// interpreted. `detail` is an already sanitized `"<kind>[, request id <id>]"` and `message`
/// the sanitized API message; `section` is where the provider's settings are (`ai`).
pub(crate) fn status_failure(
    section: &str,
    status: u16,
    headers: &HeaderMap,
    detail: &str,
    message: &str,
) -> Failure {
    if (300..400).contains(&status) {
        // What the answer says, and where it points, is not repeated: it is a stranger's text and
        // may hold what the request carried.
        return Failure::fatal(Error::config(format!(
            "the model API answered with a redirect (HTTP {status}), which is never followed; set {section}.base_url to the address the model is served at"
        )));
    }
    let error = match status {
        401..=403 => Error::config(format!(
            "the model API rejected the configured credentials or account (HTTP {status} {detail}); check {section}.api_key: {message}"
        )),
        404 => Error::config(format!(
            "the model is unknown or not available to this account (HTTP {status} {detail}); check {section}.model and {section}.base_url: {message}"
        )),
        413 => Error::invalid(
            "brief",
            "the request is too large for the model API; shorten the brief or the existing plugin source",
        ),
        _ => Error::internal(format!(
            "the model API returned HTTP {status} {detail}: {message}"
        )),
    };
    Failure {
        error,
        retryable: retryable(status, headers),
        retry_after: retry_after(headers, SystemTime::now()),
    }
}

/// Map a network-level failure. URLs are stripped; they hold no secret but are noise.
pub(crate) fn transport_failure(error: &reqwest::Error, timeout: Duration) -> Failure {
    let error = if error.is_timeout() {
        Error::internal(format!(
            "the model API did not answer within {} s",
            timeout.as_secs_f64()
        ))
    } else if error.is_connect() {
        Error::internal("could not connect to the model API")
    } else {
        Error::internal("the model API request failed")
    };
    Failure {
        error,
        retryable: true,
        retry_after: None,
    }
}

/// A non-success body read into memory, capped so a hostile or broken server cannot make
/// us buffer without bound.
pub(crate) async fn read_capped(
    mut response: reqwest::Response,
    limit: usize,
    timeout: Duration,
) -> std::result::Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| transport_failure(&error, timeout))?
    {
        if body.len() + chunk.len() > limit {
            return Err(Failure::fatal(Error::internal(format!(
                "the model API response exceeded the limit of {limit} bytes"
            ))));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The `Result` form used at the provider boundary.
pub(crate) fn finish<T>(result: std::result::Result<T, Failure>) -> Result<T> {
    result.map_err(|failure| failure.error)
}

/// `completion`, if its turn ended well ([`Completion::into_finished`]). Why it did not is told in
/// the server's words, without the key.
pub(crate) fn finished(mut completion: Completion, api_key: &str) -> Result<Completion> {
    match &mut completion.stop_reason {
        StopReason::Refusal {
            category: Some(words),
        }
        | StopReason::Other(words) => *words = sanitize(words, api_key),
        _ => {}
    }
    completion.into_finished()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    /// What a server says of a failure is told without the key, also when it hides the key behind
    /// characters nobody sees, or gives it as the reason for ending the turn.
    #[test]
    fn a_server_that_repeats_the_key_does_not_get_it_into_an_error() {
        assert_eq!(
            sanitize("a sk-se\u{0}cret b", "sk-secret"),
            "a [redacted] b"
        );
        for stop_reason in [
            StopReason::Other("sk-secret".into()),
            StopReason::Refusal {
                category: Some("refusal: sk-secret".into()),
            },
        ] {
            let completion = Completion {
                content: vec![],
                stop_reason,
                usage: crate::Usage::default(),
                model: "m".into(),
            };
            let error = finished(completion, "sk-secret").expect_err("not finished");
            let error = error.to_string();
            assert!(!error.contains("sk-secret"), "{error}");
            assert!(error.contains("[redacted]"), "{error}");
        }
    }

    #[test]
    fn retry_delays_are_bounded() {
        let policy = RetryPolicy {
            max_retries: 5,
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_millis(1000),
        };
        for retry in 0..40 {
            let delay = policy.delay(retry, None);
            assert!(delay <= Duration::from_millis(1000), "{delay:?}");
            assert!(delay >= Duration::from_millis(75), "{delay:?}");
        }
        assert_eq!(
            policy.delay(0, Some(Duration::from_secs(60))),
            Duration::from_millis(1000)
        );
        assert_eq!(
            policy.delay(3, Some(Duration::from_millis(5))),
            Duration::from_millis(5)
        );
        for _ in 0..100 {
            let value = jitter();
            assert!((0.0..1.0).contains(&value));
        }
    }

    #[tokio::test]
    async fn retrier_respects_budget_and_retryability() {
        let mut retrier = Retrier::new(RetryPolicy {
            max_retries: 1,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(1),
        });
        assert!(
            !retrier
                .should_retry(&Failure::fatal(Error::internal("x")))
                .await
        );
        let retryable = Failure {
            error: Error::internal("x"),
            retryable: true,
            retry_after: None,
        };
        assert!(retrier.should_retry(&retryable).await);
        assert!(!retrier.should_retry(&retryable).await, "budget spent");
    }

    #[test]
    fn error_messages_are_sanitized() {
        let long = "x".repeat(1000);
        let short = sanitize(&long, "key");
        assert_eq!(short.chars().count(), MAX_ERROR_MESSAGE_CHARS + 1);
        assert_eq!(sanitize("a key\nb", "key"), "a [redacted]b");
        assert_eq!(sanitize("plain", ""), "plain");
    }

    #[test]
    fn http_dates_in_all_three_formats() {
        let expected = 784_111_777; // 1994-11-06T08:49:37Z
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(expected)
        );
        assert_eq!(
            parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"),
            Some(expected)
        );
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), Some(expected));
        assert_eq!(
            parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(1_445_412_480)
        );
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_http_date("Tue, 29 Feb 2028 12:00:00 GMT"),
            Some(1_835_438_400)
        );
        assert_eq!(
            parse_http_date("Monday, 01-Jan-01 00:00:00 GMT"),
            Some(978_307_200)
        );
        for bad in [
            "",
            "soon",
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Sun, 06 Foo 1994 08:49:37 GMT",
            "Sun, 32 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:60:00 GMT",
            "Sun, 06 Nov 1994 8:49:37 GMT",
            "Sun, 06 Nov 1994 08:49 GMT",
            "Sun, 06 Nov 1994 08:49:37:00 GMT",
            "Sun, 06 Nov 1969 08:49:37 GMT",
            "Sunday, 06-Nov-1994 08:49:37 GMT",
            "Sunday, 06-Nov-94-1 08:49:37 GMT",
            "Sunday, 06-Nov 08:49:37 GMT",
            "Sun Nov 6 08:49:37",
        ] {
            assert_eq!(parse_http_date(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn retry_after_forms() {
        let now = UNIX_EPOCH + Duration::from_secs(1_445_412_470);
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after(&headers, now), None);
        headers.insert("retry-after", HeaderValue::from_static("1.5"));
        assert_eq!(
            retry_after(&headers, now),
            Some(Duration::from_millis(1500))
        );
        headers.insert("retry-after", HeaderValue::from_static("-1"));
        assert_eq!(retry_after(&headers, now), None);
        headers.insert(
            "retry-after",
            HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        assert_eq!(retry_after(&headers, now), Some(Duration::from_secs(10)));
        let later = now + Duration::from_secs(60);
        assert_eq!(retry_after(&headers, later), Some(Duration::ZERO), "past");
        headers.insert("retry-after", HeaderValue::from_static("garbage"));
        assert_eq!(retry_after(&headers, now), None);
        headers.insert("retry-after-ms", HeaderValue::from_static("250"));
        assert_eq!(retry_after(&headers, now), Some(Duration::from_millis(250)));
        headers.insert("retry-after-ms", HeaderValue::from_static("NaN"));
        assert_eq!(
            retry_after(&headers, now),
            None,
            "falls back to retry-after"
        );
    }

    #[test]
    fn status_mapping_and_retry_classification() {
        let headers = HeaderMap::new();
        let cases: [(u16, &str, bool); 10] = [
            (400, "internal", false),
            (401, "config", false),
            (403, "config", false),
            (404, "config", false),
            (408, "internal", true),
            (409, "internal", true),
            (413, "validation", false),
            (429, "internal", true),
            (500, "internal", true),
            (529, "internal", true),
        ];
        for (status, code, retryable) in cases {
            let failure = status_failure("ai", status, &headers, "kind", "msg");
            assert_eq!(failure.error.code(), code, "{status}");
            assert_eq!(failure.retryable, retryable, "{status}");
        }
        let mut overrides = HeaderMap::new();
        overrides.insert("x-should-retry", HeaderValue::from_static("false"));
        assert!(!status_failure("ai", 529, &overrides, "k", "m").retryable);
        overrides.insert("x-should-retry", HeaderValue::from_static("true"));
        assert!(status_failure("ai", 400, &overrides, "k", "m").retryable);
        // Never repeated, whatever the server says.
        let redirect = status_failure("ai", 307, &overrides, "k", "the message");
        assert!(!redirect.retryable && redirect.error.code() == "config");
        assert!(!redirect.error.to_string().contains("the message"));
        assert!(finish::<()>(Err(Failure::fatal(Error::internal("x")))).is_err());
    }
}
