//! The one-time code that proves who runs the server: only its log and its disk have it. There is
//! one until a browser was let in, and later only while another browser may take over.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

use corlith_http::csrf::constant_time_eq;

/// 32 characters nobody takes for another: five bits each.
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// 80 bits.
const LENGTH: usize = 16;
/// Wrong codes one client may send before it has to wait.
pub const PER_CLIENT: u32 = 5;
/// How long it waits then.
pub const WAIT: Duration = Duration::from_secs(15 * 60);
/// Wrong codes from everybody together that a code outlives; it is replaced once in [`WAIT`] at
/// most, or strangers could keep whoever reads it from typing it in time.
pub const PER_CODE: u32 = 20;
/// How long a code lets another browser take over.
pub const TAKE_OVER: Duration = Duration::from_secs(15 * 60);
/// Lines about wrong codes in the log, in each [`WAIT`].
const LINES: u32 = 5;
/// Clients remembered at once; the one heard of longest ago is forgotten first.
const CLIENTS: usize = 1024;

/// A code nobody has seen, in groups of four.
fn new_code() -> String {
    let mut bytes = [0_u8; LENGTH];
    rand::fill(&mut bytes);
    let mut code = String::new();
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        // 256 is a multiple of 32: every character is as likely.
        code.push(char::from(ALPHABET[usize::from(byte % 32)]));
    }
    code
}

/// `code` as it is compared: however it was typed.
fn plain(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

/// What a code that was sent comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It was the code, which is used up: there is none any more.
    Right,
    Wrong,
    /// Wrong, and once too often: there is a new code.
    WrongAndNew,
    /// Not even looked at, for so long.
    Wait(Duration),
}

struct Client {
    wrong: u32,
    last: Instant,
}

/// Who sent a code.
#[derive(Debug, Clone, Copy)]
pub struct Caller {
    pub ip: IpAddr,
    /// The connection came from this machine itself and nothing says that it was handed on. Its
    /// right code counts also while others who look the same have used up the attempts.
    pub local: bool,
}

/// A code that counts.
struct Code {
    text: String,
    /// It lets another browser take over, until then.
    until: Option<Instant>,
    /// The browser that sets the site up asked for it.
    asked: bool,
}

/// The code, and who sent wrong ones.
pub struct Codes {
    code: Option<Code>,
    wrong: u32,
    replaced: Option<Instant>,
    clients: HashMap<IpAddr, Client>,
    lines: Lines,
}

/// What of the wrong codes was told in the log since `since`.
#[derive(Default)]
struct Lines {
    since: Option<Instant>,
    told: u32,
    untold: u32,
}

impl std::fmt::Debug for Codes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Codes").finish_non_exhaustive()
    }
}

/// Whom `ip` counts as: of an IPv6 network whoever has one address has all.
fn client(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into()
        }
        ip @ IpAddr::V4(_) => ip,
    }
}

impl Codes {
    pub fn new() -> Self {
        Self {
            code: Some(Code {
                text: new_code(),
                until: None,
                asked: false,
            }),
            wrong: 0,
            replaced: None,
            clients: HashMap::new(),
            lines: Lines::default(),
        }
    }

    fn valid(&self, now: Instant) -> Option<&Code> {
        let code = self.code.as_ref();
        code.filter(|code| code.until.is_none_or(|until| now < until))
    }

    /// The code that is right at `now`, if there is one.
    pub fn current(&self, now: Instant) -> Option<&str> {
        self.valid(now).map(|code| code.text.as_str())
    }

    /// Whether the browser that sets the site up asked for the code that is right at `now`.
    pub fn is_asked(&self, now: Instant) -> bool {
        self.valid(now).is_some_and(|code| code.asked)
    }

    /// Let another browser take over from `now` on, for [`TAKE_OVER`]; false if one may already.
    pub fn let_another(&mut self, asked: bool, now: Instant) -> bool {
        if self.valid(now).is_some_and(|code| code.asked || !asked) {
            return false;
        }
        self.code = Some(Code {
            text: new_code(),
            until: Some(now + TAKE_OVER),
            asked,
        });
        self.wrong = 0;
        true
    }

    /// Take a code away that is over, or, with `back`, one nobody asked for: the browser it was to
    /// replace is there again. Whether there was one.
    pub fn withdraw(&mut self, back: bool, now: Instant) -> bool {
        let goes = self.code.as_ref().is_some_and(|code| {
            code.until
                .is_some_and(|until| now >= until || (back && !code.asked))
        });
        if goes {
            self.code = None;
        }
        goes
    }

    /// Whether to tell of a wrong code in the log, and how many were not told of before.
    pub fn tell(&mut self, now: Instant) -> Option<u32> {
        let lines = &mut self.lines;
        let over = |since| now.saturating_duration_since(since) >= WAIT;
        if lines.since.is_none_or(over) {
            lines.since = Some(now);
            lines.told = 0;
        }
        if lines.told >= LINES {
            lines.untold = lines.untold.saturating_add(1);
            return None;
        }
        lines.told += 1;
        Some(std::mem::take(&mut lines.untold))
    }

    /// Judge `code`, sent by `from` at `now`.
    pub fn judge(&mut self, code: &str, from: Caller, now: Instant) -> Verdict {
        let ip = client(from.ip);
        let right = self
            .current(now)
            .is_some_and(|known| constant_time_eq(plain(code).as_bytes(), plain(known).as_bytes()));
        self.clients
            .retain(|_, client| now.saturating_duration_since(client.last) < WAIT);
        if let Some(client) = self.clients.get(&ip)
            && client.wrong >= PER_CLIENT
            && !(right && from.local)
        {
            return Verdict::Wait(WAIT.saturating_sub(now.saturating_duration_since(client.last)));
        }
        if right {
            self.clients.remove(&ip);
            self.code = None;
            self.wrong = 0;
            return Verdict::Right;
        }
        if self.clients.len() >= CLIENTS && !self.clients.contains_key(&ip) {
            let oldest = self.clients.iter().min_by_key(|(_, client)| client.last);
            if let Some(oldest) = oldest.map(|(ip, _)| *ip) {
                self.clients.remove(&oldest);
            }
        }
        let client = self.clients.entry(ip).or_insert(Client {
            wrong: 0,
            last: now,
        });
        client.wrong += 1;
        client.last = now;
        self.wrong += 1;
        let lately = |at| now.saturating_duration_since(at) < WAIT;
        if self.wrong >= PER_CODE
            && self.valid(now).is_some()
            && !self.replaced.is_some_and(lately)
            && let Some(code) = &mut self.code
        {
            code.text = new_code();
            self.wrong = 0;
            self.replaced = Some(now);
            return Verdict::WrongAndNew;
        }
        Verdict::Wrong
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> Caller {
        Caller {
            ip: text.parse().expect("an address"),
            local: false,
        }
    }

    fn right_one(codes: &Codes, now: Instant) -> String {
        codes.current(now).expect("a code").to_owned()
    }

    #[test]
    fn a_code_has_eighty_random_bits_and_is_used_once() {
        let mut codes = Codes::new();
        let now = Instant::now();
        let code = right_one(&codes, now);
        assert_eq!(plain(&code).len(), LENGTH);
        assert_ne!(code, right_one(&Codes::new(), now));
        let typed = code.to_lowercase().replace('-', " ");
        assert_eq!(codes.judge(&typed, ip("192.0.2.1"), now), Verdict::Right);
        assert_eq!(codes.current(now), None, "used up, and no new one");
        assert_eq!(codes.judge(&code, ip("192.0.2.1"), now), Verdict::Wrong);
        assert_eq!(codes.judge("", ip("192.0.2.1"), now), Verdict::Wrong);
    }

    #[test]
    fn a_client_has_few_attempts_and_a_network_counts_as_one() {
        let mut codes = Codes::new();
        let now = Instant::now();
        let right = right_one(&codes, now);
        for host in 0..PER_CLIENT {
            let from = ip(&format!("2001:db8:1:2::{host}"));
            assert_eq!(codes.judge("wrong", from, now), Verdict::Wrong);
        }
        let from = ip("2001:db8:1:2:ffff::1");
        assert!(matches!(codes.judge(&right, from, now), Verdict::Wait(_)));
        // Everybody else goes on, and so does this one later.
        let other = codes.judge("wrong", ip("192.0.2.9"), now);
        assert_eq!(other, Verdict::Wrong);
        assert_eq!(codes.judge(&right, from, now + WAIT), Verdict::Right);
    }

    #[test]
    fn too_many_wrong_ones_from_all_sides_bring_a_new_code() {
        let mut codes = Codes::new();
        let now = Instant::now();
        let first = right_one(&codes, now);
        for host in 1..PER_CODE {
            let from = ip(&format!("192.0.2.{host}"));
            assert_eq!(codes.judge("wrong", from, now), Verdict::Wrong);
        }
        let last = codes.judge("wrong", ip("198.51.100.1"), now);
        assert_eq!(last, Verdict::WrongAndNew);
        let second = right_one(&codes, now);
        assert_ne!(second, first);
        let old = codes.judge(&first, ip("198.51.100.2"), now);
        assert_eq!(old, Verdict::Wrong);
        // Not again and again: whoever reads the code has time to type it.
        for host in 0..3 * PER_CODE {
            let from = ip(&format!("192.0.{}.7", host + 3));
            assert_eq!(codes.judge("wrong", from, now), Verdict::Wrong);
        }
        assert_eq!(right_one(&codes, now), second);
        let later = codes.judge("wrong", ip("198.51.100.3"), now + WAIT);
        assert_eq!(later, Verdict::WrongAndNew);
    }

    /// BN4: strangers behind a proxy on the same machine use up the attempts of 127.0.0.1.
    #[test]
    fn whoever_is_on_the_machine_itself_is_not_shut_out() {
        let mut codes = Codes::new();
        let now = Instant::now();
        let right = right_one(&codes, now);
        let proxy = ip("127.0.0.1");
        for _ in 0..PER_CLIENT {
            codes.judge("wrong", proxy, now);
        }
        let here = Caller {
            local: true,
            ..proxy
        };
        assert!(matches!(codes.judge(&right, proxy, now), Verdict::Wait(_)));
        assert!(matches!(codes.judge("wrong", here, now), Verdict::Wait(_)));
        assert_eq!(codes.judge(&right, here, now), Verdict::Right);
    }

    /// BN5: after the first browser a code is there only for a while, and only for a reason.
    #[test]
    fn a_code_to_take_over_ends_by_itself() {
        let mut codes = Codes::new();
        let now = Instant::now();
        assert!(!codes.let_another(false, now), "the first is there");
        assert!(!codes.withdraw(true, now + 9 * TAKE_OVER), "and stays");
        let first = right_one(&codes, now);
        assert_eq!(codes.judge(&first, ip("192.0.2.1"), now), Verdict::Right);
        assert_eq!(codes.judge("", ip("192.0.2.2"), now), Verdict::Wrong);

        assert!(codes.let_another(false, now));
        assert!(!codes.let_another(false, now), "one is enough");
        let silent = right_one(&codes, now);
        assert!(codes.withdraw(true, now), "the browser is back");
        assert_eq!(codes.judge(&silent, ip("192.0.2.1"), now), Verdict::Wrong);

        assert!(codes.let_another(true, now) && codes.is_asked(now));
        assert!(!codes.withdraw(true, now), "that browser wants it");
        let asked = right_one(&codes, now);
        let late = now + TAKE_OVER;
        assert_eq!(codes.current(late), None);
        assert_eq!(codes.judge(&asked, ip("192.0.2.3"), late), Verdict::Wrong);
        assert!(codes.withdraw(false, late));
    }

    #[test]
    fn the_log_is_not_filled_with_wrong_codes() {
        let mut codes = Codes::new();
        let now = Instant::now();
        let told = (0..1000).filter(|_| codes.tell(now).is_some()).count();
        assert_eq!(told, 5);
        assert_eq!(codes.tell(now + WAIT), Some(995));
    }

    #[test]
    fn what_is_remembered_is_bounded() {
        let mut codes = Codes::new();
        let now = Instant::now();
        for host in 0..3000_u32 {
            let from = Caller {
                ip: IpAddr::V4(host.into()),
                local: false,
            };
            codes.judge("wrong", from, now);
        }
        assert!(codes.clients.len() <= CLIENTS);
    }
}
