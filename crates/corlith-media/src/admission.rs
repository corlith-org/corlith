//! Concurrent uploads: how many one account, one client address and the whole site may have
//! in progress at once (eighth review Y5).
//!
//! An upload holds a slot ([`UploadSlot`]) from before its body is read until it is stored or
//! refused, so a slow upload cannot be multiplied past the limits:
//!
//! * each **account** has at most `per_account` uploads in progress;
//! * each **client** — the address the kernel resolved behind its trusted proxies, keyed as
//!   image work keys it ([`ClientKey`]: an IPv4 address, or the /64 of an IPv6 one) — has at
//!   most `per_client`, whatever accounts it uses, so a few accounts from one network cannot
//!   take every slot;
//! * the **site** has at most `total`, of which the last `reserved` are kept for uploaders
//!   the caller says may use them (the kernel: administrators), so accounts without that
//!   standing never hold every slot.
//!
//! [`MediaSettings::build`](crate::MediaSettings::build) also keeps `per_client` below the
//! signed-in class of [`ImageWork`](crate::ImageWork), so the image slots of signed-in
//! uploaders are never all held from one network either. Slots are counted per process
//! (as image work is).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::work::ClientKey;

/// Limits on uploads in progress. [`UploadSlots::new`] restores their shape whatever is
/// configured: `total` at least 2, `reserved` below `total`, and `per_account` and
/// `per_client` between 1 and the unreserved slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UploadSlotLimits {
    /// Uploads in progress site-wide.
    pub total: usize,
    /// Of `total`, how many only reserved uploaders may take.
    pub reserved: usize,
    /// Uploads one account may have in progress.
    pub per_account: usize,
    /// Uploads one client address (IPv4 address or IPv6 /64) may have in progress.
    pub per_client: usize,
}

impl Default for UploadSlotLimits {
    fn default() -> Self {
        Self {
            total: 8,
            reserved: 1,
            per_account: 2,
            per_client: 2,
        }
    }
}

impl UploadSlotLimits {
    /// The same limits with their invariants restored (see the type's documentation).
    pub fn shaped(self) -> Self {
        let total = self.total.max(2);
        let reserved = self.reserved.min(total - 1);
        let open = total - reserved;
        Self {
            total,
            reserved,
            per_account: self.per_account.clamp(1, open),
            per_client: self.per_client.clamp(1, open),
        }
    }

    /// The same limits with at most `max` uploads per client (at least one).
    pub fn with_client_cap(self, max: usize) -> Self {
        Self {
            per_client: self.per_client.min(max.max(1)),
            ..self
        }
    }
}

#[derive(Debug, Default)]
struct Counts {
    total: usize,
    accounts: HashMap<Uuid, usize>,
    clients: HashMap<ClientKey, usize>,
}

/// The slots of one process. Cheap to clone; clones share their counts.
#[derive(Debug, Clone)]
pub struct UploadSlots {
    limits: UploadSlotLimits,
    counts: Arc<Mutex<Counts>>,
}

/// One upload in progress; its slot is released when it is dropped.
#[derive(Debug)]
pub struct UploadSlot {
    account: Uuid,
    client: ClientKey,
    counts: Arc<Mutex<Counts>>,
}

/// Why an upload could not start now.
pub const SITE_BUSY: &str = "Too many files are being uploaded right now; try again shortly.";
/// Why an account or a client could not start another upload now.
pub const UPLOADER_BUSY: &str =
    "You have as many uploads in progress as allowed; wait for one to finish.";

fn decrement<K: std::hash::Hash + Eq>(map: &mut HashMap<K, usize>, key: &K) {
    if let Some(count) = map.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            map.remove(key);
        }
    }
}

impl Drop for UploadSlot {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        counts.total = counts.total.saturating_sub(1);
        decrement(&mut counts.accounts, &self.account);
        decrement(&mut counts.clients, &self.client);
    }
}

impl UploadSlots {
    pub fn new(limits: UploadSlotLimits) -> Self {
        Self {
            limits: limits.shaped(),
            counts: Arc::default(),
        }
    }

    /// The limits in force (shaped).
    pub fn limits(&self) -> UploadSlotLimits {
        self.limits
    }

    /// Uploads in progress site-wide.
    pub fn in_use(&self) -> usize {
        self.counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .total
    }

    /// Take a slot for `account` uploading from `client`; `reserved` says whether the
    /// uploader may use the reserved slots. Refused at once (`Conflict`) when the account,
    /// the client or the site has none left: nothing waits.
    pub fn acquire(&self, account: Uuid, client: ClientKey, reserved: bool) -> Result<UploadSlot> {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let own = counts.accounts.get(&account).copied().unwrap_or(0);
        let from_client = counts.clients.get(&client).copied().unwrap_or(0);
        if own >= self.limits.per_account || from_client >= self.limits.per_client {
            return Err(Error::conflict(UPLOADER_BUSY));
        }
        let ceiling = if reserved {
            self.limits.total
        } else {
            self.limits.total - self.limits.reserved
        };
        if counts.total >= ceiling {
            return Err(Error::conflict(SITE_BUSY));
        }
        counts.total += 1;
        *counts.accounts.entry(account).or_insert(0) += 1;
        *counts.clients.entry(client).or_insert(0) += 1;
        Ok(UploadSlot {
            account,
            client,
            counts: Arc::clone(&self.counts),
        })
    }
}

impl Default for UploadSlots {
    fn default() -> Self {
        Self::new(UploadSlotLimits::default())
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::*;

    fn account(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn client(last: u8) -> ClientKey {
        ClientKey::from_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, last)))
    }

    fn busy(result: Result<UploadSlot>, message: &str) {
        match result {
            Err(Error::Conflict(got)) => assert_eq!(got, message),
            other => panic!("expected busy ({message}), got {other:?}"),
        }
    }

    #[test]
    fn y5_a_few_accounts_cannot_hold_every_slot() {
        let slots = UploadSlots::new(UploadSlotLimits {
            total: 4,
            reserved: 1,
            per_account: 1,
            per_client: 2,
        });
        // Three accounts on three networks take the unreserved slots …
        let held: Vec<UploadSlot> = (1..=3)
            .map(|n| {
                slots
                    .acquire(account(n), client(n as u8), false)
                    .expect("a free slot")
            })
            .collect();
        // … and a fourth without standing is refused, while an administrator still gets one.
        busy(slots.acquire(account(4), client(4), false), SITE_BUSY);
        let admin = slots
            .acquire(account(5), client(5), true)
            .expect("the reserved slot");
        busy(slots.acquire(account(6), client(6), true), SITE_BUSY);
        drop(admin);
        drop(held);
        assert_eq!(slots.in_use(), 0);
    }

    #[test]
    fn y5_one_network_is_bounded_whatever_accounts_it_uses() {
        let slots = UploadSlots::new(UploadSlotLimits {
            total: 8,
            reserved: 1,
            per_account: 2,
            per_client: 2,
        });
        let network = client(9);
        let _one = slots.acquire(account(1), network, false).expect("first");
        let _two = slots.acquire(account(2), network, false).expect("second");
        busy(slots.acquire(account(3), network, false), UPLOADER_BUSY);
        // Another address is not affected.
        let _other = slots
            .acquire(account(3), client(10), false)
            .expect("another network");
        // IPv6 clients are keyed by their /64.
        let v6 = |last: u16| {
            ClientKey::from_ip(IpAddr::V6(Ipv6Addr::new(
                0x2001, 0xdb8, 1, 2, 0, 0, 0, last,
            )))
        };
        let _a = slots.acquire(account(4), v6(1), false).expect("first v6");
        let _b = slots.acquire(account(5), v6(2), false).expect("second v6");
        busy(slots.acquire(account(6), v6(3), false), UPLOADER_BUSY);
    }

    #[test]
    fn y5_one_account_is_bounded_and_slots_come_back_on_drop() {
        let slots = UploadSlots::new(UploadSlotLimits {
            total: 8,
            reserved: 1,
            per_account: 1,
            per_client: 4,
        });
        let first = slots.acquire(account(1), client(1), true).expect("first");
        busy(slots.acquire(account(1), client(2), true), UPLOADER_BUSY);
        drop(first);
        let _again = slots
            .acquire(account(1), client(2), true)
            .expect("released");
        assert_eq!(slots.in_use(), 1);
    }

    #[test]
    fn limits_keep_their_shape() {
        let shaped = UploadSlotLimits {
            total: 0,
            reserved: 9,
            per_account: 0,
            per_client: 99,
        }
        .shaped();
        assert_eq!(
            shaped,
            UploadSlotLimits {
                total: 2,
                reserved: 1,
                per_account: 1,
                per_client: 1,
            }
        );
        assert_eq!(
            UploadSlotLimits::default().shaped(),
            UploadSlotLimits::default()
        );
        assert_eq!(UploadSlotLimits::default().with_client_cap(1).per_client, 1);
        assert_eq!(UploadSlotLimits::default().with_client_cap(0).per_client, 1);
    }
}
