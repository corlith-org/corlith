//! Sliding-window rate limits shared by logins, registration requests and password-reset
//! requests: one table (`login_attempts`), one mechanism.
//!
//! # Atomicity
//!
//! A check-then-record sequence lets concurrent requests all pass the check before any of
//! them records. Instead every attempt is *recorded first* (a plain `INSERT`, committed on
//! its own) and *counted second*, including itself. Order the attempts by commit: the
//! `i`-th one counts at least `i` rows, so if it is admitted then `i <= limit`, hence at most
//! `limit` attempts are ever admitted per window. Concurrency can only over-count (an
//! attempt may see rows of later ones, which are then removed again), never under-count,
//! so the limit errs towards refusing. A refused attempt deletes its own row, so refusals
//! never extend a lockout. This needs nothing but `INSERT`, `SELECT count(*)` and `DELETE`
//! with bound values, each committed on its own, so it holds on every backend: Postgres and
//! MySQL/MariaDB at `READ COMMITTED` (a count sees every committed insert), and SQLite,
//! whose single writer commits the inserts one at a time. The window's cutoff is computed
//! in Rust and bound, never taken from the server's clock.

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::Result;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query, SelectStatement};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::{built, stamp};
use crate::schema::THROTTLE_KEY_MAX;

/// The `action` of failed logins.
pub(crate) const LOGIN: &str = "login";
/// The `action` of failed logins counted by the client's network (ninth review Z4).
pub(crate) const LOGIN_NETWORK: &str = "login_network";
/// The `action` of self-registration requests.
pub(crate) const REGISTRATION: &str = "registration";
/// The `action` of password-reset requests.
pub(crate) const PASSWORD_RESET: &str = "password_reset";
/// The `action` of requests to confirm the address an account has, by the account.
pub(crate) const OWN_ADDRESS: &str = "own_address";
/// The `action` of requests to change to an address, by the account and the address.
pub(crate) const ADDRESS: &str = "address";
/// The same requests, by the account: whatever addresses it asks for.
pub(crate) const ADDRESS_ASKER: &str = "address_asker";
/// The same requests, by the address: whichever accounts ask for it.
pub(crate) const ADDRESS_ASKED: &str = "address_asked";
/// The `action` of attempts to use a link that confirms an address, by the account.
pub(crate) const ADDRESS_LINK: &str = "address_link";
/// The `action` of token redemptions (confirming a sign-up, resetting a password).
pub(crate) const REDEMPTION: &str = "token_redemption";
/// The `action` of step-up re-authentication attempts.
pub(crate) const STEP_UP: &str = "step_up";
/// The `action` of second-step codes at sign-in (per account and client address): a budget
/// of its own, which a successful password or a password reset does not clear.
pub(crate) const TWO_STEP: &str = "two_step";
/// The `action` of second-step codes counted by the client's network.
pub(crate) const TWO_STEP_NETWORK: &str = "two_step_network";
/// The `action` of wrong second steps per account over a day (never cleared by a success:
/// the day's failures cap how many authenticator codes are checked, fifteenth review F8).
pub(crate) const TWO_STEP_DAY: &str = "two_step_day";
/// The `action` of wrong codes confirming a new authenticator, per account: past
/// [`crate::two_step::MAX_SETUP_FAILURES`] the setup is void (sixteenth review G11).
pub(crate) const TWO_STEP_SETUP: &str = "two_step_setup";

const TABLE: &str = "login_attempts";

/// One rate limit: at most `max_per_key` recorded attempts per key and `max_per_ip` per
/// client address within `window`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limit {
    pub action: &'static str,
    pub max_per_key: i64,
    pub max_per_ip: i64,
    pub window: Duration,
}

/// Outcome of [`admit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    /// The attempt is recorded under this id and may proceed.
    Admitted(Uuid),
    /// Over the limit; nothing was recorded. Retry after this long (at least a second).
    Throttled(Duration),
}

/// Which column an attempt is counted by.
#[derive(Debug, Clone, Copy)]
enum By {
    Key,
    Ip,
}

impl By {
    fn column(self) -> &'static str {
        match self {
            Self::Key => "identifier",
            Self::Ip => "ip",
        }
    }
}

/// The per-IP bucket of a client address. An IPv4 address is its own bucket (an
/// IPv4-mapped IPv6 address counts as the IPv4 address); an IPv6 address counts as its /64,
/// the smallest block a single site is normally given, so a client cannot dodge the limit
/// by rotating addresses inside its own network.
pub(crate) fn ip_bucket(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let network = u128::from(v6) & !u128::from(u64::MAX);
                format!("{}/64", Ipv6Addr::from(network))
            }
        },
    }
}

/// The network of a client address, as a throttling key: an IPv4 /24 or an IPv6 /48 (an
/// IPv4-mapped IPv6 address counts as the IPv4 address), the blocks one site or customer is
/// normally given whole.
pub(crate) fn network_bucket(ip: IpAddr) -> String {
    let v4 = |v4: std::net::Ipv4Addr| {
        let [a, b, c, _] = v4.octets();
        format!("net:{a}.{b}.{c}.0/24")
    };
    match ip {
        IpAddr::V4(address) => v4(address),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(address) => v4(address),
            None => {
                let network = u128::from(v6) & !((1_u128 << 80) - 1);
                format!("net:{}/48", Ipv6Addr::from(network))
            }
        },
    }
}

/// The stored form of a throttling key. Keys longer than the column (only typed login
/// identifiers that match no account can be) are replaced by their digest, so distinct
/// long inputs keep distinct buckets.
pub(crate) fn bucket(key: &str) -> String {
    if key.chars().count() <= THROTTLE_KEY_MAX {
        key.to_owned()
    } else {
        format!("sha256:{}", hex::encode(Sha256::digest(key.as_bytes())))
    }
}

/// Record an attempt for `key` (and `ip`, when known), then admit it only if the counts
/// including it are within the limit; otherwise remove it again.
pub(crate) async fn admit(
    db: &Db,
    limit: &Limit,
    key: &str,
    ip: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Admission> {
    let key = bucket(key);
    let id = Uuid::now_v7();
    db.execute(
        &Query::insert()
            .into_table(TABLE)
            .columns(["id", "action", "identifier", "ip", "attempted_at"])
            .values([
                id.into(),
                limit.action.into(),
                key.as_str().into(),
                ip.into(),
                stamp(now).into(),
            ])
            .map_err(built)?
            .to_owned(),
    )
    .await?;

    let since = cutoff(now, limit.window);
    let by_key = count(db, limit.action, By::Key, &key, since).await?;
    let by_ip = match ip {
        Some(ip) => count(db, limit.action, By::Ip, ip, since).await?,
        None => 0,
    };
    if by_key <= limit.max_per_key && by_ip <= limit.max_per_ip {
        return Ok(Admission::Admitted(id));
    }

    db.execute(
        &Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await?;
    let mut wait = Duration::ZERO;
    if by_key > limit.max_per_key {
        let times = timestamps(db, limit.action, By::Key, &key, since).await?;
        wait = wait.max(wait_until_below(
            &times,
            limit.max_per_key,
            limit.window,
            now,
        ));
    }
    if let Some(ip) = ip
        && by_ip > limit.max_per_ip
    {
        let times = timestamps(db, limit.action, By::Ip, ip, since).await?;
        wait = wait.max(wait_until_below(
            &times,
            limit.max_per_ip,
            limit.window,
            now,
        ));
    }
    Ok(Admission::Throttled(whole_seconds(wait)))
}

/// Admit one attempt under every one of `limits`, each with the key it counts by, or under none:
/// a refusal leaves nothing recorded. The keys alone are counted, never a client address.
pub(crate) async fn admit_under_all(
    db: &Db,
    limits: &[(Limit, String)],
    now: DateTime<Utc>,
) -> Result<Option<Duration>> {
    let mut admitted = Vec::with_capacity(limits.len());
    let mut refused = None;
    for (limit, key) in limits {
        match admit(db, limit, key, None, now).await? {
            Admission::Admitted(id) => admitted.push(id),
            Admission::Throttled(retry_after) => {
                refused = Some(retry_after);
                break;
            }
        }
    }
    if refused.is_some() {
        for id in admitted {
            forget(db, id).await?;
        }
    }
    for (limit, _) in limits {
        prune(db, limit, now).await?;
    }
    Ok(refused)
}

/// An attempt admitted by [`admit_client`]: recorded against its key (and client address) and
/// against the client's network. What happens to the records depends on the outcome
/// ([`ClientAttempt::succeeded`], [`ClientAttempt::failed`], [`ClientAttempt::forget`]).
#[derive(Debug)]
pub(crate) struct ClientAttempt {
    attempt: Uuid,
    network: Option<Uuid>,
}

/// Outcome of [`admit_client`].
#[derive(Debug)]
pub(crate) enum ClientAdmission {
    Admitted(ClientAttempt),
    Throttled(Duration),
}

/// Admit one credential check from `client_ip` for `key` under `limit` (per key and per
/// client address) and `network_limit` (per network of the client, ninth review Z4): the one
/// admission of password logins and of second-step codes. A refusal records nothing.
pub(crate) async fn admit_client(
    db: &Db,
    limit: &Limit,
    network_limit: &Limit,
    key: &str,
    client_ip: Option<IpAddr>,
    now: DateTime<Utc>,
) -> Result<ClientAdmission> {
    let ip = client_ip.map(ip_bucket);
    let attempt = match admit(db, limit, key, ip.as_deref(), now).await? {
        Admission::Admitted(attempt) => attempt,
        Admission::Throttled(retry_after) => {
            tracing::warn!(action = limit.action, key = %key, ip = ?ip, "attempt throttled");
            return Ok(ClientAdmission::Throttled(retry_after));
        }
    };
    let network = match client_ip.map(network_bucket) {
        Some(network) => match admit(db, network_limit, &network, None, now).await? {
            Admission::Admitted(id) => Some(id),
            Admission::Throttled(retry_after) => {
                forget(db, attempt).await?;
                tracing::warn!(action = network_limit.action, network = %network, "attempt throttled for the network");
                return Ok(ClientAdmission::Throttled(retry_after));
            }
        },
        None => None,
    };
    Ok(ClientAdmission::Admitted(ClientAttempt {
        attempt,
        network,
    }))
}

impl ClientAttempt {
    /// Nothing was checked (hashing was busy): the attempt counts against nobody.
    pub(crate) async fn forget(self, db: &Db) -> Result<()> {
        forget(db, self.attempt).await?;
        self.forget_network(db).await
    }

    /// The check succeeded: the key's failures of `action` are cleared and the network's
    /// record of this attempt is forgotten (a success is no failure).
    pub(crate) async fn succeeded(self, db: &Db, action: &str, key: &str) -> Result<()> {
        clear(db, action, key).await?;
        self.forget_network(db).await
    }

    /// The check failed: the records stay (they are the failure); old ones are pruned.
    pub(crate) async fn failed(
        self,
        db: &Db,
        limit: &Limit,
        network_limit: &Limit,
        now: DateTime<Utc>,
    ) -> Result<()> {
        prune(db, limit, now).await?;
        prune(db, network_limit, now).await
    }

    async fn forget_network(&self, db: &Db) -> Result<()> {
        match self.network {
            Some(id) => forget(db, id).await,
            None => Ok(()),
        }
    }
}

/// Forget the one attempt `id` recorded by [`admit`]: it was never checked (password hashing
/// was busy, eighth review Y7), so it counts against nobody's budget.
pub(crate) async fn forget(db: &Db, id: Uuid) -> Result<()> {
    db.execute(
        &Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Forget every attempt recorded for `key` (after a successful login or password reset).
pub(crate) async fn clear(db: &Db, action: &str, key: &str) -> Result<()> {
    db.execute(
        &Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("action").eq(action))
            .and_where(Expr::col("identifier").eq(bucket(key)))
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// Drop attempts that no longer count, keeping the table at roughly one window.
pub(crate) async fn prune(db: &Db, limit: &Limit, now: DateTime<Utc>) -> Result<()> {
    db.execute(
        &Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("action").eq(limit.action))
            .and_where(Expr::col("attempted_at").lte(stamp(cutoff(now, limit.window))))
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// Attempts for `value` in the window. The cutoff is computed in Rust and bound.
fn in_window(action: &str, by: By, value: &str, since: DateTime<Utc>) -> SelectStatement {
    Query::select()
        .from(TABLE)
        .and_where(Expr::col("action").eq(action))
        .and_where(Expr::col(by.column()).eq(value))
        .and_where(Expr::col("attempted_at").gt(stamp(since)))
        .to_owned()
}

/// How many attempts of `action` are recorded for `key` within `window` before `now`.
pub(crate) async fn recent(
    db: &Db,
    action: &str,
    key: &str,
    window: Duration,
    now: DateTime<Utc>,
) -> Result<i64> {
    count(db, action, By::Key, &bucket(key), cutoff(now, window)).await
}

async fn count(db: &Db, action: &str, by: By, value: &str, since: DateTime<Utc>) -> Result<i64> {
    let (count,): (i64,) = db
        .fetch_one(
            &in_window(action, by, value, since)
                .expr(Func::count(Expr::col("id")))
                .to_owned(),
        )
        .await?;
    Ok(count)
}

async fn timestamps(
    db: &Db,
    action: &str,
    by: By,
    value: &str,
    since: DateTime<Utc>,
) -> Result<Vec<DateTime<Utc>>> {
    let rows: Vec<(corlith_db::Timestamp,)> = db
        .fetch_all(
            &in_window(action, by, value, since)
                .column("attempted_at")
                .order_by("attempted_at", Order::Asc)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(|(at,)| at.as_datetime()).collect())
}

/// The start of the window ending at `now`. Windows too long to represent reach back to
/// the Unix epoch, which is earlier than any recorded attempt.
pub(crate) fn cutoff(now: DateTime<Utc>, window: Duration) -> DateTime<Utc> {
    TimeDelta::from_std(window)
        .ok()
        .and_then(|window| now.checked_sub_signed(window))
        .unwrap_or(DateTime::UNIX_EPOCH)
}

/// How long until fewer than `max` of the attempts at `times` (oldest first) remain inside
/// the window, i.e. until one more attempt would be admitted.
fn wait_until_below(
    times: &[DateTime<Utc>],
    max: i64,
    window: Duration,
    now: DateTime<Utc>,
) -> Duration {
    let max = usize::try_from(max).unwrap_or(0);
    if times.len() < max {
        return Duration::ZERO;
    }
    // The (len - max + 1)-th oldest attempt has to age out.
    let expiry = times.get(times.len() - max).and_then(|oldest_that_counts| {
        TimeDelta::from_std(window)
            .ok()
            .and_then(|window| oldest_that_counts.checked_add_signed(window))
    });
    match expiry {
        Some(expiry) => (expiry - now).to_std().unwrap_or(Duration::ZERO),
        None => window,
    }
}

/// Round up to whole seconds, at least one: callers report it as `Retry-After`.
fn whole_seconds(wait: Duration) -> Duration {
    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    Duration::from_secs(Ord::max(seconds, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::UNIX_EPOCH + TimeDelta::seconds(1_000_000 + seconds)
    }

    #[test]
    fn waits_for_enough_attempts_to_age_out() {
        let window = Duration::from_secs(100);
        let times = [at(0), at(10), at(20)];
        // Limit 3 with three recorded: the oldest must age out (at 100).
        assert_eq!(
            wait_until_below(&times, 3, window, at(30)),
            Duration::from_secs(70)
        );
        // Limit 2: two must age out; the second oldest leaves at 110.
        assert_eq!(
            wait_until_below(&times, 2, window, at(30)),
            Duration::from_secs(80)
        );
        // Already below the limit (rows removed concurrently): no wait.
        assert_eq!(wait_until_below(&times, 4, window, at(30)), Duration::ZERO);
        // A limit of zero never admits anything: report the whole window.
        assert_eq!(wait_until_below(&times, 0, window, at(30)), window);
        assert_eq!(wait_until_below(&[], 0, window, at(30)), window);
        // A clock that moved past the expiry never yields a negative wait.
        assert_eq!(wait_until_below(&times, 3, window, at(500)), Duration::ZERO);
        // An expiry beyond the representable range reports the whole window.
        assert_eq!(
            wait_until_below(&times, 3, Duration::MAX, at(30)),
            Duration::MAX
        );
    }

    #[test]
    fn rounds_waits_up_to_whole_seconds() {
        assert_eq!(whole_seconds(Duration::ZERO), Duration::from_secs(1));
        assert_eq!(
            whole_seconds(Duration::from_millis(1_001)),
            Duration::from_secs(2)
        );
        assert_eq!(
            whole_seconds(Duration::from_secs(5)),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn ipv6_clients_are_bucketed_by_their_64() {
        let ip = |text: &str| text.parse::<IpAddr>().expect("an address");
        assert_eq!(ip_bucket(ip("192.0.2.1")), "192.0.2.1");
        assert_eq!(ip_bucket(ip("::ffff:192.0.2.1")), "192.0.2.1");
        assert_eq!(
            ip_bucket(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")),
            "2001:db8:1:2::/64"
        );
        assert_eq!(
            ip_bucket(ip("2001:db8:1:2::1")),
            ip_bucket(ip("2001:db8:1:2:ffff:ffff:ffff:ffff"))
        );
        assert_ne!(
            ip_bucket(ip("2001:db8:1:2::1")),
            ip_bucket(ip("2001:db8:1:3::1"))
        );
        let widest = ip_bucket(ip("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"));
        assert!(widest.len() <= 45, "{widest}");
    }

    #[test]
    fn long_keys_are_stored_as_digests() {
        let short = "a".repeat(THROTTLE_KEY_MAX);
        assert_eq!(bucket(&short), short);
        let long = format!("{short}b");
        let stored = bucket(&long);
        assert!(
            stored.starts_with("sha256:") && stored.len() == 71,
            "{stored}"
        );
        assert_ne!(stored, bucket(&format!("{short}c")));
        assert_eq!(stored, bucket(&long));
    }

    #[test]
    fn cutoffs_saturate_at_the_epoch() {
        assert_eq!(cutoff(at(30), Duration::from_secs(30)), at(0));
        assert_eq!(cutoff(at(0), Duration::MAX), DateTime::UNIX_EPOCH);
        assert_eq!(
            cutoff(DateTime::<Utc>::MIN_UTC, Duration::from_secs(1)),
            DateTime::UNIX_EPOCH
        );
    }
}
