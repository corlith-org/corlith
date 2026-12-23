//! What a request to a plugin's page may cost before anybody asked whether it may be made: the
//! route and the permission come first, then a body, within bounds.

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;

use std::alloc::System;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use cap::Cap;
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, inertia, request, request as request_of};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

const MIB: usize = 1024 * 1024;

/// `{"a":[0,0,…]}` of about `size` bytes: the JSON that takes the most memory once read.
fn zeros(size: usize) -> Vec<u8> {
    let mut body = br#"{"a":[0"#.to_vec();
    while body.len() < size - 100 {
        body.extend_from_slice(b",0");
    }
    body.extend_from_slice(b"]}");
    body
}

fn json(method: Method, path: &str, body: Vec<u8>) -> Request<Body> {
    request(method, path)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .expect("a request")
}

/// The answer to `request`, and how much more memory was in use meanwhile, at most: exact where
/// it was the most the process ever had, else the most seen by looking all the time (installing a
/// package took more than a request may).
async fn costs(client: &mut TestClient, request: Request<Body>) -> (StatusCode, usize) {
    let (base, record) = (ALLOCATOR.allocated(), ALLOCATOR.max_allocated());
    let over = Arc::new(AtomicBool::new(false));
    let watch = {
        let over = Arc::clone(&over);
        std::thread::spawn(move || {
            let mut most = base;
            while !over.load(Ordering::Relaxed) {
                most = most.max(ALLOCATOR.allocated());
                std::thread::sleep(Duration::from_micros(100));
            }
            most
        })
    };
    let answer = client.send_without_xsrf(request).await;
    over.store(true, Ordering::Relaxed);
    let seen = watch.join().expect("watched");
    let most = match ALLOCATOR.max_allocated() {
        most if most > record => most,
        _ => seen,
    };
    (answer.status, most.saturating_sub(base))
}

fn find<'a>(value: &'a serde_json::Value, kind: &str) -> Option<&'a serde_json::Value> {
    if value["type"] == kind {
        return Some(value);
    }
    match value {
        serde_json::Value::Array(items) => items.iter().find_map(|item| find(item, kind)),
        serde_json::Value::Object(map) => map.values().find_map(|item| find(item, kind)),
        _ => None,
    }
}

async fn hello(ctx: &AppContext, key: &SigningKey) {
    let manifest = std::fs::read(corlith_plugin::testing::examples_dir().join("hello/plugin.toml"));
    let guest = corlith_plugin::testing::example_guest("hello");
    let guest = guest.unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.expect("a manifest"), guest).expect("a package");
    package.sign(key);
    let archive = package.to_archive().expect("an archive");
    let operator = Actor::testing_operator();
    governance::plugins::install(ctx, &operator, &archive)
        .await
        .expect("installed");
    let review = ctx.plugins.review(&name("hello")).await.expect("a review");
    let granted = ["log", "kv"].map(|one| one.parse().expect("a capability"));
    let granted = granted.into_iter().collect();
    let digest = &review.consent_sha256;
    governance::plugins::enable(ctx, &operator, None, &name("hello"), granted, digest, &[])
        .await
        .expect("enabled");
}

// One test: memory is the whole process's.
#[corlith_db::test]
async fn a_body_is_read_only_for_who_may_send_it_and_within_bounds(db: Db) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(|settings| {
            settings.plugins.trusted_keys = vec![public];
            settings.plugins.allow_unsigned = true;
        })
    })
    .await;
    let ctx = app.context();
    let mut stranger = TestClient::new(app.router());
    stranger.get("/").await;
    // The review's own (fiftieth, BA1): about 330 MiB before.
    let body = zeros(8 * MIB);
    let size = body.len();
    let request = json(Method::GET, "/plugins/nosuch/x", body);
    let (status, more) = costs(&mut stranger, request).await;
    println!("{status} for {size} bytes: {} MiB more", more / 1_048_576);
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(more < size * 5, "{} MiB more", more / 1_048_576);

    hello(ctx, &key).await;
    admin(ctx).await;
    let mut root = login(&app, "root").await;
    // Who may not is told so, whatever they sent.
    let mut anonymous = visitor(&app).await;
    let post = |body: Vec<u8>, kind: &str, version: Option<&str>| {
        inertia(Method::POST, "/plugins/hello/greet", version)
            .header("content-type", kind)
            .body(Body::from(body))
            .expect("a request")
    };
    const JSON: &str = "application/json";
    let version = anonymous.version().map(str::to_owned);
    let sent = anonymous.send(post(zeros(3 * MIB), JSON, version.as_deref()));
    assert_redirect(&sent.await, 302, "/login");
    // Who may, within bounds.
    let version = root.version().map(str::to_owned);
    let version = version.as_deref();
    let large = root.send(post(zeros(MIB), JSON, version)).await;
    assert_eq!(large.status, StatusCode::PAYLOAD_TOO_LARGE);
    // With the ticket its form was drawn with: without one it would be refused once read.
    let shown = serde_json::Value::Object(root.get("/plugins/hello/").await.page().props);
    let ticket = &find(&shown, "form").expect("a form")["ticket"];
    let small = serde_json::json!({ "name": "Ada", "_ticket": ticket });
    let small = root.send(post(small.to_string().into_bytes(), JSON, version));
    assert_eq!(small.await.status, StatusCode::OK);
    let form = [b"name=Ada&rest=".as_slice(), &vec![b'x'; MIB]].concat();
    let form = root.send(post(form, "application/x-www-form-urlencoded", version));
    // Passed on; what the guest makes of so much is its own matter.
    assert_ne!(form.await.status, StatusCode::PAYLOAD_TOO_LARGE);
    // A page is asked for without a body.
    let asked = json(Method::GET, "/plugins/hello/", b"{}".to_vec());
    assert_eq!(root.send(asked).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(root.get("/plugins/hello/").await.status, StatusCode::OK);

    // A visitor's form with a file: a few copies, and only so many at once.
    let fairs = common_clerk::package_of("fairs", "fairs", "0.1.0", |manifest| manifest);
    common_clerk::install_and_enable(ctx, "fairs", &fairs).await;
    let form = |body: Body| {
        request_of(Method::POST, "/plugins/fairs/apply")
            .header("content-type", "multipart/form-data; boundary=b")
            .header("origin", "http://localhost:8080")
            .body(body)
            .expect("a request")
    };
    let mut file =
        b"--b\r\nContent-Disposition: form-data; name=\"plan\"; filename=\"a.pdf\"\r\n\r\n"
            .to_vec();
    file.resize(8 * MIB - 100, b'x');
    file.extend_from_slice(b"\r\n--b--\r\n");
    let size = file.len();
    let (status, more) = costs(&mut stranger, form(Body::from(file.clone()))).await;
    println!(
        "{status} for a form of {size} bytes: {} MiB more",
        more / 1_048_576
    );
    assert_eq!(status, StatusCode::FORBIDDEN, "it has no ticket");
    assert!(more < size * 7 / 2, "{} MiB more", more / 1_048_576);
    // A form as it was drawn, with a file as large as fits: what reading, checking and holding it
    // take, which four at once may take together.
    let shown = stranger.get("/plugins/fairs/apply").await.page();
    let shown = serde_json::Value::Object(shown.props);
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
    whole.resize(8 * MIB - 100, b'x');
    whole.extend_from_slice(b"\r\n--b--\r\n");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (status, more) = costs(&mut stranger, form(Body::from(whole))).await;
    println!(
        "{status} for a file of {size} bytes: {} MiB more",
        more / 1_048_576
    );
    assert_eq!(status, StatusCode::OK, "it arrived");
    assert!(more < size * 6, "{} MiB more", more / 1_048_576);
    // One that never ends, from the same address.
    let (first, rest) = tokio::sync::oneshot::channel::<()>();
    let start = axum::body::Bytes::from(file.clone());
    let stalled = futures::stream::unfold((Some(start), rest), |(start, rest)| async move {
        match start {
            Some(start) => Some((Ok::<_, std::io::Error>(start), (None, rest))),
            None => {
                let _ = rest.await;
                None
            }
        }
    });
    let mut slow = TestClient::new(app.router());
    let slow = tokio::spawn(async move {
        let request = form(Body::from_stream(stalled));
        slow.send_without_xsrf(request).await.status
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let full = stranger
        .send_without_xsrf(form(Body::from(file.clone())))
        .await;
    assert_eq!(full.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(full.header("retry-after"), Some("10"));
    assert!(full.text().contains("10 seconds"), "{}", full.text());
    let small = stranger
        .send_without_xsrf(form(Body::from("--b--\r\n")))
        .await;
    assert_eq!(small.status, StatusCode::FORBIDDEN, "still read");
    first.send(()).expect("goes on");
    assert_eq!(slow.await.expect("answered"), StatusCode::FORBIDDEN);
    let again = stranger.send_without_xsrf(form(Body::from(file))).await;
    assert_eq!(again.status, StatusCode::FORBIDDEN, "there is room again");
}
