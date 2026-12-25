//! What packages do with visitors (interface 0.3), through the whole application and a real
//! guest, `desk` (`examples/plugins`): uploads and their holding area, the form challenge, guest
//! identities and file grants — with the forged, expired, replayed and other-package cases.
//!
//! The site serves no public route of a package yet where this was written, so a module of the
//! test does what whoever serves them must: [`plugin_visitors::admit`], then the package.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{Method, Request, StatusCode};
use corlith_cache::ManualClock;
use corlith_core::{Error, Identifier, ValidationErrors};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_http::HttpError;
use corlith_http::testing::{TestClient, TestResponse, json_request};

use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::disable;
use corlith_kernel::plugin_personal::{
    Left, PersonalData, Unreached, Why, erase, erase_within, export,
};
use corlith_kernel::plugin_visitors::challenge::{self, Challenge};
use corlith_kernel::plugin_visitors::uploads::{self, MAX_CLIENT_FILES, Sent};
use corlith_kernel::plugin_visitors::{self, Submission, admit};
use corlith_kernel::routes::Routes;
use corlith_kernel::{App, AppBuilder, AppContext, Module};
use corlith_plugin::ui::Input;
use corlith_plugin::{PluginPrincipal, PluginRequest};
use serde_json::{Value, json};

mod common;
#[path = "../../corlith-kernel/tests/common_clerk/mod.rs"]
mod common_clerk;
use common::{login, user};
use common_clerk::{id, install_and_enable, package_of};

/// Names and bytes.
type Files<'a> = Vec<(&'a str, &'a [u8])>;

const FORM: &str = "the form";
const PDF: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n";

/// Serves the public routes of packages as the site does.
#[derive(Debug)]
struct Front;

impl Module for Front {
    fn name(&self) -> &'static str {
        "front"
    }

    fn version(&self) -> &'static str {
        "0.0.0"
    }

    fn routes(&self) -> Routes {
        Routes::new()
            .get("/front/{plugin}/{path}", look)
            .post("/front/{plugin}/{path}", send)
            .get("/front/{plugin}/{path}/challenge", draw)
            .post("/front/{plugin}/{path}/files", files)
    }
}

type Answer<T> = Result<T, HttpError>;

async fn ask(
    ctx: &AppContext,
    principal: &corlith_kernel::Principal,
    (plugin, path): (String, String),
    method: Method,
    body: &Value,
) -> Answer<Json<Value>> {
    let request = PluginRequest {
        method: method.to_string(),
        path,
        body: body.to_string().into_bytes(),
        principal: PluginPrincipal {
            user_id: principal.user_id().map(|id| id.to_string()),
            ..PluginPrincipal::default()
        },
        ..PluginRequest::default()
    };
    let plugin = Identifier::new(plugin)?;
    let answer = ctx.plugins.handle_public_request(&plugin, request).await?;
    Ok(Json(
        serde_json::from_slice(&answer.body).map_err(Error::internal)?,
    ))
}

async fn look(
    State(ctx): State<AppContext>,
    principal: corlith_kernel::Principal,
    Path(to): Path<(String, String)>,
) -> Answer<Json<Value>> {
    ask(&ctx, &principal, to, Method::GET, &Value::Null).await
}

/// `{"values": {…}, "skip": <do not ask whether it may pass>, …the body for the package}`.
async fn send(
    State(ctx): State<AppContext>,
    principal: corlith_kernel::Principal,
    Path(to): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Answer<Json<Value>> {
    let values: Vec<(String, String)> = body["values"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned()))
        .collect();
    let sent = Submission {
        path: &to.1,
        form: body["form"].as_str().unwrap_or(FORM),
        values: &values,
    };
    if body["skip"] != json!(true)
        && let Some(message) = admit(&ctx, &Identifier::new(to.0.as_str())?, &sent).await?
    {
        return Ok(Json(json!({ "again": message.id })));
    }
    ask(&ctx, &principal, to, Method::POST, &body).await
}

async fn draw(
    State(ctx): State<AppContext>,
    Path((plugin, path)): Path<(String, String)>,
) -> Answer<Json<Value>> {
    let plugin = Identifier::new(plugin)?;
    let challenge = challenge::ask(&ctx, &plugin, &path, FORM).await?;
    let work = challenge.as_ref().map(challenge::work);
    Ok(Json(json!({ "challenge": challenge, "work": work })))
}

/// `[{"name", "bytes"}, …]`, for a form that takes up to two files.
async fn files(
    State(ctx): State<AppContext>,
    Path((plugin, path)): Path<(String, String)>,
    Json(body): Json<Vec<(String, Vec<u8>)>>,
) -> Answer<Json<Value>> {
    let input = Input::File {
        accept: ["pdf", "txt", "png", "svg", "docx", "exe", "html", "json"]
            .map(str::to_owned)
            .to_vec(),
        max_bytes: 5_000,
        max_files: 2,
    };
    let files = body
        .into_iter()
        .map(|(name, bytes)| Sent { name, bytes })
        .collect();
    let from = if path == "manage" {
        uploads::From::Administration
    } else {
        uploads::From::Visitors
    };
    let held = uploads::hold(&ctx, &Identifier::new(plugin)?, "cv", &input, files, from).await;
    Ok(Json(match held {
        Ok(held) => json!({ "ok": held }),
        Err(Error::Validation(errors)) => json!({ "refused": fields(&errors) }),
        Err(error) => return Err(error.into()),
    }))
}

fn fields(errors: &ValidationErrors) -> Vec<String> {
    errors.iter().map(|(field, _)| field.to_string()).collect()
}

async fn site(db: Db) -> (App, Arc<ManualClock>) {
    let clock = ManualClock::fixed();
    let app = common::app_with(db, |builder: AppBuilder| {
        builder
            .module(Front)
            .clock(clock.clone())
            .settings(|settings| {
                settings.plugins.allow_unsigned = true;
                settings.plugins.call_timeout_ms = 60_000;
            })
    })
    .await;
    (app, clock)
}

/// The desk, as package `name`.
async fn desk(ctx: &AppContext, name: &str, adjust: impl Fn(String) -> String) {
    let package = package_of("desk", name, "1.0.0", adjust);
    install_and_enable(ctx, name, &package).await;
}

async fn visitor(app: &App) -> TestClient {
    common::visitor(app).await
}

async fn post(client: &mut TestClient, path: &str, body: &Value) -> TestResponse {
    client.post_json(&format!("/front/{path}"), body).await
}

async fn done(client: &mut TestClient, desk: &str, call: Value) -> Value {
    let response = post(client, &format!("{desk}/call"), &call).await;
    let mut answer = response.json();
    assert!(answer.get("ok").is_some(), "{call}: {answer}");
    answer["ok"].take()
}

async fn refused(client: &mut TestClient, desk: &str, call: Value) -> String {
    let answer = post(client, &format!("{desk}/call"), &call).await.json();
    let code = answer["error"].as_str();
    code.unwrap_or_else(|| panic!("{call} was not refused: {answer}"))
        .to_owned()
}

async fn upload(client: &mut TestClient, desk: &str, files: &[(&str, &[u8])]) -> Value {
    post(client, &format!("{desk}/send/files"), &json!(files))
        .await
        .json()
}

async fn uploaded(client: &mut TestClient, desk: &str) -> String {
    let held = upload(client, desk, &[("My CV.pdf", PDF)]).await;
    held["ok"][0]["id"].as_str().expect("held").to_owned()
}

async fn rows(ctx: &AppContext, table: &'static str) -> i64 {
    let count = Query::select()
        .expr(Func::count(Expr::val(1)))
        .from(table)
        .to_owned();
    let (rows,): (i64,) = ctx.db.fetch_one(&count).await.expect("counts");
    rows
}

#[corlith_db::test]
async fn an_upload_is_held_for_its_package_alone_and_served_nowhere(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let file = uploaded(&mut client, "desk").await;
    let info = json!({ "do": "info", "id": file });
    assert_eq!(
        done(&mut client, "desk", info.clone()).await,
        json!({ "id": file, "name": "My CV.pdf", "media_type": "application/pdf",
                "bytes": PDF.len(), "kept": false })
    );
    let read = |offset: usize, length: usize| json!({ "do": "read", "id": file, "offset": offset, "length": length });
    assert_eq!(done(&mut client, "desk", read(5, 3)).await, json!(b"1.7"));
    assert_eq!(
        done(&mut client, "desk", read(PDF.len(), 9)).await,
        json!([])
    );
    assert_eq!(done(&mut client, "desk", read(0, 9_999)).await, json!(PDF));
    assert_eq!(refused(&mut client, "desk", read(0, 0)).await, "invalid");

    // Another package has the id and gets nothing for it, whatever it asks.
    for call in [
        info.clone(),
        read(0, 9),
        json!({ "do": "keep", "id": file }),
        json!({ "do": "promote", "id": file, "file": { "name": "a.pdf" } }),
    ] {
        assert_eq!(refused(&mut client, "other", call).await, "not_found");
    }
    let delete = json!({ "do": "delete", "id": file });
    assert_eq!(done(&mut client, "other", delete).await, json!(false));

    // No address shows it: it is no file of the library and has no route.
    assert_eq!(rows(ctx, "files").await, 0);
    common::admin(ctx).await;
    let mut admin = login(&app, "root").await;
    for path in [
        format!("/files/{file}"),
        format!("/files/granted/{file}"),
        format!("/files/holding/{file}"),
        format!("/holding/{file}"),
        format!("/plugins/desk/uploads/{file}"),
    ] {
        for client in [&mut client, &mut admin] {
            let status = client.get(&path).await.status;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
    }
    // Its package's administration may answer with it: always a download, whatever it is.
    let given = uploads::download(ctx, &id("desk"), &file)
        .await
        .expect("given");
    let header = |name: &str| given.headers()[name].to_str().expect("text").to_owned();
    assert!(header("content-disposition").starts_with("attachment;"));
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert!(header("content-security-policy").contains("sandbox"));
    assert!(uploads::download(ctx, &id("other"), &file).await.is_err());

    // Accepted: through the library's own upload, and out of the holding area.
    let promote =
        json!({ "do": "promote", "id": file, "file": { "name": "cv.pdf", "private": true } });
    let item = done(&mut client, "desk", promote).await;
    assert_eq!(item["mime"], "application/pdf");
    assert_eq!(rows(ctx, "files").await, 1);
    assert_eq!(rows(ctx, "plugin_uploads").await, 0);
    assert_eq!(refused(&mut client, "desk", info).await, "not_found");
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A 2 × 2 PNG that says where it was taken: an EXIF block with a GPS reference.
fn picture_with_place() -> Vec<u8> {
    let shade = 128;
    use std::io::Write;
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&typed);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    };
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = [0, shade, shade, shade, shade, shade, shade];
    zlib.write_all(&[row, row].concat()).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    let gps = b"MM\0\x2A\0\0\0\x08\0\x01\x88\x25\0\x04\0\0\0\x01\0\0\0\x1A\0\0\0\0\
                \0\x01\0\x01\0\x02\0\0\0\x02N\0\0\0\0\0\0\0";
    chunk(&mut out, b"eXIf", gps);
    chunk(&mut out, b"tEXt", b"Location\x0052.5N 13.4E");
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[corlith_db::test]
async fn what_is_uploaded_is_what_the_form_takes_and_what_it_says(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let large = [PDF, &[b' '; 5_000]].concat();
    let page = b"<!doctype html><script>alert(1)</script>".as_slice();
    let picture = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
    let photo = picture_with_place();
    let cases: [(&str, Files<'_>); 18] = [
        ("data, from a visitor", vec![("a.json", b"{}")]),
        (
            "too many",
            vec![("a.pdf", PDF), ("b.pdf", PDF), ("c.pdf", PDF)],
        ),
        ("too large", vec![("a.pdf", &large)]),
        ("another type", vec![("a.zip", b"PK\x03\x04")]),
        ("no type", vec![("a", PDF)]),
        ("empty", vec![("a.pdf", b"")]),
        ("not what its name says", vec![("a.pdf", b"just text")]),
        ("a page that says it is text", vec![("a.txt", page)]),
        ("a page, even where asked for", vec![("a.html", page)]),
        ("a program", vec![("a.exe", b"MZ\x90\x00\x03\x00\x00\x00")]),
        ("a picture with a script", vec![("a.svg", picture)]),
        ("a page as a picture", vec![("a.png", page)]),
        ("a drawing as a picture", vec![("a.png", picture)]),
        ("a drawing as a text", vec![("a.txt", picture)]),
        ("a script as a text", vec![("a.txt", b"#!/bin/sh\nrm -r x")]),
        (
            "a program as a document",
            vec![("a.pdf", b"MZ\x90\x00\x03\x00")],
        ),
        ("a picture as a document", vec![("a.pdf", &photo)]),
        ("one of two", vec![("a.pdf", PDF), ("b.pdf", page)]),
    ];
    for (what, files) in cases {
        let answer = upload(&mut client, "desk", &files).await;
        assert_eq!(answer, json!({ "refused": ["cv"] }), "{what}");
        assert_eq!(rows(ctx, "plugin_uploads").await, 0, "{what}");
    }
    // A picture is held as a picture, without the place it was taken at.
    let held = upload(&mut client, "desk", &[("a.png", &photo)]).await;
    let file = &held["ok"][0];
    let read = json!({ "do": "read", "id": file["id"], "offset": 0, "length": 5_000 });
    let kept: Vec<u8> =
        serde_json::from_value(done(&mut client, "desk", read).await).expect("bytes");
    assert_eq!(json!(kept.len()), file["bytes"]);
    let has = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|part| part == what);
    assert!(kept.starts_with(b"\x89PNG") && has(&photo, b"eXIf") && has(&photo, b"52.5N"));
    assert!(!has(&kept, b"eXIf") && !has(&kept, b"52.5N"));

    // A name is only ever a name.
    let held = upload(&mut client, "desk", &[("../../etc/x\n.pdf", PDF)]).await;
    let name = held["ok"][0]["name"].as_str().expect("a name");
    assert!(!name.contains(['/', '\n']), "{name:?}");

    // So many of one visitor a day.
    let mut held = 2;
    while held < MAX_CLIENT_FILES - 1 {
        let answer = upload(&mut client, "desk", &[("a.pdf", PDF), ("b.pdf", PDF)]).await;
        assert!(answer.get("ok").is_some(), "{answer}");
        held += 2;
    }
    let two = upload(&mut client, "desk", &[("a.pdf", PDF), ("b.pdf", PDF)]).await;
    assert_eq!(two, json!({ "refused": ["cv"] }));
}

#[corlith_db::test]
async fn an_upload_is_gone_after_a_day_unless_it_is_kept(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let (kept, left) = (
        uploaded(&mut client, "desk").await,
        uploaded(&mut client, "desk").await,
    );
    done(&mut client, "desk", json!({ "do": "keep", "id": kept })).await;
    clock.advance(Duration::from_secs(24 * 3_600 + 1));
    // Before any job ran.
    for call in ["info", "keep"] {
        let call = json!({ "do": call, "id": left });
        assert_eq!(refused(&mut client, "desk", call).await, "not_found");
    }
    plugin_visitors::prune(ctx).await.expect("prunes");
    assert_eq!(rows(ctx, "plugin_uploads").await, 1);
    let read = json!({ "do": "read", "id": kept, "offset": 0, "length": 4 });
    assert_eq!(
        done(&mut client, "desk", read.clone()).await,
        json!(b"%PDF")
    );
    // An uninstalled package's go, kept or not.
    common_clerk::remove(ctx, "desk").await;
    assert!(uploads::download(ctx, &id("desk"), &kept).await.is_err());
    plugin_visitors::prune(ctx).await.expect("prunes");
    assert_eq!(rows(ctx, "plugin_uploads").await, 0);
}

async fn drawn(client: &mut TestClient, to: &str) -> (Challenge, Value) {
    let answer = client.get(&format!("/front/{to}/challenge")).await.json();
    let challenge = answer["challenge"].clone();
    (
        Challenge {
            token: challenge["token"].as_str().expect("a token").to_owned(),
            question: challenge["question"]
                .as_str()
                .expect("a question")
                .to_owned(),
            hint: String::new(),
            work: challenge::Work {
                salt: String::new(),
                bits: 0,
            },
            fields: challenge::Fields {
                token: "",
                answer: "",
                work: "",
            },
        },
        answer["work"].clone(),
    )
}

/// The answer as a person gives it.
fn solved(question: &str) -> String {
    let words = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    let sum: usize = question
        .split(|c: char| !c.is_alphabetic())
        .filter_map(|word| words.iter().position(|known| *known == word))
        .map(|at| at + 1)
        .sum();
    sum.to_string()
}

#[corlith_db::test]
async fn a_challenge_is_met_by_a_person_or_a_browser_once(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let met = json!({ "ok": "sent" });
    let again = json!({ "again": "kernel-plugin-challenge-again" });
    let wrong = json!({ "again": "kernel-plugin-challenge-wrong" });

    // Without scripts: the question, in words, answered in an ordinary field.
    let (asked, _) = drawn(&mut client, "desk/send").await;
    let answer =
        json!({ "values": { "_challenge": asked.token, "_answer": solved(&asked.question) } });
    assert_eq!(post(&mut client, "desk/send", &answer).await.json(), met);
    // Again, and the same for another form of the package: used up.
    assert_eq!(post(&mut client, "desk/send", &answer).await.json(), again);
    // With scripts: the work, and nobody has to answer.
    let (asked, work) = drawn(&mut client, "desk/send").await;
    let worked = json!({ "values": { "_challenge": asked.token, "_work": work } });
    assert_eq!(post(&mut client, "desk/send", &worked).await.json(), met);

    // A wrong answer costs the challenge: the right one is no longer taken for it.
    let (asked, work) = drawn(&mut client, "desk/send").await;
    let guess = json!({ "values": { "_challenge": asked.token, "_answer": "99", "_work": "x" } });
    assert_eq!(post(&mut client, "desk/send", &guess).await.json(), wrong);
    let right = json!({ "values": { "_challenge": asked.token, "_work": work } });
    assert_eq!(post(&mut client, "desk/send", &right).await.json(), again);

    // One made for another package, path or form, a changed one, none.
    let (asked, work) = drawn(&mut client, "desk/send").await;
    let good = |token: &str| json!({ "values": { "_challenge": token, "_work": work } });
    for to in ["other/send", "desk/send_other"] {
        let answer = post(&mut client, to, &good(&asked.token)).await.json();
        assert_eq!(answer, again, "{to}");
    }
    let mut other_form = good(&asked.token);
    other_form["form"] = json!("another form");
    assert_eq!(
        post(&mut client, "desk/send", &other_form).await.json(),
        again
    );
    let cut = &asked.token[..asked.token.len() - 2];
    for token in ["", "forged", cut] {
        let answer = post(&mut client, "desk/send", &good(token)).await.json();
        assert_eq!(answer, again);
    }
    // None of that used it up; its time does.
    clock.advance(challenge::LIFETIME.to_std().expect("a time"));
    let late = post(&mut client, "desk/send", &good(&asked.token)).await;
    assert_eq!(late.json(), again);

    // Whoever forgets to ask reaches no such route; one without a challenge asks for none.
    let skipped = post(&mut client, "desk/send", &json!({ "skip": true })).await;
    assert_eq!(skipped.status, StatusCode::FORBIDDEN);
    let none = client.get("/front/desk/call/challenge").await.json();
    assert_eq!(none["challenge"], Value::Null);
    let log = done(&mut client, "desk", json!({ "do": "log" })).await;
    assert_eq!(log.as_array().map(Vec::len), Some(2), "{log}");
}

fn from(address: &str, path: &str, call: &Value) -> Request<Body> {
    let mut request = json_request(Method::POST, &format!("/front/{path}"), call);
    let address: SocketAddr = format!("{address}:4000").parse().expect("an address");
    request.extensions_mut().insert(ConnectInfo(address));
    request
}

#[corlith_db::test]
async fn signals_tell_clients_apart_without_saying_who_they_are(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    ctx.config
        .set(
            "plugin.desk.blocked",
            &json!("our neighbours\n192.0.2.0/24"),
        )
        .await
        .expect("set");
    let mut client = visitor(&app).await;
    let mut tell = async |address: &str, desk: &str, what: &str| {
        let request = from(address, &format!("{desk}/call"), &json!({ "do": what }));
        client.send(request).await.json()["ok"].take()
    };
    let first = tell("192.0.2.7", "desk", "signals").await;
    assert_eq!(
        (&first["last_hour"], &first["last_day"]),
        (&json!(1), &json!(1))
    );
    let second = tell("192.0.2.7", "desk", "signals").await;
    assert_eq!(
        (&second["hash"], &second["last_hour"]),
        (&first["hash"], &json!(2))
    );
    let hash = first["hash"].as_str().expect("a hash");
    assert!(!first.to_string().contains("192.0.2") && hash.len() == 32);
    for (address, desk) in [("192.0.2.8", "desk"), ("192.0.2.7", "other")] {
        let signals = tell(address, desk, "signals").await;
        assert_ne!(signals["hash"], first["hash"], "{address} {desk}");
        assert_eq!(signals["last_day"], 1);
    }
    assert_eq!(tell("192.0.2.7", "desk", "listed").await, json!(true));
    assert_eq!(tell("198.51.100.7", "desk", "listed").await, json!(false));
    assert_eq!(
        tell("192.0.2.7", "desk", "address").await,
        json!("192.0.2.7")
    );
    clock.advance(Duration::from_secs(24 * 3_600));
    let next = tell("192.0.2.7", "desk", "signals").await;
    assert_ne!(next["hash"], first["hash"]);
    assert_eq!(next["last_day"], 1);
}

#[corlith_db::test]
async fn a_guest_is_an_id_of_one_browser_and_one_package(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    let shares = |manifest: String| {
        manifest.replace(
            "guest_moved",
            "guest_scope = \"desk\"\noptional_dependencies = { desk = \"*\" }\nguest_moved",
        )
    };
    desk(ctx, "shares", shares).await;
    let mut client = visitor(&app).await;

    // Looking sets no cookie, whatever the package tries.
    let looked = client.get("/front/desk/look").await;
    assert_eq!(looked.json()["guest"], json!({ "ok": null }));
    for tried in ["new", "remember"] {
        assert_eq!(
            looked.json()[tried]["error"],
            "capability_denied",
            "{tried}"
        );
    }
    assert!(
        looked
            .header_all("set-cookie")
            .iter()
            .all(|cookie| !cookie.contains("corlith-guest") && !cookie.contains("corlith-seen"))
    );

    let new = json!({ "do": "guest_or_new" });
    let mine = json!({ "do": "guest" });
    assert_eq!(done(&mut client, "desk", mine.clone()).await, Value::Null);
    let response = post(&mut client, "desk/call", &new).await;
    let guest = response.json()["ok"].clone();
    let cookies = response.header_all("set-cookie");
    let cookie = cookies
        .iter()
        .find(|cookie| cookie.starts_with("corlith-guest-desk="))
        .expect("a cookie");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    assert!(!cookie.contains(guest.as_str().expect("an id")));
    assert_eq!(response.header("cache-control"), Some("private, no-store"));
    assert_eq!(done(&mut client, "desk", new.clone()).await, guest);
    assert_eq!(
        client.get("/front/desk/look").await.json()["guest"]["ok"],
        guest
    );
    // Another package's is another; one that shares the scope has the same.
    assert_ne!(done(&mut client, "other", new.clone()).await, guest);
    assert_eq!(done(&mut client, "shares", mine.clone()).await, guest);

    // Forged, or moved to another package's name: nobody.
    let value = client
        .cookie("corlith-guest-desk")
        .expect("kept")
        .to_owned();
    let mut thief = visitor(&app).await;
    thief.set_cookie("corlith-guest-other", &value);
    assert_eq!(done(&mut thief, "other", mine.clone()).await, Value::Null);
    thief.set_cookie("corlith-guest-desk", guest.as_str().expect("an id"));
    assert_eq!(done(&mut thief, "desk", mine.clone()).await, Value::Null);
    // Old: nobody.
    clock.advance(Duration::from_secs(30 * 86_400));
    assert_eq!(done(&mut client, "desk", mine).await, Value::Null);
    assert_ne!(done(&mut client, "desk", new).await, guest);
}

#[corlith_db::test]
async fn a_browser_is_remembered_for_one_package_and_a_time(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let voted = json!({ "do": "remembered", "key": "poll" });
    assert_eq!(done(&mut client, "desk", voted.clone()).await, json!(false));
    let remember = json!({ "do": "remember", "key": "poll", "days": 2 });
    done(&mut client, "desk", remember).await;
    let longer = json!({ "do": "remember", "key": "quiz", "days": 9 });
    done(&mut client, "desk", longer).await;
    assert_eq!(done(&mut client, "desk", voted.clone()).await, json!(true));
    let value = client.cookie("corlith-seen-desk").expect("kept").to_owned();
    client.set_cookie("corlith-seen-other", &value);
    assert_eq!(
        done(&mut client, "other", voted.clone()).await,
        json!(false)
    );
    clock.advance(Duration::from_secs(3 * 86_400));
    assert_eq!(done(&mut client, "desk", voted).await, json!(false));
    let quiz = json!({ "do": "remembered", "key": "quiz" });
    assert_eq!(done(&mut client, "desk", quiz).await, json!(true));
}

async fn log(client: &mut TestClient, desk: &str, what: &str) -> Vec<Value> {
    let log = done(client, desk, json!({ "do": "log" })).await;
    let entries = log.as_array().expect("a list").iter();
    entries
        .filter(|entry| entry["what"] == what)
        .map(|entry| entry["value"].clone())
        .collect()
}

#[corlith_db::test]
async fn a_guest_who_signs_in_is_handed_over_once(db: Db) {
    let (app, clock) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    let ada = user(ctx, "ada", &[]).await;
    user(ctx, "eve", &[]).await;
    let new = json!({ "do": "guest_or_new" });
    let mut client = visitor(&app).await;
    let guest = done(&mut client, "desk", new.clone()).await;
    let cookie = client
        .cookie("corlith-guest-desk")
        .expect("kept")
        .to_owned();

    // Signed in, with a package that fails at first: the guest is not lost.
    done(&mut client, "desk", json!({ "do": "refuse" })).await;
    let mut signed_in = login(&app, "ada").await;
    signed_in.set_cookie("corlith-guest-desk", &cookie);
    signed_in.get("/front/desk/look").await;
    assert!(signed_in.cookie("corlith-guest-desk").is_some());
    assert!(log(&mut client, "desk", "take_over").await.is_empty());
    clock.advance(Duration::from_secs(61));
    signed_in.get("/front/desk/look").await;
    assert_eq!(signed_in.cookie("corlith-guest-desk"), None);
    let moved = json!({
        "from": { "kind": "host", "feature": "guest_moved" },
        "payload": { "guest": guest, "account": ada.id },
    });
    assert_eq!(
        log(&mut client, "desk", "take_over").await,
        std::slice::from_ref(&moved)
    );

    // A kept copy of the cookie moves nothing to another account, and is nobody's id.
    let mut eve = login(&app, "eve").await;
    eve.set_cookie("corlith-guest-desk", &cookie);
    eve.get("/front/desk/look").await;
    assert_eq!(log(&mut client, "desk", "take_over").await, [moved]);
    let mine = json!({ "do": "guest" });
    assert_eq!(done(&mut client, "desk", mine).await, Value::Null);
    // Who has an account is no guest.
    assert_eq!(refused(&mut signed_in, "desk", new).await, "invalid");
    let contact = done(&mut signed_in, "desk", json!({ "do": "contact" })).await;
    assert_eq!(contact["account"], json!(ada.id));
    assert_eq!(
        done(&mut client, "desk", json!({ "do": "contact" })).await,
        Value::Null
    );
}

/// Save a file with the desk and grant it.
async fn granted(client: &mut TestClient, holder: Value, until: &str, downloads: u32) -> Value {
    let save = json!({ "do": "save_media", "file": { "name": "Ticket.pdf", "private": true }, "bytes": PDF });
    let media = done(client, "desk", save).await["id"].take();
    let grant = json!({ "media": media, "holder": holder, "until": until, "downloads": downloads });
    done(client, "desk", json!({ "do": "grant", "grant": grant })).await
}

fn soon(days: i64) -> String {
    // The broker holds the end of a grant against the machine's own clock.
    (chrono::Utc::now() + chrono::TimeDelta::days(days))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

async fn status(client: &mut TestClient, link: &Value) -> StatusCode {
    client
        .get(link["address"].as_str().expect("an address"))
        .await
        .status
}

#[corlith_db::test]
async fn a_granted_file_is_for_one_person_a_time_and_a_number_of_downloads(db: Db) {
    // The machine's own time: see `soon`.
    let app = common::app_with(db, |builder| {
        builder.module(Front).settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
    })
    .await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    desk(ctx, "other", |manifest| manifest).await;
    let ada = user(ctx, "ada", &[]).await;
    common::admin(ctx).await;
    let (mut ada_, mut root) = (login(&app, "ada").await, login(&app, "root").await);
    let mut client = visitor(&app).await;
    let account = json!({ "to": "account", "id": ada.id });
    let link = granted(&mut client, account.clone(), &soon(2), 2).await;
    let address = link["address"].as_str().expect("an address").to_owned();

    // Nobody else, administrators neither; somebody unknown is asked to sign in.
    assert_eq!(status(&mut root, &link).await, StatusCode::NOT_FOUND);
    let asked = client.get(&address).await;
    assert!(
        asked.location().is_some_and(|to| to.starts_with("/login")),
        "{:?}",
        asked.status
    );
    // Asking for the head counts for nothing; a part is the whole.
    let head = Request::builder().method(Method::HEAD).uri(&address);
    let head = ada_
        .send(head.body(Body::empty()).expect("a request"))
        .await;
    assert_eq!(head.status, StatusCode::OK);
    let part = Request::builder()
        .uri(&address)
        .header("range", "bytes=1-3");
    let part = ada_
        .send(part.body(Body::empty()).expect("a request"))
        .await;
    assert_eq!((part.status, part.body.as_ref()), (StatusCode::OK, PDF));
    let disposition = part.header("content-disposition").expect("named");
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert_eq!(part.header("cache-control"), Some("private, no-store"));
    assert_eq!(status(&mut ada_, &link).await, StatusCode::OK);
    assert_eq!(
        status(&mut ada_, &link).await,
        StatusCode::NOT_FOUND,
        "used up"
    );
    // Its package hears of each, the other of none.
    let mut served = Vec::new();
    for _ in 0..100 {
        served = log(&mut client, "desk", "file.served").await;
        if served.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(served.len(), 2, "{served:?}");
    assert_eq!(served[0]["events"][0]["grant"], link["id"]);
    assert!(log(&mut client, "other", "file.served").await.is_empty());

    // Two at once for the last download.
    let last = granted(&mut client, account.clone(), &soon(2), 1).await;
    let mut twin = ada_.clone();
    let (one, two) = tokio::join!(status(&mut ada_, &last), status(&mut twin, &last));
    let won = [one, two]
        .iter()
        .filter(|status| **status == StatusCode::OK)
        .count();
    assert_eq!(won, 1, "{one} {two}");

    // Forged and cut addresses.
    for bad in [
        "/files/granted/x".to_owned(),
        address[..address.len() - 1].to_owned(),
    ] {
        assert_eq!(ada_.get(&bad).await.status, StatusCode::NOT_FOUND);
    }
    // Revoked, by its own package only.
    let link = granted(&mut client, account.clone(), &soon(2), 5).await;
    let revoke = json!({ "do": "revoke", "id": link["id"] });
    assert_eq!(
        done(&mut client, "other", revoke.clone()).await,
        json!(false)
    );
    assert_eq!(status(&mut ada_, &link).await, StatusCode::OK);
    assert_eq!(done(&mut client, "desk", revoke).await, json!(true));
    assert_eq!(status(&mut ada_, &link).await, StatusCode::NOT_FOUND);
    // Ended.
    let link = granted(&mut client, account.clone(), &soon(2), 5).await;
    let ended = Query::update()
        .table("plugin_file_grants")
        .value(
            "until",
            corlith_db::Timestamp::saturating(chrono::Utc::now()),
        )
        .and_where(Expr::col("downloads").gt(0_i64))
        .to_owned();
    ctx.db.execute(&ended).await.expect("ended");
    assert_eq!(status(&mut ada_, &link).await, StatusCode::NOT_FOUND);

    // For a guest: that browser, and the account it signs in to.
    let guest = done(&mut client, "desk", json!({ "do": "guest_or_new" })).await;
    let link = granted(
        &mut client,
        json!({ "to": "guest", "id": guest }),
        &soon(2),
        5,
    )
    .await;
    assert_eq!(status(&mut client, &link).await, StatusCode::OK);
    assert_eq!(status(&mut ada_, &link).await, StatusCode::NOT_FOUND);
    ada_.set_cookie(
        "corlith-guest-desk",
        client.cookie("corlith-guest-desk").expect("kept"),
    );
    assert_eq!(status(&mut ada_, &link).await, StatusCode::OK);
    assert_eq!(
        status(&mut client, &link).await,
        StatusCode::FOUND,
        "no guest any more: asked to sign in"
    );

    // Another package's file, a public one and none cannot be granted.
    let theirs =
        json!({ "do": "save_media", "file": { "name": "a.pdf", "private": true }, "bytes": PDF });
    let theirs = done(&mut client, "other", theirs).await["id"].take();
    let public = json!({ "do": "save_media", "file": { "name": "b.pdf" }, "bytes": PDF });
    let public = done(&mut client, "desk", public).await["id"].take();
    for media in [theirs, public, json!(uuid::Uuid::new_v4())] {
        let grant = json!({ "media": media, "holder": account, "until": soon(2), "downloads": 1 });
        let grant = json!({ "do": "grant", "grant": grant });
        assert_eq!(refused(&mut client, "desk", grant).await, "not_found");
    }
}

// ---------------------------------------------------------------------------------------
// Everything about a person, exported and erased

/// Stands in every place a person's data can be.
const MARK: &str = "zanzibar";
const ANN: &str = "zanzibar@example.com";

fn marked(who: &str) -> Vec<u8> {
    format!("%PDF-1.7\n1 0 obj\n<<>>\nendobj\n% {who}\ntrailer\n<<>>\n%%EOF\n").into_bytes()
}

fn as_text(ctx: &AppContext) -> &'static str {
    match ctx.db.dialect() {
        corlith_db::Dialect::MySql => "char",
        _ => "text",
    }
}

/// Every stored column that says `mark`: `file_uses::PLACES` names each that can hold text, JSON
/// or an id, and a test of the kernel fails when a table has one it does not name.
async fn places(ctx: &AppContext, mark: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (table, column, _) in corlith_kernel::file_uses::PLACES {
        let written = Func::lower(Expr::col(*column).cast_as(as_text(ctx)));
        let (rows,): (i64,) = ctx
            .db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::val(1)))
                    .from(*table)
                    .and_where(Expr::expr(written).like(format!("%{mark}%")))
                    .to_owned(),
            )
            .await
            .unwrap_or_else(|error| panic!("{table}.{column}: {error}"));
        if rows > 0 {
            found.push(format!("{table}.{column}"));
        }
    }
    found.sort_unstable();
    found
}

/// The stored files below `dir` whose name or bytes say `mark`.
fn stored(dir: &std::path::Path, mark: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .map(|entry| entry.expect("an entry").path())
        .map(|path| {
            if path.is_dir() {
                return stored(&path, mark);
            }
            let bytes = std::fs::read(&path).expect("a file");
            let said = bytes
                .windows(mark.len())
                .any(|part| part == mark.as_bytes());
            usize::from(said || path.to_string_lossy().contains(mark))
        })
        .sum()
}

/// A visitor with no account called `who` leaves their name in every place there is. Their guest
/// id.
async fn leave_everything(app: &App, client: &mut TestClient, who: &str) -> String {
    let ctx = app.context();
    let address = format!("{who}@example.com");
    let bytes = marked(who);
    let name = format!("{who}.pdf");
    let sent = async |client: &mut TestClient| {
        let held = upload(client, "desk", &[(name.as_str(), bytes.as_slice())]).await;
        held["ok"][0]["id"].clone()
    };
    // Before the browser has an id: only the record about them names it.
    let nameless = sent(client).await;
    let guest = done(client, "desk", json!({ "do": "guest_or_new" })).await;
    let guest = guest.as_str().expect("an id").to_owned();
    // Named by nothing but whose it is.
    sent(client).await;
    let photo = sent(client).await;
    let file = json!({ "name": format!("{who}-photo.pdf"), "alt": who });
    let photo = json!({ "do": "promote", "id": photo, "file": file });
    done(client, "desk", photo).await;
    let file = json!({ "name": format!("{who}-ticket.pdf"), "private": true });
    let ticket = json!({ "do": "save_media", "file": file, "bytes": bytes });
    let ticket = done(client, "desk", ticket).await["id"].take();
    let grant = json!({ "media": ticket, "holder": { "to": "guest", "id": guest },
        "until": soon(3), "downloads": 2 });
    let grant = json!({ "do": "grant", "grant": grant });
    done(client, "desk", grant).await;
    let about = json!({ "address": address, "person": format!("guest:{guest}"), "cv": nameless,
        "ticket": ticket, "text": format!("I am {who}") });
    // One with their address, one with their id alone.
    for (id, value) in [
        (format!("{who}-1"), about),
        (format!("{who}-2"), json!({ "person": guest, "text": who })),
    ] {
        done(
            client,
            "desk",
            json!({ "do": "note", "id": id, "value": value }),
        )
        .await;
    }
    // With a file they sent: a copy of it waits in the queue.
    let cv = sent(client).await;
    let delivery = json!({ "recipient": { "to": "address", "address": "owner@example.com" },
        "reply_to": address, "attachments": [{ "from": "upload", "id": cv, "name": name }],
        "mail": { "to": "", "subject": "A form was sent",
            "body": [{ "type": "text", "text": "See the file" }] } });
    done(
        client,
        "desk",
        json!({ "do": "deliver", "delivery": delivery }),
    )
    .await;
    for key in [format!("{address}:cart"), format!("{guest}:cart")] {
        let keep = json!({ "do": "keep_value", "key": key, "value": { "name": who } });
        done(client, "desk", keep).await;
    }
    for name in ["later", "dead"] {
        let job = json!({ "do": "enqueue", "name": name, "options": { "key": format!("{name} {address}") },
            "payload": { "write to": address, "name": who } });
        common_clerk::done(ctx, "clerk", job).await;
    }
    for to in [address.as_str(), "owner@example.com"] {
        let mail = json!({ "to": to, "subject": format!("For {who}"), "key": format!("{to} {address}"),
            "bulk": true, "unsubscribe": format!("leave/x?to={}", address.replace('@', "%40")),
            "body": [{ "type": "text", "text": format!("{who} <{address}> wrote") }] });
        common_clerk::done(ctx, "clerk", json!({ "do": "mail", "mail": mail })).await;
    }
    guest
}

#[corlith_db::test]
async fn nothing_of_a_guest_is_left_after_an_erasure(db: Db) {
    let dir = tempfile::tempdir().expect("a directory");
    let files = dir.path().to_owned();
    // The machine's own time: see `soon`.
    let app = common::app_with(db, |builder| {
        builder.module(Front).settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
            settings.storage.files_dir.clone_from(&files);
        })
    })
    .await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    common_clerk::hire(ctx, "clerk").await;
    let (mut ann, mut bob) = (visitor(&app).await, visitor(&app).await);
    let guest = leave_everything(&app, &mut ann, MARK).await;
    let other = leave_everything(&app, &mut bob, "bartleby").await;
    let kill = Query::update()
        .table("jobs")
        .value("state", "dead")
        .and_where(
            Expr::col("payload")
                .cast_as(as_text(ctx))
                .like("%\"dead\"%"),
        )
        .to_owned();
    assert_eq!(ctx.db.execute(&kill).await.expect("killed"), 2);
    let mailer = ctx.mail.mailer();
    let complained = corlith_mail::SuppressionReason::Complaint;
    mailer.suppress(ANN, complained).await.expect("kept");

    // The mark is where it is looked for, or its absence would say nothing.
    let before = places(ctx, MARK).await;
    for place in [
        "files.filename",
        "jobs.payload",
        "kv.key",
        "kv.value",
        "mail_suppressions.address",
        "plugin_media.alt",
        "plugin_messages.message_key",
        "plugin_messages.route",
        "plugin_record_index.sort_key",
        "plugin_records.id",
        "plugin_records.value",
        "plugin_uploads.name",
    ] {
        assert!(
            before.iter().any(|found| found == place),
            "{place}: {before:?}"
        );
    }
    let held = places(ctx, &guest).await;
    for place in [
        "plugin_file_grants.holder",
        "plugin_media.holder",
        "plugin_submissions.holder",
        "plugin_uploads.holder",
    ] {
        assert!(held.iter().any(|found| found == place), "{place}: {held:?}");
    }
    assert_eq!(stored(&files, MARK), 5);

    let operator = Actor::testing_operator();
    let found = export(ctx, &operator, "Zanzibar@example.com")
        .await
        .expect("exports");
    let told = serde_json::to_string(&found).expect("JSON");
    assert!(!told.contains("bartleby"), "{told}");
    assert_eq!(
        [
            found.records.len(),
            found.messages.len(),
            found.jobs.len(),
            found.files.len(),
            found.grants.len(),
            found.values.len()
        ],
        [2, 3, 2, 5, 1, 2],
        "{told}"
    );
    assert!(!found.submissions.is_empty());
    assert_eq!(found.no_mail.expect("told").reason, complained);
    assert_eq!(found.unreached, []);

    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert!(erased.is_complete(), "{erased:?}");
    assert_eq!(
        (erased.records, erased.messages, erased.jobs, erased.files),
        (2, 3, 2, 5)
    );
    assert_eq!((erased.grants, erased.values), (1, 2));
    assert!(erased.no_mail_kept);

    // Everywhere: only the list that stops mail to the address still says it.
    assert_eq!(places(ctx, MARK).await, ["mail_suppressions.address"]);
    assert_eq!(places(ctx, &guest).await, Vec::<String>::new());
    assert_eq!(stored(&files, MARK), 0);
    // The cookie they still have is nobody's.
    let mine = json!({ "do": "guest" });
    assert_eq!(done(&mut ann, "desk", mine.clone()).await, Value::Null);
    let again = export(ctx, &operator, ANN).await.expect("exports");
    let rest = PersonalData {
        no_mail: again.no_mail.clone(),
        ..PersonalData::default()
    };
    assert_eq!(again, rest);

    // Somebody else lost nothing.
    assert_eq!(done(&mut bob, "desk", mine).await, json!(other));
    assert_eq!(stored(&files, "bartleby"), 5);
    let theirs = export(ctx, &operator, "bartleby@example.com")
        .await
        .expect("exports");
    assert_eq!((theirs.records.len(), theirs.files.len()), (2, 5));
    assert_eq!((theirs.jobs.len(), theirs.messages.len()), (2, 3));
}

fn unreached(plugin: &str, why: Why, collection: Option<&str>) -> Unreached {
    Unreached {
        plugin: id(plugin),
        why,
        collection: collection.map(str::to_owned),
    }
}

#[corlith_db::test]
async fn what_a_plugin_does_not_answer_for_is_never_taken_for_done(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let mut client = visitor(&app).await;
    desk(ctx, "desk", |manifest| manifest).await;
    let value = |key: &str, value: &str| json!({ "do": "keep_value", "key": key, "value": value });
    let cart = format!("{ANN}:cart");
    done(&mut client, "desk", value(&cart, "a hat")).await;
    let note = json!({ "do": "note", "id": "1", "value": { "address": ANN } });

    for (how, why) in [
        ("fail", Why::Failed),
        ("echo", Why::Failed),
        ("stall", Why::Failed),
        ("lie", Why::ValuesNameThem),
        ("round", Why::Failed),
        ("wide", Why::Failed),
        ("trip", Why::Failed),
        ("endless", Why::Unfinished),
    ] {
        done(&mut client, "desk", note.clone()).await;
        done(&mut client, "desk", value("personal", how)).await;
        let erased = erase(ctx, &operator, ANN).await.expect("erases the rest");
        assert!(!erased.is_complete(), "{how}: {erased:?}");
        assert!(
            erased.unreached.contains(&unreached("desk", why, None)),
            "{how}: {erased:?}"
        );
        // What the host erases itself went all the same.
        assert_eq!(erased.records, 1, "{how}");
        if how == "fail" {
            // The export shows what the host found instead, and says so.
            let found = export(ctx, &operator, ANN).await.expect("exports");
            assert_eq!(found.values[0].key.as_deref(), Some(cart.as_str()));
            assert_eq!(found.unreached, [unreached("desk", Why::Failed, None)]);
        }
    }
    done(&mut client, "desk", value("personal", "well")).await;

    // Turned off it cannot be asked.
    disable(ctx, &operator, None, &id("desk"), None)
        .await
        .expect("disables");
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    let left = [Why::NotRunning, Why::ValuesNameThem].map(|why| unreached("desk", why, None));
    assert_eq!(erased.unreached, left);

    // One that has no hooks cannot say, even where nothing is found.
    let mute = |manifest: String| {
        let (before, hooks) = manifest.split_once("# What its own values").expect("hooks");
        let (_, after) = hooks.split_once("# The same").expect("routes");
        format!("{before}{after}")
            .replace("guest_moved = \"take_over\"", "")
            .replace("personal_by_hook = true", "")
            .replace(" for everyone: what the body says.", "")
    };
    desk(ctx, "mute", mute).await;
    done(&mut client, "mute", value("news", "none")).await;
    let erased = erase(ctx, &operator, "bob@example.com")
        .await
        .expect("erases");
    let left = [
        unreached("desk", Why::NotRunning, None),
        unreached("mute", Why::CannotSay, None),
    ];
    assert_eq!(erased.unreached, left);
}

#[corlith_db::test]
async fn people_only_the_package_finds_are_reached_part_by_part(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let mut client = visitor(&app).await;
    desk(ctx, "desk", |manifest| manifest).await;
    let line = |id: &str, who: &str, keep: bool| json!({ "do": "write", "id": id, "value": { "to": [who], "keep": keep } });
    let value = |key: &str, value: &str| json!({ "do": "keep_value", "key": key, "value": value });
    for (id, who, keep) in [
        ("1", ANN, false),
        ("2", "bob@example.com", false),
        ("3", ANN, true),
        ("4", ANN, false),
    ] {
        done(&mut client, "desk", line(id, who, keep)).await;
    }
    done(&mut client, "desk", value(&format!("{ANN}:cart"), "a hat")).await;

    // Five calls of one answer; its collection is reached.
    let found = export(ctx, &operator, ANN).await.expect("exports");
    assert_eq!(found.values.len(), 4, "{found:?}");
    assert!(found.unreached.is_empty(), "{found:?}");

    // What came before a failure is kept, and the collection counts as not reached.
    done(&mut client, "desk", value("personal", "trip")).await;
    let found = export(ctx, &operator, ANN).await.expect("exports");
    let said = |found: &PersonalData, text: &str| found.values.iter().any(|v| v.value == text);
    assert!(
        said(&found, "part 0") && found.values.iter().any(|v| v.key.is_some()),
        "{found:?}"
    );
    let book = |why| {
        [
            unreached("desk", why, None),
            unreached("desk", Why::RecordsNameThem, Some("book")),
        ]
    };
    assert_eq!(found.unreached, book(Why::Failed));

    // One that never ends is asked a hundred times, or until it has said too much.
    done(&mut client, "desk", value("personal", "endless")).await;
    let found = export(ctx, &operator, ANN).await.expect("exports");
    assert_eq!(found.unreached, book(Why::Unfinished));
    assert!(said(&found, "part 99") && !said(&found, "part 100"));
    done(&mut client, "desk", value("personal", "heavy")).await;
    let found = export(ctx, &operator, ANN).await.expect("exports");
    assert_eq!(found.unreached, book(Why::Unfinished));
    assert!(found.values.len() < 25, "{}", found.values.len());

    // What had to stay is said, and the records still name them.
    done(&mut client, "desk", value("personal", "well")).await;
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert!(!erased.is_complete());
    let left = Left {
        plugin: id("desk"),
        text: "Line 3 is in use: choose another.".into(),
    };
    assert_eq!((erased.values, erased.left), (3, vec![left]));
    let named = unreached("desk", Why::RecordsNameThem, Some("book"));
    assert_eq!(erased.unreached, [named]);
    assert_eq!(places(ctx, "is in use").await, Vec::<String>::new());

    // Done as told, it is complete, and nobody else's line went.
    done(&mut client, "desk", line("3", "bob@example.com", true)).await;
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert!(erased.is_complete(), "{erased:?}");
    let bobs = export(ctx, &operator, "bob@example.com")
        .await
        .expect("exports");
    assert_eq!(bobs.values.len(), 2);

    // Turned off, it is not reached even where it has no values.
    disable(ctx, &operator, None, &id("desk"), None)
        .await
        .expect("disables");
    let found = export(ctx, &operator, "bob@example.com")
        .await
        .expect("exports");
    assert_eq!(found.unreached, book(Why::NotRunning));
}

#[corlith_db::test]
async fn what_a_package_says_it_left_is_bounded_plain_and_its_own(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let mut client = visitor(&app).await;
    desk(ctx, "desk", |manifest| manifest).await;
    let value = |how: &str| json!({ "do": "keep_value", "key": "personal", "value": how });
    done(&mut client, "desk", value("loud")).await;
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert!(!erased.is_complete());
    assert_eq!(erased.unreached, [unreached("desk", Why::MoreLeft, None)]);
    assert_eq!(erased.left.len(), 50);
    for Left { plugin, text } in &erased.left {
        assert_eq!(*plugin, id("desk"));
        assert!(text.chars().count() <= 300, "{text}");
        assert!(!text.contains(['\n', '\u{1b}', '\u{202e}', '\u{200b}']));
    }
    let forged = |left: &Left| left.text == "<b>Forged</b> [31mDone : all gone";
    assert!(erased.left.iter().any(forged), "{:?}", erased.left);

    // Words that cannot be seen are something left all the same.
    done(&mut client, "desk", value("blank")).await;
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert!(erased.left.is_empty() && !erased.is_complete());
    assert_eq!(erased.unreached, [unreached("desk", Why::MoreLeft, None)]);
}

#[corlith_db::test]
async fn records_that_name_a_person_undeclared_are_pointed_at(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    common_clerk::hire(ctx, "clerk").await;
    for (at, collection) in [(ANN, "seats"), ("jozanzibar@example.com", "runs")] {
        let put = json!({ "do": "put", "in": collection, "id": "1", "value": { "by": at } });
        common_clerk::done(ctx, "clerk", put).await;
    }
    let left = [unreached("clerk", Why::RecordsNameThem, Some("seats"))];
    let found = export(ctx, &operator, ANN).await.expect("exports");
    assert_eq!(
        (found.records.len(), found.unreached.as_slice()),
        (0, &left[..])
    );
    let erased = erase(ctx, &operator, ANN).await.expect("erases");
    assert_eq!(
        (erased.records, erased.unreached.as_slice()),
        (0, &left[..])
    );
}

#[corlith_db::test]
async fn what_an_account_sent_and_holds_is_theirs_and_nobody_elses(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    desk(ctx, "desk", |manifest| manifest).await;
    let ann = user(ctx, "ann", &[]).await;
    let bob = user(ctx, "bob", &[]).await;
    // A guest who signs in takes what they sent along.
    let mut client = visitor(&app).await;
    done(&mut client, "desk", json!({ "do": "guest_or_new" })).await;
    let first = uploaded(&mut client, "desk").await;
    let cookie = client.cookie("corlith-guest-desk").expect("set").to_owned();
    let mut client = login(&app, "bob").await;
    let bobs = uploaded(&mut client, "desk").await;
    let mut client = login(&app, "ann").await;
    client.set_cookie("corlith-guest-desk", &cookie);
    let anns = uploaded(&mut client, "desk").await;
    // Bob ordered something for Ann, with his account, and Ann's record names his file.
    let value = json!({ "address": "ann@example.com", "person": bob.id, "file": bobs });
    done(
        &mut client,
        "desk",
        json!({ "do": "note", "id": "gift", "value": value }),
    )
    .await;
    // Ann's account in a record with Bob's address is Bob's record.
    let value = json!({ "address": "bob@example.com", "person": ann.id });
    done(
        &mut client,
        "desk",
        json!({ "do": "note", "id": "his", "value": value }),
    )
    .await;

    let found = export(ctx, &operator, "ann@example.com")
        .await
        .expect("exports");
    let records: Vec<_> = found
        .records
        .iter()
        .map(|record| record.id.as_str())
        .collect();
    assert_eq!(records, ["gift"]);
    let files: Vec<_> = found.files.iter().map(|file| file.id.to_string()).collect();
    assert_eq!(
        BTreeSet::from_iter(files),
        BTreeSet::from([first.clone(), anns.clone()])
    );
    erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    let info = |id: &str| json!({ "do": "info", "id": id });
    for gone in [&first, &anns] {
        assert_eq!(refused(&mut client, "desk", info(gone)).await, "not_found");
    }
    assert_eq!(
        done(&mut client, "desk", info(&bobs)).await["id"],
        json!(bobs)
    );
}

/// The limit is the host's own: the guest has fuel and time for far more. On one
/// thread, which the endless guest shares with everybody else.
#[corlith_db::test]
async fn a_plugin_that_runs_past_the_limit_holds_up_nobody_and_is_not_done(db: Db) {
    let app = common::app_with(db, |builder| {
        builder.module(Front).settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 120_000;
            settings.plugins.fuel_per_call = 1 << 60;
        })
    })
    .await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    let mut client = visitor(&app).await;
    let value = |key: &str, value: &str| json!({ "do": "keep_value", "key": key, "value": value });
    let cart = format!("{ANN}:cart");
    for name in ["desk", "quick"] {
        desk(ctx, name, |manifest| manifest).await;
        done(&mut client, name, value(&cart, "a hat")).await;
    }
    done(&mut client, "desk", value("personal", "stall")).await;

    let limit = Duration::from_secs(4);
    let started = std::time::Instant::now();
    let erasing = erase_within(ctx, &operator, ANN, limit);
    let meanwhile = async {
        // The other package has answered: its value is gone.
        let quick = ctx
            .kv
            .namespace(corlith_kernel::host::kv_namespace(&id("quick")).expect("a name"));
        while quick.get(&cart).await.expect("reads").is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Whoever writes need not wait for the one that runs on.
        for _ in 0..5 {
            let tx = ctx.db.begin_locked_within(Duration::from_millis(200)).await;
            tx.expect("nobody holds the lock")
                .commit()
                .await
                .expect("commits");
        }
        started.elapsed()
    };
    let (erased, others) = tokio::join!(erasing, meanwhile);
    let took = started.elapsed();
    assert!(others < limit, "held up for {others:?}");
    assert!(took >= limit, "it did not run past the limit: {took:?}");
    assert!(took < Duration::from_secs(60), "{took:?}");
    let erased = erased.expect("erases the rest");
    assert!(!erased.is_complete());
    let left = [Why::Failed, Why::ValuesNameThem].map(|why| unreached("desk", why, None));
    assert_eq!((erased.values, erased.unreached), (1, left.to_vec()));

    // It was stopped, not left running: it answers again once the time its calls may take in ten
    // seconds, which it used up, is given anew.
    done(&mut client, "desk", value("personal", "well")).await;
    let mut erased = erase(ctx, &operator, ANN).await.expect("erases");
    for _ in 0..30 {
        if erased.is_complete() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        erased = erase(ctx, &operator, ANN).await.expect("erases");
    }
    assert!(erased.is_complete(), "{erased:?}");
    assert_eq!(erased.values, 1);
}

#[corlith_db::test]
async fn the_administration_takes_json_as_data(db: Db) {
    let (app, _) = site(db).await;
    let ctx = app.context();
    desk(ctx, "desk", |manifest| manifest).await;
    let mut client = visitor(&app).await;
    let mut sent = async |name: &str, bytes: &[u8]| {
        let files = json!([(name, bytes)]);
        post(&mut client, "desk/manage/files", &files).await.json()
    };
    let data = br#"{"a": ["<script>alert(1)</script>"]}"#;
    let held = sent("Export.JSON", data).await;
    assert_eq!(held["ok"][0]["media_type"], "application/json", "{held}");
    let deep = "[".repeat(100_000);
    let wrong: [(&str, &[u8]); 7] = [
        ("empty.json", b""),
        ("page.json", b"<!doctype html><script>alert(1)</script>"),
        ("two.json", b"{} {}"),
        ("script.json", b"alert(1)"),
        ("bytes.json", b"\"\xff\""),
        ("deep.json", &deep.as_bytes()[..4_000]),
        // Only under its own name: as another file it is held to that file's rules.
        ("data.html", data),
    ];
    for (name, bytes) in wrong {
        assert_eq!(
            sent(name, bytes).await,
            json!({ "refused": ["cv"] }),
            "{name}"
        );
    }
    assert_eq!(rows(ctx, "plugin_uploads").await, 1);
    // It is no file of the library, and goes out as a download only.
    let id = held["ok"][0]["id"].as_str().expect("held");
    let promote = json!({ "do": "promote", "id": id, "file": { "name": "a.json" } });
    refused(&mut client, "desk", promote).await;
    let plugin = Identifier::new("desk").expect("an id");
    let file = uploads::download(ctx, &plugin, id).await.expect("sent");
    let header = |name: &str| file.headers()[name].to_str().expect("text").to_owned();
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert!(header("content-disposition").starts_with("attachment;"));
}
