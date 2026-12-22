//! What a request to a plugin's page may cost before anybody asked whether it may be made: the
//! route and the permission come first, then a body, within bounds.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use corlith_db::Db;
use corlith_http::testing::{TestClient, inertia, request};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};
use corlith_plugin::{Package, generate_keypair};
use ed25519_dalek::SigningKey;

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

fn resident() -> u64 {
    let told = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    let told = String::from_utf8_lossy(&told.stdout);
    told.trim().parse::<u64>().expect("a number") * 1024
}

/// The answer to `request`, and how much more memory was in use meanwhile, at most.
async fn costs(client: &mut TestClient, request: Request<Body>) -> (StatusCode, u64) {
    let before = resident();
    let peak = Arc::new(AtomicU64::new(before));
    let over = Arc::new(AtomicBool::new(false));
    let watch = {
        let (peak, over) = (Arc::clone(&peak), Arc::clone(&over));
        std::thread::spawn(move || {
            while !over.load(Ordering::Relaxed) {
                peak.fetch_max(resident(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    };
    let answer = client.send_without_xsrf(request).await;
    over.store(true, Ordering::Relaxed);
    watch.join().expect("watched");
    (answer.status, peak.load(Ordering::Relaxed) - before)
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
        builder.settings(|settings| settings.plugins.trusted_keys = vec![public])
    })
    .await;
    let ctx = app.context();
    let mut stranger = TestClient::new(app.router());
    stranger.get("/").await;
    let body = zeros(2 * MIB);
    let size = body.len() as u64;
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
    let small = root.send(post(br#"{"name":"Ada"}"#.to_vec(), JSON, version));
    assert_eq!(small.await.status, StatusCode::OK);
    let form = [b"name=Ada&rest=".as_slice(), &vec![b'x'; MIB]].concat();
    let form = root.send(post(form, "application/x-www-form-urlencoded", version));
    // Passed on; what the guest makes of so much is its own matter.
    assert_ne!(form.await.status, StatusCode::PAYLOAD_TOO_LARGE);
    // A page is asked for without a body.
    let asked = json(Method::GET, "/plugins/hello/", b"{}".to_vec());
    assert_eq!(root.send(asked).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(root.get("/plugins/hello/").await.status, StatusCode::OK);
}
