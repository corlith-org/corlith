//! Fixed-window counters in `mail_rate_counters`, shared by delivery (per recipient and per
//! class of mail) and by request admission (per client and per purpose), and the
//! [`ClientKey`] that admission counts by.
//!
//! A bucket is one row: the start of its current window and what was spent in it. Charging
//! locks each bucket's row (in a fixed order, so concurrent charges cannot deadlock) and
//! either charges every bucket or none, so the counts hold across instances on every
//! backend.

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Timestamp, Tx, insert_ignore};
use sha2::{Digest, Sha256};

pub(crate) const RATES: &str = "mail_rate_counters";

/// Who is asking, as far as admission is concerned: an IPv4 address, or the /64 network of
/// an IPv6 address (one host usually holds a whole /64, so counting single IPv6 addresses
/// would let it rotate past any limit). Built only from an address, never from text the
/// client sends. A client also belongs to a wider [`network`](Self::network) (an IPv4 /24, an
/// IPv6 /48: what one site or subscriber holds), which has a budget of its own, so many
/// clients of one network cannot add up to more than that.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ClientKey(String);

impl ClientKey {
    /// The key of `ip`: the address itself for IPv4 (also when written as an IPv4-mapped
    /// IPv6 address), its /64 network for IPv6.
    pub fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => Self(format!("4:{v4}")),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self(format!("4:{v4}")),
                None => {
                    let [a, b, c, d, ..] = v6.segments();
                    Self(format!("6:{a:x}:{b:x}:{c:x}:{d:x}::/64"))
                }
            },
        }
    }

    /// The wider network this client belongs to: the /24 of an IPv4 address, the /48 of an IPv6
    /// address. `None` for callers whose address is not known (they already share one key).
    pub fn network(&self) -> Option<Self> {
        let (kind, rest) = self.0.split_once(':')?;
        match kind {
            "4" => {
                let [a, b, c, _] = rest.parse::<std::net::Ipv4Addr>().ok()?.octets();
                Some(Self(format!("4:{a}.{b}.{c}.0/24")))
            }
            "6" => {
                let mut groups = rest.split(':');
                let (a, b, c) = (groups.next()?, groups.next()?, groups.next()?);
                Some(Self(format!("6:{a}:{b}:{c}::/48")))
            }
            _ => None,
        }
    }

    /// The prefix group of this client (ninth review Z2): the /16 of an IPv4 address, the /32
    /// of an IPv6 address (about one provider's allocation), wider than its
    /// [`network`](Self::network), so the many /48s one tunnel broker or provider hands out
    /// are one group. `None` for callers whose address is not known.
    pub fn prefix_group(&self) -> Option<Self> {
        let (kind, rest) = self.0.split_once(':')?;
        match kind {
            "4" => {
                let [a, b, _, _] = rest.parse::<std::net::Ipv4Addr>().ok()?.octets();
                Some(Self(format!("4:{a}.{b}.0.0/16")))
            }
            "6" => {
                let mut groups = rest.split(':');
                let (a, b) = (groups.next()?, groups.next()?);
                Some(Self(format!("6:{a}:{b}::/32")))
            }
            _ => None,
        }
    }

    /// The key of a signed-in account, where that is counted instead of where it asks from.
    #[cfg(feature = "auth")]
    pub(crate) fn of_account(id: uuid::Uuid) -> Self {
        Self(format!("account:{id}"))
    }

    /// Every caller whose address is not known shares this one key (and so one client's
    /// allowance): pass the peer address whenever there is one.
    pub fn unknown() -> Self {
        Self("unknown".to_owned())
    }

    /// The key as text (an address or network; never shown to other clients).
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A fixed-length digest, for bucket names.
    pub(crate) fn digest(&self) -> String {
        hex::encode(Sha256::digest(self.0.as_bytes()))
    }
}

impl From<IpAddr> for ClientKey {
    fn from(ip: IpAddr) -> Self {
        Self::from_ip(ip)
    }
}

impl From<Option<IpAddr>> for ClientKey {
    fn from(ip: Option<IpAddr>) -> Self {
        ip.map_or_else(Self::unknown, Self::from_ip)
    }
}

/// Shows the network kind only.
impl fmt::Debug for ClientKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = self.0.split(':').next().unwrap_or("unknown");
        write!(f, "ClientKey({kind})")
    }
}

/// One counter to charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bucket {
    pub name: String,
    pub limit: u32,
    pub window: Duration,
    pub cost: i64,
}

/// Start of the fixed window of `length` containing `now`.
pub(crate) fn window_start(now: DateTime<Utc>, length: Duration) -> DateTime<Utc> {
    let step = Ord::max(i64::try_from(length.as_micros()).unwrap_or(i64::MAX), 1);
    let start = now.timestamp_micros().div_euclid(step) * step;
    DateTime::from_timestamp_micros(start).unwrap_or(now)
}

/// A bucket that was full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blocked {
    /// The bucket's name.
    pub bucket: String,
    /// Until its window ends.
    pub wait: Duration,
}

/// [`charge_detailed`] without the name of the full bucket.
pub(crate) async fn charge(
    tx: &mut Tx,
    buckets: Vec<Bucket>,
    now: DateTime<Utc>,
) -> Result<Option<Duration>> {
    Ok(charge_detailed(tx, buckets, now)
        .await?
        .map(|blocked| blocked.wait))
}

/// Charge every bucket inside `tx`, or none: `Some(blocked)` (the first full bucket in name
/// order, and until its window ends) when any would go over its limit, and then nothing is
/// written by this call apart from creating missing bucket rows, which the caller rolls back
/// with `tx` (or charges other buckets in, as admission does when the class's ceiling is
/// reached).
pub(crate) async fn charge_detailed(
    tx: &mut Tx,
    mut buckets: Vec<Bucket>,
    now: DateTime<Utc>,
) -> Result<Option<Blocked>> {
    // A fixed order, so concurrent charges lock buckets without deadlocking.
    buckets.sort_by(|a, b| a.name.cmp(&b.name));
    buckets.dedup_by(|a, b| a.name == b.name);
    let mut counts = Vec::with_capacity(buckets.len());
    for bucket in &buckets {
        let start = Timestamp::saturating(window_start(now, bucket.window));
        tx.execute(
            &Query::insert()
                .into_table(RATES)
                .columns(["bucket", "window_start", "sent"])
                .values([bucket.name.as_str().into(), start.into(), 0_i64.into()])
                .map_err(Error::internal)?
                .on_conflict(insert_ignore(&["bucket"]))
                .to_owned(),
        )
        .await?;
        let (stored_start, spent): (Timestamp, i64) = tx
            .fetch_one(
                &Query::select()
                    .columns(["window_start", "sent"])
                    .from(RATES)
                    .and_where(Expr::col("bucket").eq(bucket.name.as_str()))
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        let spent = if stored_start == start { spent } else { 0 };
        if spent.saturating_add(bucket.cost) > i64::from(bucket.limit) {
            let end = start.as_datetime()
                + chrono::TimeDelta::from_std(bucket.window).unwrap_or_default();
            let wait = (end - now).to_std().unwrap_or(Duration::from_secs(1));
            return Ok(Some(Blocked {
                bucket: bucket.name.clone(),
                wait: wait.max(Duration::from_secs(1)),
            }));
        }
        counts.push((
            bucket.name.as_str(),
            start,
            spent.saturating_add(bucket.cost),
        ));
    }
    for (name, start, spent) in counts {
        tx.execute(
            &Query::update()
                .table(RATES)
                .values([
                    ("window_start", Expr::val(start)),
                    ("sent", Expr::val(spent)),
                ])
                .and_where(Expr::col("bucket").eq(name))
                .to_owned(),
        )
        .await?;
    }
    Ok(None)
}

/// Give back what [`charge`] took from `buckets` at `charged`, for what was counted did not
/// happen. A window that is over since is left as it is.
pub(crate) async fn refund(
    tx: &mut Tx,
    mut buckets: Vec<Bucket>,
    charged: DateTime<Utc>,
) -> Result<()> {
    // The order of `charge_detailed`.
    buckets.sort_by(|a, b| a.name.cmp(&b.name));
    buckets.dedup_by(|a, b| a.name == b.name);
    for bucket in buckets {
        let start = Timestamp::saturating(window_start(charged, bucket.window));
        tx.execute(
            &Query::update()
                .table(RATES)
                .value("sent", Expr::col("sent").sub(bucket.cost))
                .and_where(Expr::col("bucket").eq(bucket.name))
                .and_where(Expr::col("window_start").eq(start))
                // Always so today: what is given back was taken from this very window, once. It
                // stays so that no later mistake gives a window more than its limit.
                .and_where(Expr::col("sent").gte(bucket.cost))
                .to_owned(),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use chrono::TimeZone;

    use super::*;

    #[test]
    fn client_keys_group_ipv6_by_64_and_unmap_ipv4() {
        let a = ClientKey::from_ip(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 3, 4, 5, 6)));
        let b = ClientKey::from_ip(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 9, 9, 9, 9)));
        let c = ClientKey::from_ip(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 3, 3, 4, 5, 6)));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.as_str(), "6:2001:db8:1:2::/64");
        let v4 = Ipv4Addr::new(192, 0, 2, 1);
        assert_eq!(
            ClientKey::from_ip(IpAddr::V6(v4.to_ipv6_mapped())),
            ClientKey::from(IpAddr::V4(v4))
        );
        assert_ne!(
            ClientKey::from(IpAddr::V4(v4)),
            ClientKey::from_ip(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)))
        );
        assert_eq!(ClientKey::from(None), ClientKey::unknown());
        assert_eq!(format!("{a:?}"), "ClientKey(6)");
        assert_eq!(format!("{:?}", ClientKey::unknown()), "ClientKey(unknown)");
        assert_eq!(a.digest().len(), 64);
    }

    #[test]
    fn windows_start_on_their_boundary() {
        let at = Utc
            .with_ymd_and_hms(2026, 5, 4, 3, 2, 1)
            .single()
            .expect("valid");
        assert_eq!(
            window_start(at, Duration::from_secs(3600)),
            Utc.with_ymd_and_hms(2026, 5, 4, 3, 0, 0)
                .single()
                .expect("valid")
        );
        assert_eq!(window_start(at, Duration::ZERO), at);
    }
}
