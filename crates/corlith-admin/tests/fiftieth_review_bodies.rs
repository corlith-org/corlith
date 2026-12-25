//! Fiftieth review, second part (`docs/security/reviews`): bodies of requests to packages' pages.
//! Memory is the whole process's: a test that measures it, or time, runs while no other of this file does
//! ([`TURN`]).

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;

use std::alloc::System;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use cap::Cap;
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, request};
use corlith_kernel::App;
use serde_json::Value;
use tokio::sync::{RwLock, watch};

const MIB: usize = 1024 * 1024;
const APPLY: &str = "/plugins/fairs/apply";
const MULTIPART: &str = "multipart/form-data; boundary=b";
const JSON: &str = "application/json";

/// Held alone by a test that measures memory or time, and by the others together.
static TURN: RwLock<()> = RwLock::const_new(());

async fn site(db: Db) -> App {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    admin(app.context()).await;
    let fairs = common_clerk::package_of("fairs", "fairs", "0.1.0", |manifest| manifest);
    common_clerk::install_and_enable(app.context(), "fairs", &fairs).await;
    app
}

/// A request from `203.0.<n>.113`: each from a network of its own.
fn from(n: u8, method: Method, path: &str, kind: &str, body: Body) -> Request<Body> {
    let mut asked = request(method, path)
        .header("content-type", kind)
        .header("origin", "http://localhost:8080")
        .body(body)
        .expect("a request");
    let address = SocketAddr::from(([203, 0, n, 113], 4_000));
    asked.extensions_mut().insert(ConnectInfo(address));
    asked
}

/// `first` in parts as a network gives them, then nothing until `go` says so, then `last`. What is
/// sent stays allocated and each part is a copy made when it is asked for, so that what is measured
/// is the server's alone.
fn stalling(first: Vec<u8>, last: Vec<u8>, go: watch::Receiver<bool>) -> Body {
    stalling_static(first.leak(), last.leak(), go)
}

fn stalling_static(first: &'static [u8], last: &'static [u8], go: watch::Receiver<bool>) -> Body {
    let first = first
        .chunks(65_536)
        .map(|part| Some(Bytes::copy_from_slice(part)));
    let parts = first.chain([None, Some(Bytes::from_static(last))]);
    let parts = futures::stream::iter(parts);
    Body::from_stream(futures::StreamExt::filter_map(parts, move |part| {
        let mut go = go.clone();
        async move {
            if part.is_none() {
                let _ = go.wait_for(|go| *go).await;
            }
            part.map(Ok::<_, std::io::Error>)
        }
    }))
}

/// What the program has allocated: unlike allocated memory it does not hide what is used again.
#[global_allocator]
static ALLOCATED: Cap<System> = Cap::new(System, usize::MAX);

fn allocated() -> u64 {
    ALLOCATED.allocated() as u64
}

/// Watches how much more memory is in use than when it began.
struct Watched {
    before: u64,
    peak: Arc<AtomicU64>,
    over: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Watched {
    fn begin() -> Self {
        let before = allocated();
        let (peak, over) = (
            Arc::new(AtomicU64::new(before)),
            Arc::new(AtomicBool::new(false)),
        );
        let thread = {
            let (peak, over) = (Arc::clone(&peak), Arc::clone(&over));
            std::thread::spawn(move || {
                while !over.load(Ordering::Relaxed) {
                    peak.fetch_max(allocated(), Ordering::Relaxed);
                    std::thread::sleep(Duration::from_micros(200));
                }
            })
        };
        Self {
            before,
            peak,
            over,
            thread,
        }
    }

    /// In MiB.
    fn end(self) -> u64 {
        self.over.store(true, Ordering::Relaxed);
        self.thread.join().expect("watched");
        (self.peak.load(Ordering::Relaxed) - self.before) / MIB as u64
    }
}

fn file(size: usize) -> Vec<u8> {
    let mut file =
        b"--b\r\nContent-Disposition: form-data; name=\"plan\"; filename=\"a.pdf\"\r\n\r\n"
            .to_vec();
    file.resize(size, b'x');
    file
}

/// BB1: a JSON body within its limit costs what the limit was made for. A list repeats its key for
/// each entry, so key times entries is what is written out.
#[corlith_db::test]
async fn a_long_key_with_a_long_list_costs_no_more_than_other_json(db: Db) {
    let _alone = TURN.write().await;
    let app = site(db).await;
    let mut stranger = TestClient::new(app.router());
    stranger.get("/").await;
    // 100 KB: a fifth of what is allowed, and far from the worst it can do.
    let body = format!("{{\"{}\":[0{}]}}", "k".repeat(10_000), ",0".repeat(45_000));
    let size = body.len();
    let watched = Watched::begin();
    let sent = from(1, Method::POST, "/plugins/fairs/book", JSON, body.into());
    let status = stranger.send_without_xsrf(sent).await.status;
    let more = watched.end();
    println!("{status} for {size} bytes: {more} MiB more");
    assert!(more < 64, "{more} MiB for {size} bytes");
}

/// BB2: a few strangers who send slowly keep the owner from nothing: while they hold and wait for
/// all that strangers may have, the owner is answered as ever. They have to give it up, too, so
/// that another visitor gets in within the time one is let wait.
#[corlith_db::test]
async fn slow_strangers_leave_room_for_the_owner(db: Db) {
    let _with_others = TURN.read().await;
    let app = site(db).await;
    let mut root = login(&app, "root").await;
    let mut visitor = TestClient::new(app.router());
    // The form as it was drawn for each, with a file of 3 MiB: what a package answers with 200.
    let mut forms = Vec::new();
    for (n, client) in [(9, &mut visitor), (10, &mut root)] {
        let mut form = filled(client, n).await;
        form.truncate(3 * MIB);
        form.extend_from_slice(b"\r\n--b--\r\n");
        forms.push(from(n, Method::POST, APPLY, MULTIPART, form.into()));
    }
    let (owners, visitors) = (forms.pop().expect("a form"), forms.pop().expect("a form"));

    let (go, wait) = watch::channel(false);
    let mut slow = Vec::new();
    // Twenty addresses, forty connections: each keeps nearly what one client may.
    for (n, size) in (100..120).flat_map(|n| [(n, 8), (n, 4)]) {
        let mut client = TestClient::new(app.router());
        let first = file(size * MIB - 200_000);
        let body = stalling(first, b"\r\n--b--\r\n".to_vec(), wait.clone());
        slow.push(tokio::spawn(async move {
            let sent = from(n, Method::POST, APPLY, MULTIPART, body);
            client.send_without_xsrf(sent).await.status
        }));
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let began = std::time::Instant::now();
    let status = root.send(owners).await.status;
    let took = began.elapsed();
    println!("the owner: {status} after {took:?}");
    // Nobody had left yet: the owner did not get in on what a stranger gave up.
    let left = slow.iter().filter(|one| one.is_finished()).count();
    assert_eq!((status, left), (StatusCode::OK, 0));

    // They wait for one another, and give up ten seconds after they began to, all at about the
    // same time. A visitor waits ten seconds as well: one who comes now would be let in with a
    // second to spare, and on a busy machine none. This one comes four seconds later.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let began = std::time::Instant::now();
    let status = visitor.send(visitors).await.status;
    println!("a visitor: {status} after {:?}", began.elapsed());
    go.send(true).expect("goes on");
    for one in slow {
        println!("a slow one: {}", one.await.expect("answered"));
    }
    assert_eq!(status, StatusCode::OK, "a visitor is kept out");
}

/// BB3: calls of webhooks count like other bodies, and none may take for ever.
#[corlith_db::test]
async fn slow_calls_of_a_webhook_are_bounded_too(db: Db) {
    let _alone = TURN.write().await;
    let app = site(db).await;
    let (go, wait) = watch::channel(false);
    let mut slow = Vec::new();
    let start = vec![b'x'; MIB - 10].leak();
    let watched = Watched::begin();
    for _ in 0..150 {
        let mut client = TestClient::new(app.router());
        let body = stalling_static(start, b"x", wait.clone());
        slow.push(tokio::spawn(async move {
            let sent = from(1, Method::POST, "/plugins/fairs/paid", "text/plain", body);
            client.send_without_xsrf(sent).await.status
        }));
    }
    tokio::time::sleep(Duration::from_secs(130)).await;
    let waiting = slow.iter().filter(|one| !one.is_finished()).count();
    let more = watched.end();
    println!("{waiting} of 150 still held after 130 s, {more} MiB more");
    go.send(true).expect("goes on");
    for one in slow {
        one.await.expect("answered");
    }
    assert!(waiting < 32, "{waiting} calls of 1 MiB held, {more} MiB");
}

fn find<'a>(value: &'a Value, kind: &str) -> Option<&'a Value> {
    if value["type"] == kind {
        return Some(value);
    }
    match value {
        Value::Array(items) => items.iter().find_map(|item| find(item, kind)),
        Value::Object(map) => map.values().find_map(|item| find(item, kind)),
        _ => None,
    }
}

/// A form as it was drawn for `client`, with its answer and a file, up to the end of the file.
async fn filled(client: &mut TestClient, n: u8) -> Vec<u8> {
    let asked = from(n, Method::GET, APPLY, "text/plain", Body::empty());
    let shown = Value::Object(client.send(asked).await.page().props);
    let drawn = find(&shown, "form").expect("a form");
    let words = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let asked = &drawn["challenge"];
    let question = asked["question"].as_str().expect("a question");
    let sum: usize = question
        .split(|c: char| !c.is_alphabetic())
        .filter_map(|word| words.iter().position(|known| *known == word))
        .map(|at| at + 1)
        .sum();
    let sum = sum.to_string();
    let mut whole = Vec::new();
    for (field, value) in [
        ("_ticket", drawn["ticket"].as_str().expect("a ticket")),
        ("trade", "Pears"),
        ("_challenge", asked["token"].as_str().expect("a token")),
        ("_answer", &sum),
    ] {
        whole.extend_from_slice(
            format!("--b\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    whole.extend_from_slice(
        b"--b\r\nContent-Disposition: form-data; name=\"plan\"; filename=\"a.txt\"\r\n\r\n",
    );
    whole.resize(8 * MIB - 200, b'x');
    whole
}

async fn four_at_once(db: Db, announced: bool) -> u64 {
    let app = site(db).await;
    let (go, wait) = watch::channel(false);
    let mut forms = Vec::new();
    for n in 1..=4 {
        let mut client = TestClient::new(app.router());
        let form = filled(&mut client, n).await;
        forms.push((n, client, form));
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    let mut forms_ready = Vec::new();
    for (n, client, form) in forms {
        let last = b"\r\n--b--\r\n".to_vec();
        let size = form.len() + last.len();
        forms_ready.push((n, client, stalling(form, last, wait.clone()), size));
    }
    // Four processors, as a server has them: the copies of all four can meet.
    let server = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_stack_size(16 * MIB)
        .enable_all()
        .build()
        .expect("a runtime");
    let watched = Watched::begin();
    let mut sent = Vec::new();
    for (n, mut client, body, size) in forms_ready {
        let mut asked = from(n, Method::POST, APPLY, MULTIPART, body);
        if announced {
            asked.headers_mut().insert("content-length", size.into());
        }
        sent.push(server.spawn(async move { client.send_without_xsrf(asked).await.status }));
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    go.send(true).expect("goes on");
    let mut said = Vec::new();
    for one in sent {
        said.push(one.await.expect("answered"));
    }
    let more = watched.end();
    server.shutdown_background();
    println!("four at once, announced {announced}: {said:?}, {more} MiB more");
    more
}

/// Measures (no finding if it holds): four files of 8 MiB at once.
#[corlith_db::test]
#[ignore = "a measurement; run it alone"]
async fn four_files_at_once_take_what_was_calculated(db: Db) {
    let _alone = TURN.write().await;
    let more = four_at_once(db, true).await;
    assert!(more < 128, "{more} MiB");
}

/// The same without a length: the buffer doubles as it fills.
#[corlith_db::test]
#[ignore = "a measurement; run it alone"]
async fn four_files_without_a_length_take_little_more(db: Db) {
    let _alone = TURN.write().await;
    let more = four_at_once(db, false).await;
    assert!(more < 160, "{more} MiB");
}

/// The status of `asked`, answered on a thread with the stack a server's has. Here without
/// optimisation, which takes several times what a release build does. An overflow would end the
/// program, and the test with it. `BODY_STACK_KIB` measures with another size.
async fn on_a_servers_stack(mut client: TestClient, asked: Request<Body>) -> StatusCode {
    let kib = std::env::var("BODY_STACK_KIB").ok();
    let kib = kib.map_or(2_048, |kib| kib.parse().expect("a number"));
    let server = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_stack_size(kib * 1024)
        .enable_all()
        .build()
        .expect("a runtime");
    let status = server
        .spawn(async move { client.send_without_xsrf(asked).await.status })
        .await
        .expect("answered");
    server.shutdown_background();
    println!("{status} with {kib} KiB");
    status
}

/// BB4: what an accepted file goes through fits, with room.
#[corlith_db::test]
async fn an_accepted_file_fits_the_stack_of_a_server(db: Db) {
    let _with_others = TURN.read().await;
    let app = site(db).await;
    let mut client = TestClient::new(app.router());
    let mut form = filled(&mut client, 1).await;
    form.extend_from_slice(b"\r\n--b--\r\n");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let asked = from(1, Method::POST, APPLY, MULTIPART, form.into());
    assert_eq!(on_a_servers_stack(client, asked).await, StatusCode::OK);
}

/// So does the page where people sign in, the first one an owner opens.
#[corlith_db::test]
async fn the_sign_in_page_fits_the_stack_of_a_server(db: Db) {
    let _with_others = TURN.read().await;
    let app = site(db).await;
    let client = TestClient::new(app.router());
    let asked = from(1, Method::GET, "/login", "text/plain", Body::empty());
    assert_eq!(on_a_servers_stack(client, asked).await, StatusCode::OK);
}

/// Holds: a page that is asked for, however it is asked, reads no body; nor does an unknown one.
#[corlith_db::test]
async fn no_other_method_reads_a_body(db: Db) {
    let _with_others = TURN.read().await;
    let app = site(db).await;
    let mut stranger = visitor(&app).await;
    for method in ["GET", "HEAD", "OPTIONS", "TRACE", "PUT", "DELETE", "PATCH"] {
        for path in [APPLY, "/plugins/nosuch/x", "/plugins/fairs/office/x"] {
            let read = Arc::new(AtomicU64::new(0));
            let counted = Arc::clone(&read);
            let parts = futures::stream::iter((0..64).map(move |_| {
                counted.fetch_add(1, Ordering::Relaxed);
                Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 65_536]))
            }));
            let method = Method::from_bytes(method.as_bytes()).expect("a method");
            let mut sent = from(1, method.clone(), path, MULTIPART, Body::from_stream(parts));
            sent.headers_mut()
                .insert("x-http-method-override", "POST".parse().expect("a value"));
            let status = stranger.send(sent).await.status;
            let read = read.load(Ordering::Relaxed);
            println!("{method} {path}: {status}, {read} parts read");
            assert!(read <= 1, "{method} {path}: {read}");
        }
    }
}

/// BB6: looking for a ticket costs about the size of what arrived, however small the pieces.
#[corlith_db::test]
async fn a_body_in_small_pieces_costs_no_more_than_in_large_ones(db: Db) {
    let _alone = TURN.write().await;
    let app = site(db).await;
    let mut took = Vec::new();
    for (n, piece) in [(1, 65_536), (2, 8)] {
        let mut client = TestClient::new(app.router());
        let whole = file(250_000).leak();
        let parts = whole
            .chunks(piece)
            .map(|part| Ok::<_, std::io::Error>(Bytes::from_static(part)));
        let body = Body::from_stream(futures::stream::iter(parts));
        let began = std::time::Instant::now();
        let sent = from(n, Method::POST, APPLY, MULTIPART, body);
        let status = client.send_without_xsrf(sent).await.status;
        println!("{status} in pieces of {piece}: {:?}", began.elapsed());
        took.push(began.elapsed());
    }
    assert!(took[1] < took[0] + Duration::from_secs(2), "{took:?}");
}

/// Holds: the administration's own route has its share while strangers stall. The body was taken and
/// looked into, or it could not be refused for the ticket it lacks.
#[corlith_db::test]
async fn an_administration_route_is_reached_while_strangers_stall(db: Db) {
    let _with_others = TURN.read().await;
    let app = site(db).await;
    let mut root = login(&app, "root").await;
    let (go, wait) = watch::channel(false);
    let slow: Vec<_> = [(1, 8), (1, 4), (2, 8), (2, 4)]
        .into_iter()
        .map(|(n, size)| {
            let mut client = TestClient::new(app.router());
            let last = b"\r\n--b--\r\n".to_vec();
            let body = stalling(file(size * MIB - 200_000), last, wait.clone());
            let sent = from(n, Method::POST, APPLY, MULTIPART, body);
            tokio::spawn(async move { client.send_without_xsrf(sent).await.status })
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut body = file(200_000);
    body.extend_from_slice(b"\r\n--b--\r\n");
    let began = std::time::Instant::now();
    let office = "/plugins/fairs/office/x";
    let sent = from(10, Method::POST, office, MULTIPART, body.into());
    assert_eq!(root.send(sent).await.status, StatusCode::SEE_OTHER);
    assert!(began.elapsed() < Duration::from_secs(2), "it did not wait");
    let errors = &root.get("/admin").await.page().props["errors"];
    let refused = "it does not come from a page you opened here";
    assert!(errors.to_string().contains(refused), "{errors}");
    go.send(true).expect("goes on");
    for one in slow {
        one.await.expect("answered");
    }
}
