//! Exploit tests for the third security review's media findings (T6, T10, T13, T14), the
//! garbage-collection race from the roadmap, and the defects found in the follow-up pass.
//! Each test was written before its fix and seen failing against the unfixed code.
//!
//! Memory is measured at the allocator (see `common/memory.rs`): this binary counts every
//! allocation, and a measured case runs alone in a child process.

mod common;

use std::alloc::System;
use std::sync::Arc;
use std::time::Duration;

use cap::Cap;
use common::memory::{self, MIB};
use common::*;
use corlith_core::{Error, HookBus, Identifier, handler_fn};
use corlith_db::Db;
use corlith_entity::{
    ConfigStore, EntityData, EntityService, EntityTypeRegistry, FieldDefinition, FieldTypeRegistry,
    NewEntity, RevisionMeta, Subtype, SubtypeStore,
};
use corlith_media::{
    DuplicatePolicy, FileField, FileServer, FileStatus, ImageLimits, ServeOptions, Signature,
    Storage, UploadPolicy, UrlSigner, Visibility,
};
use serde_json::{Value, json};
use uuid::Uuid;

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

fn message(error: &Error) -> String {
    match error {
        Error::Validation(errors) => errors.get("file").join("; "),
        other => other.to_string(),
    }
}

fn private(filename: &str, owner: Option<Uuid>) -> corlith_media::UploadRequest {
    corlith_media::UploadRequest {
        visibility: Visibility::Private,
        ..request(filename, None, owner)
    }
}

// --- T6: animated GIF memory and CPU bomb -------------------------------------------

/// T6. A ~7 KB GIF with an 816×816 canvas and 300 one-pixel frames decodes to about
/// 800 MB when every frame is materialised. With a 64 MiB allocation limit, the upload
/// must stay within that limit (plus a little for the runtime) and finish promptly,
/// whether it is refused or stored flattened.
#[test]
fn t6_animated_gif_frame_bomb_is_bounded_in_memory_and_time() {
    if memory::child_case().is_some() {
        return;
    }
    let measured = memory::measure("t6_child", "t6", Duration::from_secs(120));
    assert!(
        measured.peak <= 80 * MIB,
        "the frame bomb peaked at {} MiB ({measured:?})",
        measured.peak / MIB
    );
    assert!(
        measured.outcome == "accepted:1" || measured.outcome.starts_with("refused:"),
        "stored with its frames: {measured:?}"
    );
}

#[corlith_db::test]
async fn t6_child(db: Db) {
    if memory::child_case().as_deref() != Some("t6") {
        return;
    }
    let env = env(db).await;
    let policy = UploadPolicy {
        image: ImageLimits {
            max_alloc_bytes: 64 * MIB as u64,
            ..ImageLimits::default()
        },
        ..images_only()
    };
    let bomb = gif_frame_bomb(816, 816, 300);
    assert!(bomb.len() < 10_000, "a small file: {} bytes", bomb.len());
    let base = memory::start(&ALLOCATOR);
    let outcome = env
        .media
        .upload(
            &request("bomb.gif", None, Some(Uuid::now_v7())),
            &bomb[..],
            &policy,
        )
        .await;
    let peak = memory::peak_since(&ALLOCATOR, base);
    let summary = match outcome {
        Ok(upload) => {
            let stored = read_all(env.local.as_ref(), &upload.file.storage_key).await;
            let decoder =
                image::codecs::gif::GifDecoder::new(std::io::Cursor::new(stored)).expect("a gif");
            use image::AnimationDecoder;
            format!("accepted:{}", decoder.into_frames().count())
        }
        Err(error) => format!("refused:{}", message(&error)),
    };
    memory::report(peak, &summary);
}

// --- T10: deduplication across visibility and owners --------------------------------

/// T10. Re-uploading content as private must give a private file, never the existing
/// public record, and must not change that record.
#[corlith_db::test]
async fn t10_reupload_as_private_never_returns_the_public_record(db: Db) {
    let env = env(db).await;
    let owner = Some(Uuid::now_v7());
    let bytes = b"quarterly figures, draft\n";
    let policy = UploadPolicy::default();
    let public = env
        .media
        .upload(&request("figures.txt", None, owner), &bytes[..], &policy)
        .await
        .expect("stored");
    let again = env
        .media
        .upload(&private("figures.txt", owner), &bytes[..], &policy)
        .await
        .expect("stored");
    assert_eq!(
        again.file.visibility,
        Visibility::Private,
        "asked for a private file, got {:?} record {}",
        again.file.visibility,
        again.file.id
    );
    assert_ne!(again.file.id, public.file.id);
    assert!(!again.duplicate);
    assert_eq!(
        env.files
            .get(public.file.id)
            .await
            .expect("exists")
            .visibility,
        Visibility::Public
    );
    // The same owner and visibility still reuse.
    let reused = env
        .media
        .upload(&private("figures.txt", owner), &bytes[..], &policy)
        .await
        .expect("stored");
    assert!(reused.duplicate);
    assert_eq!(reused.file.id, again.file.id);
}

/// T10. Anonymous uploaders are not one principal: one must never receive, or learn of,
/// another's file, whatever the duplicate policy.
#[corlith_db::test]
async fn t10_anonymous_uploaders_cannot_probe_each_others_files(db: Db) {
    let env = env(db).await;
    let secret = b"anonymous whistleblower report\n";
    let first = env
        .media
        .upload(
            &private("report.txt", None),
            &secret[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored");
    for duplicates in [DuplicatePolicy::Reuse, DuplicatePolicy::Reject] {
        let policy = UploadPolicy {
            duplicates,
            ..UploadPolicy::default()
        };
        let probe = env
            .media
            .upload(&request("probe.txt", None, None), &secret[..], &policy)
            .await;
        let probe = probe.unwrap_or_else(|error| {
            panic!(
                "{duplicates:?}: the probe learned the content exists: {}",
                message(&error)
            )
        });
        assert_ne!(probe.file.id, first.file.id, "{duplicates:?}");
        assert!(!probe.duplicate, "{duplicates:?}");
        assert_eq!(probe.file.visibility, Visibility::Public);
        // Indistinguishable from content nobody uploaded before.
        let fresh = env
            .media
            .upload(
                &request("probe.txt", None, None),
                &b"never seen before\n"[..],
                &policy,
            )
            .await
            .expect("stored");
        assert_eq!(
            (fresh.duplicate, fresh.file.status, fresh.file.owner_id),
            (probe.duplicate, probe.file.status, probe.file.owner_id)
        );
    }
    assert_eq!(
        env.files
            .get(first.file.id)
            .await
            .expect("exists")
            .visibility,
        Visibility::Private
    );
}

// --- T13: scan verdicts are monotonic ------------------------------------------------

/// T13. A handler that runs after one reporting `infected` must not be able to turn the
/// verdict back to `clean`.
#[corlith_db::test]
async fn t13_a_later_scan_handler_cannot_clear_an_infected_verdict(db: Db) {
    let env = env(db).await;
    let bus = Arc::new(HookBus::new());
    bus.register(
        corlith_media::HOOK_SCAN,
        "antivirus",
        0,
        handler_fn(|mut payload: Value| async move {
            payload["verdict"] = json!("infected");
            payload["reason"] = json!("matched signature 42");
            Ok(payload)
        }),
    );
    bus.register(
        corlith_media::HOOK_SCAN,
        "lenient",
        10,
        handler_fn(|mut payload: Value| async move {
            payload["verdict"] = json!("clean");
            Ok(payload)
        }),
    );
    let outcome = env
        .media
        .clone()
        .with_hooks(bus)
        .upload(
            &request("e.txt", None, Some(Uuid::now_v7())),
            &b"pretend this is malware\n"[..],
            &UploadPolicy::default(),
        )
        .await;
    let error = outcome.expect_err("the infected verdict stands");
    assert!(message(&error).contains("matched signature 42"), "{error}");
}

/// Follow-up pass: a closed hook bus has no handlers; that must refuse uploads (as a
/// failing handler does), not skip scanning.
#[corlith_db::test]
async fn scanning_on_a_closed_bus_fails_closed(db: Db) {
    let env = env(db).await;
    let bus = Arc::new(HookBus::new());
    bus.register(
        corlith_media::HOOK_SCAN,
        "antivirus",
        0,
        handler_fn(|payload: Value| async move { Ok(payload) }),
    );
    bus.close();
    let outcome = env
        .media
        .clone()
        .with_hooks(bus)
        .upload(
            &request("e.txt", None, Some(Uuid::now_v7())),
            &b"pretend this is malware\n"[..],
            &UploadPolicy::default(),
        )
        .await;
    assert!(
        message(&outcome.expect_err("refused")).contains("scanner"),
        "a closed bus must not skip scanning"
    );
}

// --- T14: SVG namespaces -------------------------------------------------------------

/// T14. Script and embedding elements under any namespace prefix, and CSS escapes that
/// spell `url(`, are refused.
#[test]
fn t14_namespace_prefixed_and_escaped_svg_content_is_refused() {
    let hostile = [
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:h="http://www.w3.org/1999/xhtml"><h:script>alert(1)</h:script></svg>"#,
        r#"<s:svg xmlns:s="http://www.w3.org/2000/svg"><s:script>alert(1)</s:script></s:svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/2000/svg"><x:foreignObject><div/></x:foreignObject></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><h:iframe xmlns:h="http://www.w3.org/1999/xhtml" src="https://evil.example/"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect style="fill: u\72l(https://evil.example/x)"/></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><set attributeName="onclick" to="alert(1)"/></svg>"#,
    ];
    for document in hostile {
        assert!(
            corlith_media::svg::problem(document.as_bytes()).is_some(),
            "accepted: {document}"
        );
    }
}

/// T14, through the upload pipeline.
#[corlith_db::test]
async fn t14_prefixed_script_svg_upload_is_refused(db: Db) {
    let env = env(db).await;
    let policy = UploadPolicy {
        allowed_types: vec!["image/svg+xml".to_owned()],
        ..UploadPolicy::default()
    };
    let document = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:h="http://www.w3.org/1999/xhtml"><h:script>alert(document.domain)</h:script></svg>"#;
    let outcome = env
        .media
        .upload(&request("logo.svg", None, None), &document[..], &policy)
        .await;
    assert!(
        matches!(outcome, Err(Error::Validation(_))),
        "stored: {outcome:?}"
    );
}

// --- Garbage collection racing an entity save ---------------------------------------

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("valid")
}

/// Roadmap open item: garbage collection running between an entity's validation and its
/// save deleted a temporary file the save then referenced. A file that passed validation
/// for a save must survive collection until the save has recorded its reference.
#[corlith_db::test]
async fn garbage_collection_never_deletes_a_file_a_save_validated(db: Db) {
    db.migrate(corlith_entity::SCHEMA)
        .await
        .expect("entity schema");
    let env = env(db.clone()).await;
    let field_types = FieldTypeRegistry::new();
    for field_type in FileField::all() {
        field_types
            .register("media", field_type)
            .expect("registered");
    }
    let hooks = Arc::new(HookBus::new());
    let subtypes = SubtypeStore::new(
        ConfigStore::new(db.clone()),
        Arc::new(EntityTypeRegistry::new()),
        Arc::new(field_types),
    );
    let recorder = corlith_media::hooks::register(&hooks, &env.files, &subtypes);
    let grace = Duration::from_secs(3600);
    // Collection runs right after validation passed, before the save commits.
    let (files, storages) = (env.files.clone(), env.storages.clone());
    hooks.register(
        "entity.validate",
        "collector",
        HookBus::DEFAULT_PRIORITY + 100,
        handler_fn(move |_payload: Value| {
            let (files, storages) = (files.clone(), storages.clone());
            async move {
                files
                    .collect_garbage(&storages, grace, 100)
                    .await
                    .expect("collected");
                Ok(json!({}))
            }
        }),
    );
    // What each write names is recorded in its own transaction.
    let entities = EntityService::with_storage(
        Arc::new(corlith_entity::DbEntityStorage::new(db).with_before_commit(recorder)),
        Arc::clone(&hooks),
        subtypes.clone(),
    );
    subtypes
        .create(
            Subtype::new(name("media"), name("gallery"), "Gallery").with_field(
                FieldDefinition::new(name("cover"), "Cover", name("image"))
                    .settings(json!({"alt_required": false})),
            ),
        )
        .await
        .expect("subtype");
    let owner = Some(Uuid::now_v7());
    let file = env
        .media
        .upload(
            &request("cover.png", None, owner),
            &png(10, 10)[..],
            &images_only(),
        )
        .await
        .expect("stored")
        .file;
    // An upload left in a form longer than the grace period.
    env.clock.advance(grace + Duration::from_secs(1));
    let entity = entities
        .create(
            NewEntity::new(
                name("media"),
                name("gallery"),
                EntityData {
                    title: "Gallery".to_owned(),
                    status: true,
                    owner_id: owner,
                    language: "en".to_owned(),
                    fields: json!({"cover": {"file_id": file.id}})
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                },
            ),
            RevisionMeta::new(owner, "create"),
        )
        .await
        .expect("saved");
    assert_eq!(entity.fields["cover"]["file_id"], json!(file.id));
    let stored = env.files.get(file.id).await;
    assert!(
        stored.is_ok(),
        "the saved entity references a file collection deleted: {stored:?}"
    );
    assert_eq!(stored.expect("exists").status, FileStatus::Permanent);
    assert!(env.local.exists(&file.storage_key).await.expect("checked"));
}

// --- Signed URLs ---------------------------------------------------------------------

fn server(env: &Env) -> FileServer {
    FileServer::new(
        env.media.clone(),
        UrlSigner::new(&KEY).expect("key"),
        ServeOptions::default(),
    )
}

/// Follow-up pass: a "private" link signed to expire in ten years is a public link. The
/// server refuses signatures whose expiry lies further ahead than the configured maximum
/// lifetime, however they were signed.
#[corlith_db::test]
async fn signed_private_links_have_a_bounded_lifetime(db: Db) {
    let env = env(db).await;
    let file = env
        .media
        .upload(
            &private("p.txt", Some(Uuid::now_v7())),
            &b"private\n"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored")
        .file;
    let server = server(&env);
    let now = corlith_cache::Clock::now(env.clock.as_ref());
    let forever = server
        .signed_query(&file, now + chrono::TimeDelta::days(3650))
        .map(|query| query.to_string());
    let served = match forever {
        Ok(query) => server
            .serve(
                file.id,
                &axum::http::Method::GET,
                &axum::http::HeaderMap::new(),
                Some(&query),
            )
            .await
            .map(|response| response.status()),
        Err(error) => Err(error),
    };
    assert!(
        matches!(served, Err(Error::AccessDenied(_) | Error::Validation(_))),
        "a ten-year link was honoured: {served:?}"
    );
    // A short link works.
    let query = server
        .signed_query(&file, now + chrono::TimeDelta::minutes(5))
        .expect("signed");
    let response = server
        .serve(
            file.id,
            &axum::http::Method::GET,
            &axum::http::HeaderMap::new(),
            Some(&query),
        )
        .await
        .expect("served");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
}

/// Follow-up pass: the signature covers exact bytes, so only the canonical spelling of a
/// signed query is accepted (no sign, leading zeros or padding variants that multiply
/// cache keys).
#[test]
fn signature_queries_are_canonical() {
    let signer = UrlSigner::new(&KEY).expect("key");
    let at = chrono::Utc::now() + chrono::TimeDelta::hours(1);
    let signature = signer.sign("file", "files/x", Some(at)).expect("signed");
    let query = signature.query();
    assert!(Signature::from_query(&query).is_ok());
    for variant in [
        query.replace("expires=", "expires=+"),
        query.replace("expires=", "expires=0"),
        format!("{query}="),
        format!("{query}%3D"),
    ] {
        assert!(
            Signature::from_query(&variant).is_err(),
            "non-canonical query accepted: {variant}"
        );
    }
}

/// Follow-up pass: every response of the file server, including `405`, carries
/// `nosniff` and the sandboxing CSP.
#[corlith_db::test]
async fn method_not_allowed_responses_carry_the_safety_headers(db: Db) {
    let env = env(db).await;
    let file = env
        .media
        .upload(
            &request("a.txt", None, None),
            &b"text\n"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored")
        .file;
    let response = server(&env)
        .serve(
            file.id,
            &axum::http::Method::POST,
            &axum::http::HeaderMap::new(),
            None,
        )
        .await
        .expect("answered");
    assert_eq!(
        response.status(),
        axum::http::StatusCode::METHOD_NOT_ALLOWED
    );
    let headers = response.headers();
    assert_eq!(
        headers
            .get(axum::http::header::X_CONTENT_TYPE_OPTIONS)
            .map(|v| v.as_bytes()),
        Some(&b"nosniff"[..])
    );
    assert!(headers.contains_key(axum::http::header::CONTENT_SECURITY_POLICY));
}

// --- Derivatives as an exhaustion vector ---------------------------------------------

/// Follow-up pass: anonymous visitors requesting many signed derivative URLs at once
/// queued unbounded image work behind the shared image permits (every request waited,
/// holding its connection, and uploads queued behind them). Waiting image work is
/// bounded: past the bound a request is refused at once as busy.
#[corlith_db::test]
async fn derivative_requests_cannot_queue_unbounded_image_work(db: Db) {
    let env = env(db).await;
    let media = env.media.clone().with_image_concurrency(1);
    let rendition = corlith_media::ImageRendition::new(
        name("card"),
        vec![corlith_media::Operation::Scale {
            width: Some(64),
            height: None,
            upscale: false,
        }],
    );
    let derivatives = corlith_media::Derivatives::new(
        media.clone(),
        vec![rendition],
        UrlSigner::new(&KEY).expect("key"),
    )
    .expect("renditions");
    let policy = UploadPolicy {
        duplicates: DuplicatePolicy::Allow,
        ..images_only()
    };
    let mut requests = Vec::new();
    for n in 0..48u32 {
        let file = media
            .upload(
                &request("p.png", None, None),
                &png(400 + n, 400)[..],
                &policy,
            )
            .await
            .expect("stored")
            .file;
        let url = derivatives
            .url("/files/renditions", "card", &file, None)
            .expect("signed");
        let (_, query) = url.split_once('?').expect("a query");
        requests.push((file.id, Signature::from_query(query).expect("parsed")));
    }
    let tasks: Vec<_> = requests
        .into_iter()
        .map(|(id, signature)| {
            let derivatives = derivatives.clone();
            tokio::spawn(async move { derivatives.resolve("card", id, &signature).await })
        })
        .collect();
    let mut busy = 0;
    for task in tasks {
        match task.await.expect("joined") {
            Ok(_) => {}
            Err(Error::Conflict(_)) => busy += 1,
            Err(other) => panic!("unexpected failure: {other}"),
        }
    }
    assert!(
        busy > 0,
        "48 derivative requests all queued for one image permit"
    );
}

// --- Derivatives of thin images --------------------------------------------------------

/// Follow-up pass: "scale and crop" resized a source to cover the target box before
/// cropping, so a 4000×1 image (well within the upload limits) scaled and cropped to
/// 1000×1000 asked for a 4,000,000×1000 intermediate: billions of bytes, an allocation
/// failure that aborts the process, triggered by any visitor holding a derivative URL.
#[test]
fn thin_image_scale_and_crop_is_bounded_in_memory() {
    if memory::child_case().is_some() {
        return;
    }
    let measured = memory::measure("thin_child", "thin", Duration::from_secs(120));
    assert!(
        measured.peak <= 64 * MIB,
        "the thin derivative peaked at {} MiB ({measured:?})",
        measured.peak / MIB
    );
}

#[test]
fn thin_child() {
    if memory::child_case().as_deref() != Some("thin") {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("thin.png");
    std::fs::write(&input, png(4000, 1)).expect("written");
    let rendition = corlith_media::ImageRendition::new(
        name("square"),
        vec![corlith_media::Operation::ScaleAndCrop {
            width: 1000,
            height: 1000,
        }],
    );
    let limits = ImageLimits {
        max_alloc_bytes: 64 * MIB as u64,
        ..ImageLimits::default()
    };
    let base = memory::start(&ALLOCATOR);
    let outcome = corlith_media::image::derive(
        &input,
        &dir.path().join("out.png"),
        corlith_media::RasterFormat::Png,
        &rendition,
        &limits,
    );
    let peak = memory::peak_since(&ALLOCATOR, base);
    memory::report(
        peak,
        &match outcome {
            Ok(info) => format!("accepted:{}x{}", info.width, info.height),
            Err(error) => format!("refused:{error}"),
        },
    );
}

// --- Quotas under concurrency ----------------------------------------------------------

/// Follow-up pass (verification, no defect found): concurrent uploads by one user never
/// exceed the file quota, on every database.
#[corlith_db::test]
async fn concurrent_uploads_never_exceed_the_quota(db: Db) {
    let env = env(db).await;
    let media = env.media.clone().with_quotas(corlith_media::Quotas {
        user_files: Some(3),
        ..corlith_media::Quotas::default()
    });
    let owner = Some(Uuid::now_v7());
    let policy = UploadPolicy {
        duplicates: DuplicatePolicy::Allow,
        ..UploadPolicy::default()
    };
    let tasks: Vec<_> = (0..8)
        .map(|n| {
            let (media, policy) = (media.clone(), policy.clone());
            tokio::spawn(async move {
                let body = format!("file number {n}\n").into_bytes();
                media
                    .upload(&request("n.txt", None, owner), &body[..], &policy)
                    .await
            })
        })
        .collect();
    let mut stored = 0;
    for task in tasks {
        if task.await.expect("joined").is_ok() {
            stored += 1;
        }
    }
    assert_eq!(stored, 3);
    assert_eq!(env.files.usage(owner).await.expect("usage").files, 3);
}
