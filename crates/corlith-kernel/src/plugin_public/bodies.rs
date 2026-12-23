//! The body of a request to a package's page or webhook. It is read last: once the route is known,
//! whoever asks may use it, and their client is within its rate.
//!
//! **Bounds.** A page that is only asked for has no body, JSON is at most [`MAX_JSON_BYTES`], a
//! form with files at most [`MOST_OF_ONE`], and everything else at most
//! [`MAX_TEXT_BYTES`](super::forms). What arrives counts, not what was announced.
//!
//! **Shares.** What is held at one moment is bounded for strangers together, for people with an
//! account, and for those who may open the administration, so that none keeps the others out; and
//! for each of them ([`MOST_PER_CLIENT`]), and each network of strangers, which has half their share. Together it is 32 MiB, so that a machine with 512 MiB
//! can hold the few copies that reading a form takes.
//!
//! **Time.** Every body of the site has to keep arriving ([`corlith_http::pace`]). Where a share is
//! full, somebody waits for room, up to [`PATIENCE`], and until they have it a body has to arrive
//! faster: one that does not gives its place up. Whoever is signed in or sends a ticket the site
//! made may pause, and take longer ([`Tempo`]).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_LENGTH, HeaderValue, RETRY_AFTER};
use axum::response::Response;
use corlith_core::{Message, msg};
use corlith_http::error::ErrorReport;
use corlith_http::pace::Pace;
use corlith_media::ClientKey;
use corlith_plugin::{PluginPrincipal, PluginRequest};
use http_body_util::BodyExt;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::forms::{MAX_TEXT_BYTES, Search, TicketSearch, URLENCODED};
use super::json_form::{self, Read};
use super::{content_type, pass};
use crate::context::AppContext;
use crate::items::ADMIN_ACCESS;
use crate::plugin_visitors::locked;

const MIB: usize = 1024 * 1024;
/// Largest JSON body.
pub const MAX_JSON_BYTES: usize = 512 * 1024;
/// How much more than its size JSON counts: it is written as a form, up to three times as large,
/// which is read and written again.
const JSON_WEIGHT: usize = 10;
/// Largest body of all, whatever the site takes elsewhere: the smallest share holds one.
pub const MOST_OF_ONE: usize = 8 * MIB;
/// Most of one stranger's address, or of one account.
pub const MOST_PER_CLIENT: usize = 12 * MIB;
/// So much of each body does not count: ordinary forms are taken however many files arrive.
const FREE: usize = 64 * 1024;
/// How long one waits for room.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY_SECONDS: u64 = 10;

/// How a body has to arrive.
#[derive(Debug)]
struct Tempo {
    longest: Duration,
    /// While somebody waits for room: so much in so long.
    contested: (usize, Duration),
}

/// Of whoever may be anybody: 64 KiB a second.
const STRANGER: Tempo = Tempo {
    longest: Duration::from_secs(120),
    contested: (128 * 1024, Duration::from_secs(2)),
};
/// Signed in, or with a ticket: 8 MiB at 64 kbit/s take 18 minutes. 16 KiB a second on average.
const KNOWN: Tempo = Tempo {
    longest: Duration::from_secs(30 * 60),
    contested: (480 * 1024, Duration::from_secs(30)),
};

/// Whether the ticket a form begins with is one the site made for it.
pub(super) type IsTicket<'a> = Box<dyn Fn(&str) -> bool + Send + 'a>;

/// Whose share a body is held in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Share {
    /// Nobody known, or a program that calls a webhook.
    Strangers,
    Accounts,
    /// May open the administration.
    Administration,
}

impl Share {
    const COUNT: usize = 3;

    const fn most(self) -> usize {
        match self {
            Self::Strangers => 16 * MIB,
            Self::Accounts | Self::Administration => 8 * MIB,
        }
    }
}

impl Sender {
    /// The network of a stranger, which holds at most half of their share.
    fn network(&self) -> Option<ClientKey> {
        match self {
            Self::Client(client) => client.network(),
            Self::Account(_) => None,
        }
    }
}

/// Whose a body is: an account, wherever it is signed in, or the client of a stranger.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Sender {
    Client(ClientKey),
    Account(String),
}

fn sender(client: ClientKey, principal: &PluginPrincipal) -> (Share, Sender) {
    let Some(account) = &principal.user_id else {
        return (Share::Strangers, Sender::Client(client));
    };
    let share = if principal.permissions.contains(ADMIN_ACCESS) {
        Share::Administration
    } else {
        Share::Accounts
    };
    (share, Sender::Account(account.clone()))
}

#[derive(Debug, Default)]
struct Counted {
    shares: [usize; Share::COUNT],
    senders: HashMap<Sender, usize>,
    /// Of strangers, by the network they come from.
    networks: HashMap<ClientKey, usize>,
}

/// How much is held, of whom.
#[derive(Debug, Default)]
pub(super) struct Bodies {
    counted: Mutex<Counted>,
    /// How many wait for room in each share.
    waiting: [AtomicUsize; Share::COUNT],
    freed: Notify,
}

/// A body that is held until this is dropped.
#[derive(Debug)]
pub struct Held<'a> {
    bodies: &'a Bodies,
    share: Share,
    sender: Sender,
    counted: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum Room {
    Taken,
    /// Others have it, for now.
    Full,
    /// Its sender has as much as one may.
    OwnFull,
}

impl Bodies {
    fn hold(&self, (share, sender): (Share, Sender)) -> Held<'_> {
        Held {
            bodies: self,
            share,
            sender,
            counted: 0,
        }
    }

    fn is_waited_for(&self, share: Share) -> bool {
        self.waiting[share as usize].load(Ordering::Relaxed) > 0
    }
}

/// Somebody waits for room, until this is dropped.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Held<'_> {
    /// Count `size` for this body from now on, if there is room for it.
    fn grow(&mut self, size: usize) -> Room {
        let wanted = size.saturating_sub(FREE);
        let more = wanted.saturating_sub(self.counted);
        if more == 0 {
            return Room::Taken;
        }
        let mut counted = locked(&self.bodies.counted);
        let own = counted
            .senders
            .get(&self.sender)
            .copied()
            .unwrap_or_default();
        if own + more > MOST_PER_CLIENT {
            return Room::OwnFull;
        }
        let network = self.sender.network();
        let beside = network.and_then(|network| counted.networks.get(&network).copied());
        let beside = beside.unwrap_or_default();
        if network.is_some() && beside + more > self.share.most() / 2 {
            return Room::Full;
        }
        let share = &mut counted.shares[self.share as usize];
        if *share + more > self.share.most() {
            return Room::Full;
        }
        *share += more;
        if let Some(network) = network {
            counted.networks.insert(network, beside + more);
        }
        counted.senders.insert(self.sender.clone(), own + more);
        self.counted += more;
        Room::Taken
    }

    /// The same, waiting for those who do not keep up to leave.
    async fn grow_in_time(&mut self, size: usize) -> bool {
        match self.grow(size) {
            Room::Taken => return true,
            Room::OwnFull => return false,
            Room::Full => {}
        }
        let bodies = self.bodies;
        let _waiting = Waiting::new(&bodies.waiting[self.share as usize]);
        let room = async {
            loop {
                let mut freed = std::pin::pin!(bodies.freed.notified());
                freed.as_mut().enable();
                match self.grow(size) {
                    Room::Taken => return true,
                    Room::OwnFull => return false,
                    Room::Full => freed.await,
                }
            }
        };
        tokio::time::timeout(PATIENCE, room).await.unwrap_or(false)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.counted == 0 {
            return;
        }
        let mut counted = locked(&self.bodies.counted);
        let share = &mut counted.shares[self.share as usize];
        *share = share.saturating_sub(self.counted);
        let left = counted
            .senders
            .get(&self.sender)
            .copied()
            .unwrap_or_default();
        match left.saturating_sub(self.counted) {
            0 => counted.senders.remove(&self.sender),
            left => counted.senders.insert(self.sender.clone(), left),
        };
        if let Some(network) = self.sender.network() {
            let left = counted.networks.get(&network).copied().unwrap_or_default();
            match left.saturating_sub(self.counted) {
                0 => counted.networks.remove(&network),
                left => counted.networks.insert(network, left),
            };
        }
        drop(counted);
        self.bodies.freed.notify_waiters();
    }
}

/// Why a body was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    TooLarge(usize),
    /// Too much arrives at once.
    Busy,
    TooSlow,
    Broken,
}

impl Refused {
    /// The answer to a visitor.
    fn response(self) -> Response {
        match self {
            Self::TooLarge(limit) => crate::body_limit::too_large(limit),
            Self::Busy => {
                let message = msg!("kernel-plugin-page-full", seconds = RETRY_SECONDS);
                let mut response = refusal(self.status(), "busy", message);
                self.say_when(&mut response);
                response
            }
            Self::TooSlow => {
                let message = msg!("kernel-plugin-page-slow");
                refusal(self.status(), "too_slow", message)
            }
            Self::Broken => {
                let message = msg!("kernel-plugin-form-refused");
                refusal(self.status(), "bad_request", message)
            }
        }
    }

    pub fn status(self) -> StatusCode {
        match self {
            Self::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Self::TooSlow => StatusCode::REQUEST_TIMEOUT,
            Self::Broken => StatusCode::BAD_REQUEST,
        }
    }

    /// When to come back, as a header: programs read those.
    pub fn say_when(self, response: &mut Response) {
        if self == Self::Busy {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(RETRY_SECONDS));
        }
    }
}

fn refusal(status: StatusCode, code: &'static str, message: Message) -> Response {
    let report = ErrorReport {
        status,
        code,
        message: corlith_core::Text::from(message).current(),
        validation: None,
    };
    let mut response = report.json_response();
    response.extensions_mut().insert(report);
    response
}

/// All of `incoming`, of at most `limit` bytes that each count `weight` times, and what holds the
/// room for it.
async fn receive<'a>(
    bodies: &'a Bodies,
    from: (Share, Sender),
    headers: &[(String, String)],
    mut incoming: Body,
    (limit, weight): (usize, usize),
    mut is_ticket: Option<IsTicket<'_>>,
    pace: Pace,
) -> Result<(Vec<u8>, Held<'a>), Refused> {
    let mut lengths = headers.iter();
    let length = lengths.find(|(name, _)| name.eq_ignore_ascii_case(CONTENT_LENGTH.as_str()));
    let announced = length.and_then(|(_, value)| value.trim().parse::<usize>().ok());
    if announced.is_some_and(|length| length > limit) {
        return Err(Refused::TooLarge(limit));
    }
    let share = from.0;
    let mut held = bodies.hold(from);
    let mut body = Vec::new();
    let mut tempo = if share == Share::Strangers {
        STRANGER
    } else {
        KNOWN
    };
    let mut search = TicketSearch::default();
    let began = Instant::now();
    let (mut since, mut lately) = (began, 0);
    loop {
        if began.elapsed() >= tempo.longest {
            return Err(Refused::TooSlow);
        }
        let (fast, span) = tempo.contested;
        if since.elapsed() >= span {
            if lately < fast && held.counted > 0 && bodies.is_waited_for(share) {
                return Err(Refused::Busy);
            }
            (since, lately) = (Instant::now(), 0);
        }
        let until = (since + span).min(began + tempo.longest);
        let Ok(next) = tokio::time::timeout_at(until, incoming.frame()).await else {
            continue;
        };
        let Some(frame) = next else {
            return Ok((body, held));
        };
        let frame = frame.map_err(|error| {
            if corlith_http::pace::is_too_slow(&error) {
                Refused::TooSlow
            } else {
                Refused::Broken
            }
        })?;
        let Ok(part) = frame.into_data() else {
            continue;
        };
        let size = body.len() + part.len();
        if size > limit {
            return Err(Refused::TooLarge(limit));
        }
        let asked = Instant::now();
        if !held.grow_in_time(size * weight).await {
            return Err(Refused::Busy);
        }
        // Waiting for room is not the sender's slowness.
        since += asked.elapsed();
        make_room(&mut body, &part, limit);
        body.extend_from_slice(&part);
        lately += part.len();
        if let Some(check) = is_ticket.take() {
            match search.go_on(&body) {
                Search::Found(sealed) if check(sealed) => {
                    tempo = KNOWN;
                    pace.be_patient();
                }
                Search::GoesOn => is_ticket = Some(check),
                Search::Found(_) | Search::None => {}
            }
        }
    }
}

/// Room in `body` for `part`: a megabyte at a time, not twice what is there.
fn make_room(body: &mut Vec<u8>, part: &Bytes, limit: usize) {
    if body.capacity() - body.len() < part.len() {
        let step = body.len().clamp(16 * 1024, MIB);
        let more = part.len().max(step).min(limit - body.len());
        body.reserve_exact(more);
    }
}

/// Read `incoming` as the body of `request`, JSON as the form it stands for. What is returned is
/// to be kept for as long as the body is; an error is the answer to the visitor. `is_ticket`: for a
/// public form.
pub(super) async fn read<'a>(
    ctx: &'a AppContext,
    client: ClientKey,
    request: &mut PluginRequest,
    (incoming, pace): (Body, Pace),
    is_ticket: Option<IsTicket<'_>>,
) -> Result<Held<'a>, Response> {
    let kind = content_type(&request.headers);
    let is_json = kind.starts_with("application/json");
    let most = ctx.body_limit.min(MOST_OF_ONE);
    let bounds = match request.method.as_str() {
        "GET" | "HEAD" => (0, 1),
        _ if is_json => (MAX_JSON_BYTES.min(most), JSON_WEIGHT),
        _ if kind.starts_with("multipart/form-data") => (most, 1),
        _ => (MAX_TEXT_BYTES.min(most), 1),
    };
    let from = sender(client, &request.principal);
    let bodies = &ctx.plugin_public.bodies;
    let headers = &request.headers;
    let received = receive(bodies, from, headers, incoming, bounds, is_ticket, pace).await;
    let (body, held) = received.map_err(Refused::response)?;
    if !is_json {
        request.body = body;
        return Ok(held);
    }
    match json_form::read(&body) {
        Read::Form(form) => {
            drop(body);
            pass(request, URLENCODED.to_owned(), form.into());
        }
        Read::Other => request.body = body,
        Read::TooLarge => return Err(Refused::TooLarge(bounds.0).response()),
    }
    Ok(held)
}

/// The body of a call of a webhook, within the share of strangers.
pub(super) async fn of_webhook<'a>(
    ctx: &'a AppContext,
    client: ClientKey,
    headers: &[(String, String)],
    incoming: Body,
) -> Result<(Vec<u8>, Held<'a>), Refused> {
    let from = (Share::Strangers, Sender::Client(client));
    let bounds = (super::MAX_WEBHOOK_BYTES, 1);
    let bodies = &ctx.plugin_public.bodies;
    let pace = Pace::default();
    receive(bodies, from, headers, incoming, bounds, None, pace).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stranger(n: u8) -> (Share, Sender) {
        let client = ClientKey::from(Some(std::net::IpAddr::from([10, 0, n, 1])));
        sender(client, &PluginPrincipal::default())
    }

    fn account(id: &str, permissions: &[&str]) -> (Share, Sender) {
        let principal = PluginPrincipal {
            user_id: Some(id.to_owned()),
            permissions: permissions.iter().map(|&one| one.to_owned()).collect(),
        };
        sender(ClientKey::Unknown, &principal)
    }

    #[test]
    fn what_is_held_at_once_has_a_bound_for_each_share_and_each_sender() {
        let bodies = Bodies::default();
        let mut one = bodies.hold(stranger(1));
        assert_eq!(one.grow(8 * MIB), Room::Taken);
        assert_eq!(one.grow(4 * MIB), Room::Taken, "counted once");
        let mut again = bodies.hold(stranger(1));
        assert_eq!(again.grow(FREE), Room::Taken, "an ordinary form");
        assert_eq!(again.grow(8 * MIB), Room::OwnFull);
        let neighbour = ClientKey::from(Some(std::net::IpAddr::from([10, 0, 1, 2])));
        let mut beside = bodies.hold(sender(neighbour, &PluginPrincipal::default()));
        assert_eq!(
            beside.grow(4 * MIB),
            Room::Full,
            "half of the share is its network's"
        );
        drop(beside);
        let mut two = bodies.hold(stranger(2));
        assert_eq!(two.grow(8 * MIB), Room::Taken);
        let mut late = bodies.hold(stranger(3));
        assert_eq!(late.grow(8 * MIB), Room::Full);
        // Each of the others has a share of its own, for one as large as may be.
        let mut held = Vec::new();
        for from in [account("a", &[]), account("b", &[ADMIN_ACCESS])] {
            let mut own = bodies.hold(from);
            assert_eq!(own.grow(MOST_OF_ONE), Room::Taken);
            held.push(own);
        }
        let mut second = bodies.hold(account("c", &["comment.create"]));
        assert_eq!(second.grow(MOST_OF_ONE), Room::Full);
        drop(two);
        assert_eq!(late.grow(8 * MIB), Room::Taken);
        drop((one, again, late, held, second));
        let counted = locked(&bodies.counted);
        assert_eq!(counted.shares, [0; Share::COUNT]);
        assert!(counted.senders.is_empty() && counted.networks.is_empty());
    }

    async fn received(
        bodies: &Bodies,
        from: (Share, Sender),
        body: Body,
        is_ticket: Option<IsTicket<'_>>,
    ) -> Result<usize, Refused> {
        let bounds = (MOST_OF_ONE, 1);
        let got = receive(bodies, from, &[], body, bounds, is_ticket, Pace::default()).await;
        got.map(|(body, _)| body.len())
    }

    /// Bytes at once, then nothing any more.
    fn stalled(size: usize) -> Body {
        let first = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; size]))]);
        let rest = futures::stream::pending();
        Body::from_stream(futures::StreamExt::chain(first, rest))
    }

    /// Forty connections of twenty strangers fill their share and stall, and go on filling it as
    /// room is made: a visitor's form still arrives in the time one waits for room.
    #[tokio::test(start_paused = true)]
    async fn who_stalls_makes_room_for_who_does_not() {
        let bodies = Bodies::default();
        let slow = (0..40).map(|n| {
            let from = stranger(n / 2);
            received(&bodies, from, stalled(6 * MIB), None)
        });
        let slow = futures::future::join_all(slow);
        let form = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let began = Instant::now();
            let body = Body::from(vec![b'x'; 3 * MIB]);
            let size = received(&bodies, stranger(200), body, None).await;
            (size, began.elapsed())
        };
        let (slow, (size, took)) = tokio::join!(slow, form);
        assert_eq!(size, Ok(3 * MIB), "after {took:?}");
        assert!(took <= PATIENCE, "{took:?}");
        assert!(slow.iter().all(|one| one.is_err()));
        // Nobody waits: a stalled body stays until its own time is over.
        let began = Instant::now();
        let alone = received(&bodies, stranger(1), stalled(MIB), None).await;
        assert_eq!(alone, Err(Refused::TooSlow));
        assert_eq!(began.elapsed(), STRANGER.longest);
    }

    /// 3 MiB in parts of 64 KiB, a second and a half apart, with a pause of 12 seconds; a form that
    /// begins with `ticket`.
    fn from_a_train(ticket: &str) -> Body {
        let head =
            format!("--b\r\nContent-Disposition: form-data; name=\"_ticket\"\r\n\r\n{ticket}\r\n");
        let parts = futures::stream::unfold(0_u32, move |n| {
            let head = head.clone();
            async move {
                let pause = if n == 20 { 12_000 } else { 1_500 };
                tokio::time::sleep(Duration::from_millis(pause)).await;
                let part = match n {
                    0 => Bytes::from(head),
                    1..=48 => Bytes::from(vec![b'x'; 64 * 1024]),
                    _ => return None,
                };
                Some((Ok::<_, std::io::Error>(part), n + 1))
            }
        });
        Body::from_stream(parts)
    }

    /// While others wait for room, a form the site drew may pause; one that only says so may not.
    #[tokio::test(start_paused = true)]
    async fn a_ticket_or_an_account_buys_patience() {
        let bodies = Bodies::default();
        for share in [Share::Strangers, Share::Accounts] {
            let is_ticket = || -> Option<IsTicket<'static>> { Some(Box::new(|it| it == "true")) };
            let _wait = Waiting::new(&bodies.waiting[share as usize]);
            if share == Share::Accounts {
                let body = from_a_train("none");
                assert!(
                    received(&bodies, account("a", &[]), body, None)
                        .await
                        .is_ok()
                );
                continue;
            }
            let train = received(&bodies, stranger(1), from_a_train("true"), is_ticket()).await;
            assert!(train.is_ok(), "{train:?}");
            let forged = received(&bodies, stranger(1), from_a_train("forged"), is_ticket()).await;
            assert_eq!(forged, Err(Refused::Busy));
        }
    }

    #[test]
    fn a_growing_body_is_not_copied_into_twice_its_size() {
        let part = Bytes::from(vec![b'x'; FREE]);
        let mut body = Vec::new();
        while body.len() + part.len() <= MOST_OF_ONE {
            make_room(&mut body, &part, MOST_OF_ONE);
            body.extend_from_slice(&part);
            assert!(body.capacity() <= body.len() + MIB);
        }
        assert_eq!(body.capacity(), MOST_OF_ONE);
    }
}
