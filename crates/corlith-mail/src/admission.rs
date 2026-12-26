//! Admission of mail requested on a client's behalf, before anything is enqueued.
//!
//! Every request a client can trigger (a password reset, a sign-up, a module's notice sent
//! with [`Mailer::send_for`](crate::Mailer::send_for)) is charged, in the transaction that
//! enqueues it, to fixed-window buckets of its [`MailClass`]:
//!
//! * the client's own ([`ClientKey`]: its IPv4 address or IPv6 /64), at most
//!   [`AdmissionLimits::per_client`] per window,
//! * the client's network ([`ClientKey::network`]: the IPv4 /24 or IPv6 /48), at most
//!   [`AdmissionLimits::per_network`] per window, so many clients of one network (a hundred
//!   /64s of one /48 cost an attacker nothing) cannot add up to more than that, and
//! * the class's global ceiling, [`AdmissionLimits::global`] per window, which is at least
//!   four clients' worth and two networks' worth.
//!
//! **A request that one of those buckets blocks is not refused outright** (fifth review V6,
//! sixth review W6: whoever used a bucket up, or every visitor sharing one client key behind an
//! unconfigured proxy, would lock every user out of password resets): it is admitted against a
//! strict *per-recipient allowance*, one request per address asked about, class and window,
//! charged to none of the client, network or global buckets, so the allowance is there
//! whichever of them blocked. What is admitted past them is bounded too:
//!
//! * an account request (password reset, sign-up) is queued as an *overflow* job, admitted
//!   against counts of *admissions*, never of unfinished jobs (eighth review Y1, Y2): at most
//!   [`OVERFLOW_PER_MINUTE`] per class and minute in all, and at most
//!   [`OVERFLOW_SHARE_PER_MINUTE`] of those from one client or one network. How long earlier
//!   jobs take (a retrying relay, the send budget, an address with an account) never decides
//!   whether a request is refused, so the answer shows nothing about them, and jobs an attacker
//!   makes slow hold no places. One client or network cannot take another's share, so a flood
//!   from it, however sustained, leaves the overflow open to everyone else. Once the overflow
//!   is full for the minute (a handful of networks can fill it), a request is still admitted
//!   against its *prefix group's* place ([`OVERFLOW_GROUP_PER_MINUTE`] per IPv4 /16 or IPv6
//!   /32 and minute; ninth review Z2): an attacker who fills the overflow denies only the
//!   groups it also sends from, and the queue grows by at most that many a minute per active
//!   group. A request refused meanwhile is told to retry within a minute. Password resets wait on their own worker lane
//!   ([`RESET_QUEUE`](crate::RESET_QUEUE)), so slow sign-up or module mail cannot hold the
//!   workers that send them.
//! * mail a module sends on a client's behalf draws from the class's *reserve*,
//!   [`RESERVE_PER_WINDOW`] admissions per window in all.
//!
//! **A signed-in account that asks to confirm an address** ([`MailClass::OwnAddress`],
//! [`MailClass::NewAddress`]) is not counted by its client but by itself: at most
//! [`AdmissionLimits::per_client`] requests per window, and nothing else is charged. So neither
//! visitors, who are not known, nor other accounts can use up what it needs (eighty-second review
//! BW1), and it cannot grow the queue by more than that.
//!
//! What reaches a recipient is still bounded by the delivery budgets (per recipient, per
//! class and minute), and the auth flow's own per-address budget (in the job).
//!
//! Which buckets are charged depends only on the client, the class, the ceiling's state and
//! the address *as asked* (never on whether it has an account), so the request path's work
//! is the same for an address with an account and one without.

use std::time::Duration;

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::limits::{Bucket, ClientKey};

/// How many requests per window the per-recipient allowance admits in all, for mail a module
/// sends on a client's behalf ([`Mailer::send_for`](crate::Mailer::send_for), class
/// [`MailClass::Notice`]), once the client, network or global bucket has blocked (the
/// *reserve*; sixth review W6).
pub const RESERVE_PER_WINDOW: u32 = 60;

/// How many account requests of one class (password reset, sign-up) are admitted past the
/// buckets per minute, from all clients together (eighth review Y1, Y2): a count of
/// admissions, so how long the jobs take never matters. Bounds what the overflow adds to the
/// queue (and to the authority gate's work) to this many a minute.
pub const OVERFLOW_PER_MINUTE: u32 = 60;

/// How many of [`OVERFLOW_PER_MINUTE`] one client, and one network (an IPv4 /24, an IPv6
/// /48), may take per minute, so no client or network can fill the overflow for others.
pub const OVERFLOW_SHARE_PER_MINUTE: u32 = 10;

/// How many requests past a full overflow one prefix group (an IPv4 /16, an IPv6 /32:
/// [`ClientKey::prefix_group`]) may still have admitted per minute (ninth review Z2): the
/// overflow is a fair share of the active groups, not a fixed ceiling that a few networks can
/// fill for everyone else.
pub const OVERFLOW_GROUP_PER_MINUTE: u32 = 2;

/// The overflow's window.
pub(crate) const OVERFLOW_WINDOW: Duration = Duration::from_secs(60);

/// What kind of mail, each with its own budgets (admission, the per-minute send budget
/// and every recipient's hourly allowance), so one kind can never use up another's:
/// sign-up spam cannot delay a password reset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailClass {
    /// Anything a module sends (the default).
    #[default]
    Notice,
    /// Password-reset links.
    Reset,
    /// Sign-up mail: confirmation links and the notices a sign-up attempt raises.
    Verification,
    /// Links that confirm the address an account has. A class of its own, for nobody but that
    /// account causes such mail to that address (eighty-second review BW1).
    OwnAddress,
    /// Links to an address an account wants to change to, and the notice to who has it already.
    NewAddress,
}

impl MailClass {
    pub const ALL: [Self; 5] = [
        Self::Notice,
        Self::Reset,
        Self::Verification,
        Self::OwnAddress,
        Self::NewAddress,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Reset => "reset",
            Self::Verification => "verification",
            Self::OwnAddress => "own_address",
            Self::NewAddress => "new_address",
        }
    }

    /// One letter, for bucket names.
    pub(crate) fn code(self) -> char {
        match self {
            Self::Notice => 'n',
            Self::Reset => 'r',
            Self::Verification => 'v',
            Self::OwnAddress => 'o',
            Self::NewAddress => 'c',
        }
    }
}

/// Request admission limits, per class of mail (see the module documentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmissionLimits {
    /// Requests one client may make per window.
    pub per_client: u32,
    /// Requests all clients of one network (IPv4 /24, IPv6 /48) together may make per window;
    /// at least `per_client`.
    pub per_network: u32,
    /// Requests all clients together may make per window; at least four times `per_client` and
    /// twice `per_network`. Past it, requests fall back to the per-recipient allowance (see
    /// the module documentation).
    pub global: u32,
    pub window: Duration,
}

impl Default for AdmissionLimits {
    /// 20 requests per client, 200 per network and 2000 in all, per class and hour.
    fn default() -> Self {
        Self {
            per_client: 20,
            per_network: 200,
            global: 2000,
            window: Duration::from_secs(3600),
        }
    }
}

impl AdmissionLimits {
    pub fn validate(&self) -> Result<()> {
        if self.per_client == 0 || self.window < Duration::from_secs(1) {
            return Err(Error::config(
                "mail admission needs a per-client limit and a window of at least a second",
            ));
        }
        if u64::from(self.global) < u64::from(self.per_client) * 4 {
            return Err(Error::config(
                "the global mail admission limit must be at least four clients' worth, so one \
                 client cannot take it all",
            ));
        }
        if self.per_network < self.per_client {
            return Err(Error::config(
                "the per-network mail admission limit must be at least the per-client limit",
            ));
        }
        if u64::from(self.global) < u64::from(self.per_network) * 2 {
            return Err(Error::config(
                "the global mail admission limit must be at least two networks' worth, so one \
                 network cannot take more than half of it",
            ));
        }
        Ok(())
    }

    /// The buckets of the client and of its network that one request of `class` is charged to.
    pub(crate) fn client_buckets(&self, class: MailClass, client: &ClientKey) -> Vec<Bucket> {
        let code = class.code();
        let mut buckets = vec![Bucket {
            name: format!("a:{code}:{}", client.digest()),
            limit: self.per_client,
            window: self.window,
            cost: 1,
        }];
        if let Some(network) = client.network() {
            buckets.push(Bucket {
                name: format!("a:{code}:n:{}", network.digest()),
                limit: self.per_network,
                window: self.window,
                cost: 1,
            });
        }
        buckets
    }

    /// The class's global ceiling.
    pub(crate) fn global_bucket(&self, class: MailClass) -> Bucket {
        Bucket {
            name: format!("a:{}:all", class.code()),
            limit: self.global,
            window: self.window,
            cost: 1,
        }
    }

    /// The class's overflow: [`OVERFLOW_PER_MINUTE`] admissions per minute from everyone.
    pub(crate) fn overflow_bucket(&self, class: MailClass) -> Bucket {
        Bucket {
            name: format!("a:{}:overflow", class.code()),
            limit: OVERFLOW_PER_MINUTE,
            window: OVERFLOW_WINDOW,
            cost: 1,
        }
    }

    /// The shares of the overflow of `client` and of its network
    /// ([`OVERFLOW_SHARE_PER_MINUTE`] each).
    pub(crate) fn overflow_shares(&self, class: MailClass, client: &ClientKey) -> Vec<Bucket> {
        let code = class.code();
        let mut buckets = vec![Bucket {
            name: format!("a:{code}:of:{}", client.digest()),
            limit: OVERFLOW_SHARE_PER_MINUTE,
            window: OVERFLOW_WINDOW,
            cost: 1,
        }];
        if let Some(network) = client.network() {
            buckets.push(Bucket {
                name: format!("a:{code}:of:n:{}", network.digest()),
                limit: OVERFLOW_SHARE_PER_MINUTE,
                window: OVERFLOW_WINDOW,
                cost: 1,
            });
        }
        buckets
    }

    /// The place past a full overflow of `client`'s prefix group
    /// ([`OVERFLOW_GROUP_PER_MINUTE`]), if its address is known.
    pub(crate) fn overflow_group(&self, class: MailClass, client: &ClientKey) -> Option<Bucket> {
        client.prefix_group().map(|group| Bucket {
            name: format!("a:{}:og:{}", class.code(), group.digest()),
            limit: OVERFLOW_GROUP_PER_MINUTE,
            window: OVERFLOW_WINDOW,
            cost: 1,
        })
    }

    /// The longest window any admission counter uses: what pruning must keep (eighth review
    /// Y6).
    pub fn longest_window(&self) -> Duration {
        self.window.max(OVERFLOW_WINDOW)
    }

    /// The class's reserve: the most the per-recipient allowance admits in all per window,
    /// whichever bucket blocked ([`RESERVE_PER_WINDOW`]), for mail without an overflow job.
    pub(crate) fn reserve_bucket(&self, class: MailClass) -> Bucket {
        Bucket {
            name: format!("a:{}:reserve", class.code()),
            limit: RESERVE_PER_WINDOW,
            window: self.window,
            cost: 1,
        }
    }

    /// The strict allowance of one recipient (`digest`: of the address as asked) once a
    /// bucket has blocked: one request per window.
    pub(crate) fn recipient_bucket(&self, class: MailClass, digest: &str) -> Bucket {
        Bucket {
            name: format!("a:{}:r:{digest}", class.code()),
            limit: 1,
            window: self.window,
            cost: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_checked_and_buckets_are_per_class_and_client() {
        assert!(AdmissionLimits::default().validate().is_ok());
        for bad in [
            AdmissionLimits {
                per_client: 0,
                ..AdmissionLimits::default()
            },
            AdmissionLimits {
                global: 79,
                ..AdmissionLimits::default()
            },
            AdmissionLimits {
                window: Duration::ZERO,
                ..AdmissionLimits::default()
            },
            AdmissionLimits {
                per_network: 19,
                ..AdmissionLimits::default()
            },
            AdmissionLimits {
                per_network: 1001,
                ..AdmissionLimits::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let limits = AdmissionLimits::default();
        let client = ClientKey::unknown();
        let reset = limits.client_buckets(MailClass::Reset, &client);
        let notice = limits.client_buckets(MailClass::Notice, &client);
        assert_ne!(reset[0].name, notice[0].name);
        assert_eq!(limits.global_bucket(MailClass::Reset).name, "a:r:all");
        assert!(reset.iter().all(|bucket| bucket.name.len() <= 80));
        // Callers without an address share one client and have no wider network.
        assert_eq!(reset.len(), 1);
        // A client has its own bucket and its network's, shared with its neighbours.
        let one = ClientKey::from_ip("2001:db8:1:1::1".parse().expect("address"));
        let two = ClientKey::from_ip("2001:db8:1:2::1".parse().expect("address"));
        let other = ClientKey::from_ip("2001:db8:2:1::1".parse().expect("address"));
        let (a, b, c) = (
            limits.client_buckets(MailClass::Reset, &one),
            limits.client_buckets(MailClass::Reset, &two),
            limits.client_buckets(MailClass::Reset, &other),
        );
        assert_ne!(a[0].name, b[0].name, "two /64s are two clients");
        assert_eq!(a[1].name, b[1].name, "of one /48");
        assert_ne!(a[1].name, c[1].name);
        assert_eq!(a[1].limit, limits.per_network);
        assert!(a.iter().all(|bucket| bucket.name.len() <= 80));
        assert_eq!(limits.recipient_bucket(MailClass::Reset, "ab").limit, 1);
        // The overflow's shares are per client and per network, and bounded by the class's.
        let shares = limits.overflow_shares(MailClass::Reset, &one);
        assert_eq!(shares.len(), 2);
        assert_ne!(shares[0].name, shares[1].name);
        assert_eq!(
            shares[1].name,
            limits.overflow_shares(MailClass::Reset, &two)[1].name
        );
        assert!(
            shares
                .iter()
                .all(|bucket| bucket.name.len() <= 80 && bucket.limit == OVERFLOW_SHARE_PER_MINUTE)
        );
        const { assert!(OVERFLOW_SHARE_PER_MINUTE < OVERFLOW_PER_MINUTE) };
        assert_eq!(
            limits.overflow_bucket(MailClass::Reset).limit,
            OVERFLOW_PER_MINUTE
        );
        for class in MailClass::ALL {
            assert_eq!(
                serde_json::to_value(class).expect("serializes"),
                class.as_str()
            );
        }
        assert_eq!(MailClass::default(), MailClass::Notice);
    }
}
