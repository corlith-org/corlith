//! Serving files and derivatives: headers, conditional and range requests, signatures.

mod common;

use std::time::Duration;

use axum::body::to_bytes;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use chrono::TimeDelta;
use common::*;
use corlith_cache::Clock;
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_media::{
    Derivatives, FileServer, ImageRendition, Operation, RasterFormat, ServeOptions, Signature,
    Storage, UploadPolicy, UrlSigner, Visibility,
};
use uuid::Uuid;

fn server(env: &Env) -> FileServer {
    FileServer::new(
        env.media.clone(),
        UrlSigner::new(&KEY).expect("key"),
        ServeOptions {
            public_max_age: 600,
        },
    )
}

fn headers(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.insert(
            name.clone(),
            HeaderValue::from_str(value).expect("valid header"),
        );
    }
    map
}

fn get(response: &axum::http::Response<axum::body::Body>, name: header::HeaderName) -> String {
    response
        .headers()
        .get(name)
        .map(|v| v.to_str().expect("ascii").to_owned())
        .unwrap_or_default()
}

async fn read_body(response: axum::http::Response<axum::body::Body>) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec()
}

#[corlith_db::test]
async fn public_files_are_served_with_safe_headers(db: Db) {
    let env = env(db).await;
    let server = server(&env);
    let text = b"0123456789abcdefghij".to_vec();
    let file = env
        .media
        .upload(
            &request("notes \"v2\".txt", None, None),
            &text[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored")
        .file;
    let response = server
        .serve(file.id, &Method::GET, &HeaderMap::new(), None)
        .await
        .expect("served");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(get(&response, header::CONTENT_TYPE), "text/plain");
    assert_eq!(get(&response, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(
        get(&response, header::CONTENT_SECURITY_POLICY),
        "default-src 'none'; sandbox"
    );
    assert!(
        get(&response, header::CONTENT_DISPOSITION)
            .starts_with("inline; filename=\"notes v2.txt\"")
    );
    assert_eq!(
        get(&response, header::CACHE_CONTROL),
        "public, max-age=600, must-revalidate"
    );
    assert_eq!(get(&response, header::ETAG), format!("\"{}\"", file.sha256));
    assert_eq!(get(&response, header::ACCEPT_RANGES), "bytes");
    assert_eq!(get(&response, header::CONTENT_LENGTH), "20");
    assert!(!get(&response, header::LAST_MODIFIED).is_empty());
    let etag = get(&response, header::ETAG);
    let modified = get(&response, header::LAST_MODIFIED);
    assert_eq!(read_body(response).await, text);

    // HEAD: headers, no body.
    let head = server
        .serve(file.id, &Method::HEAD, &HeaderMap::new(), None)
        .await
        .expect("served");
    assert_eq!(get(&head, header::CONTENT_LENGTH), "20");
    assert!(read_body(head).await.is_empty());
    // Other methods.
    let post = server
        .serve(file.id, &Method::POST, &HeaderMap::new(), None)
        .await
        .expect("answered");
    assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(get(&post, header::ALLOW), "GET, HEAD");

    // Conditional requests.
    let not_modified = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::IF_NONE_MATCH, &etag)]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
    assert!(read_body(not_modified).await.is_empty());
    let changed = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::IF_NONE_MATCH, "\"other\"")]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(changed.status(), StatusCode::OK);
    let since = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::IF_MODIFIED_SINCE, &modified)]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(since.status(), StatusCode::NOT_MODIFIED);

    // Ranges.
    let partial = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::RANGE, "bytes=5-9")]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(get(&partial, header::CONTENT_RANGE), "bytes 5-9/20");
    assert_eq!(get(&partial, header::CONTENT_LENGTH), "5");
    assert_eq!(read_body(partial).await, b"56789");
    let suffix = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::RANGE, "bytes=-3")]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(read_body(suffix).await, b"hij");
    let unsatisfiable = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::RANGE, "bytes=50-")]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(unsatisfiable.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(get(&unsatisfiable, header::CONTENT_RANGE), "bytes */20");
    // If-Range with a stale validator: the whole file.
    let stale = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[
                (header::RANGE, "bytes=0-1"),
                (header::IF_RANGE, "\"stale\""),
            ]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(stale.status(), StatusCode::OK);
    let current = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::RANGE, "bytes=0-1"), (header::IF_RANGE, &etag)]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(current.status(), StatusCode::PARTIAL_CONTENT);
    let by_date = server
        .serve(
            file.id,
            &Method::GET,
            &headers(&[(header::RANGE, "bytes=0-1"), (header::IF_RANGE, &modified)]),
            None,
        )
        .await
        .expect("served");
    assert_eq!(by_date.status(), StatusCode::PARTIAL_CONTENT);

    // Unknown files.
    assert!(matches!(
        server
            .serve(Uuid::now_v7(), &Method::GET, &HeaderMap::new(), None)
            .await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn non_inline_types_download_and_private_files_need_a_signature(db: Db) {
    let env = env(db).await;
    let server = server(&env);
    let pdf = b"%PDF-1.7\nsecret".to_vec();
    let mut private = request("report.pdf", None, Some(Uuid::now_v7()));
    private.visibility = Visibility::Private;
    let file = env
        .media
        .upload(&private, &pdf[..], &UploadPolicy::default())
        .await
        .expect("stored")
        .file;

    // No signature, a forged one, a permanent one, an expired one: refused.
    for query in [None, Some("sig=AAAA"), Some("expires=1&sig=AAAA")] {
        let outcome = server
            .serve(file.id, &Method::GET, &HeaderMap::new(), query)
            .await;
        assert!(matches!(outcome, Err(Error::AccessDenied(_))), "{query:?}");
    }
    let signer = UrlSigner::new(&KEY).expect("key");
    let forever = signer
        .sign("file", &format!("files/{}", file.id), None)
        .expect("signed");
    assert!(matches!(
        server
            .serve(
                file.id,
                &Method::GET,
                &HeaderMap::new(),
                Some(&forever.query())
            )
            .await,
        Err(Error::AccessDenied(_))
    ));
    let expires = env.clock.now() + TimeDelta::minutes(5);
    let query = server.signed_query(&file, expires).expect("signed");
    let response = server
        .serve(file.id, &Method::GET, &HeaderMap::new(), Some(&query))
        .await
        .expect("served with a signature");
    assert_eq!(get(&response, header::CACHE_CONTROL), "private, no-store");
    assert!(get(&response, header::CONTENT_DISPOSITION).starts_with("attachment; "));
    assert_eq!(get(&response, header::CONTENT_TYPE), "application/pdf");
    assert_eq!(read_body(response).await, pdf);
    // The signature is bound to this file.
    let other = env
        .media
        .upload(&private, &b"%PDF-1.7\nother"[..], &UploadPolicy::default())
        .await
        .expect("stored")
        .file;
    assert!(
        server
            .serve(other.id, &Method::GET, &HeaderMap::new(), Some(&query))
            .await
            .is_err()
    );
    // And it expires.
    env.clock.advance(Duration::from_secs(301));
    assert!(
        server
            .serve(file.id, &Method::GET, &HeaderMap::new(), Some(&query))
            .await
            .is_err()
    );
    // An access-checked route serves it without a signature, still privately.
    let response = server
        .serve_authorized(file.id, &Method::GET, &HeaderMap::new())
        .await
        .expect("served");
    assert_eq!(get(&response, header::CACHE_CONTROL), "private, no-store");
}

fn renditions() -> Vec<ImageRendition> {
    let name = |n: &str| Identifier::new(n).expect("valid");
    vec![
        ImageRendition::new(
            name("thumb"),
            vec![Operation::ScaleAndCrop {
                width: 10,
                height: 10,
            }],
        )
        .with_format(RasterFormat::Webp),
        ImageRendition::new(
            name("wide"),
            vec![
                Operation::Scale {
                    width: Some(20),
                    height: None,
                    upscale: false,
                },
                Operation::Crop {
                    width: 20,
                    height: 5,
                    anchor: corlith_media::Anchor::Bottom,
                },
            ],
        ),
        ImageRendition::new(
            name("exact"),
            vec![Operation::Resize {
                width: 7,
                height: 3,
            }],
        )
        .with_format(RasterFormat::Jpeg),
        ImageRendition::new(
            name("tl"),
            vec![
                Operation::Crop {
                    width: 5,
                    height: 5,
                    anchor: corlith_media::Anchor::TopLeft,
                },
                Operation::Crop {
                    width: 4,
                    height: 4,
                    anchor: corlith_media::Anchor::Top,
                },
                Operation::Crop {
                    width: 3,
                    height: 3,
                    anchor: corlith_media::Anchor::Center,
                },
            ],
        )
        .with_format(RasterFormat::Gif),
        ImageRendition::new(
            name("big"),
            vec![Operation::Scale {
                width: Some(400),
                height: None,
                upscale: true,
            }],
        )
        .with_format(RasterFormat::Png),
    ]
}

#[corlith_db::test]
async fn derivatives_need_a_signed_url_and_are_generated_once(db: Db) {
    let env = env(db).await;
    let server = server(&env);
    let signer = UrlSigner::new(&KEY).expect("key");
    let derivatives =
        Derivatives::new(env.media.clone(), renditions(), signer.clone()).expect("renditions");
    let image = env
        .media
        .upload(
            &request("cat.png", None, None),
            &png(40, 30)[..],
            &images_only(),
        )
        .await
        .expect("stored")
        .file;
    let url = derivatives
        .url("/files/renditions/", "thumb", &image, None)
        .expect("signed");
    assert!(url.starts_with(&format!("/files/renditions/thumb/{}?sig=", image.id)));
    let query = url.split_once('?').expect("query").1;

    let response = server
        .serve_derivative(
            &derivatives,
            "thumb",
            image.id,
            &Method::GET,
            &HeaderMap::new(),
            Some(query),
        )
        .await
        .expect("generated");
    assert_eq!(get(&response, header::CONTENT_TYPE), "image/webp");
    assert!(get(&response, header::CONTENT_DISPOSITION).contains("cat.webp"));
    let bytes = read_body(response).await;
    let decoded = image::load_from_memory(&bytes).expect("decodes");
    assert_eq!((decoded.width(), decoded.height()), (10, 10));

    // Tampering: another rendition, another file, a changed signature, no signature, an
    // unknown rendition.
    let wrong_rendition = server
        .serve_derivative(
            &derivatives,
            "wide",
            image.id,
            &Method::GET,
            &HeaderMap::new(),
            Some(query),
        )
        .await;
    assert!(matches!(wrong_rendition, Err(Error::AccessDenied(_))));
    let wrong_file = server
        .serve_derivative(
            &derivatives,
            "thumb",
            Uuid::now_v7(),
            &Method::GET,
            &HeaderMap::new(),
            Some(query),
        )
        .await;
    assert!(matches!(wrong_file, Err(Error::AccessDenied(_))));
    let mut forged = Signature::from_query(query).expect("parses");
    forged.value.replace_range(
        0..1,
        if forged.value.starts_with('A') {
            "B"
        } else {
            "A"
        },
    );
    assert!(
        server
            .serve_derivative(
                &derivatives,
                "thumb",
                image.id,
                &Method::GET,
                &HeaderMap::new(),
                Some(&forged.query())
            )
            .await
            .is_err()
    );
    assert!(
        server
            .serve_derivative(
                &derivatives,
                "thumb",
                image.id,
                &Method::GET,
                &HeaderMap::new(),
                None
            )
            .await
            .is_err()
    );
    assert!(matches!(
        server
            .serve_derivative(
                &derivatives,
                "huge_9999",
                image.id,
                &Method::GET,
                &HeaderMap::new(),
                Some(query)
            )
            .await,
        Err(Error::NotFound(_))
    ));

    // Concurrent first requests for one derivative render it once.
    let mut tasks = Vec::new();
    for _ in 0..6 {
        let derivatives = derivatives.clone();
        let image = image.clone();
        tasks.push(tokio::spawn(async move {
            derivatives.generate("wide", &image).await
        }));
    }
    let mut keys = Vec::new();
    for task in tasks {
        keys.push(task.await.expect("joined").expect("generated").storage_key);
    }
    keys.dedup();
    assert_eq!(keys.len(), 1);
    let wide = derivatives
        .generate("wide", &image)
        .await
        .expect("existing");
    let stored = read_all(env.local.as_ref(), &wide.storage_key).await;
    let decoded = image::load_from_memory(&stored).expect("decodes");
    assert_eq!((decoded.width(), decoded.height()), (20, 5));
    assert_eq!(wide.mime, "image/png", "the source format by default");
    for (rendition, size) in [("exact", (7, 3)), ("tl", (3, 3)), ("big", (400, 300))] {
        let record = derivatives
            .generate(rendition, &image)
            .await
            .expect("generated");
        let decoded =
            image::load_from_memory(&read_all(env.local.as_ref(), &record.storage_key).await)
                .expect("decodes");
        assert_eq!((decoded.width(), decoded.height()), size, "{rendition}");
    }
    // A derivative whose bytes vanished is rendered again.
    env.local.delete(&wide.storage_key).await.expect("deleted");
    let again = derivatives
        .generate("wide", &image)
        .await
        .expect("regenerated");
    assert!(env.local.exists(&again.storage_key).await.expect("checked"));
    // Deleting the file deletes its derivatives.
    assert_eq!(
        env.files
            .delete(image.id, &env.storages)
            .await
            .expect("deleted")
            .map(|deleted| (deleted.objects, deleted.pending)),
        Some((6, 0)),
        "the original and its five renditions, all confirmed gone"
    );
    assert!(!env.local.exists(&again.storage_key).await.expect("checked"));
}

#[corlith_db::test]
async fn derivative_rules_for_private_and_non_image_files(db: Db) {
    let env = env(db).await;
    let signer = UrlSigner::new(&KEY).expect("key");
    let derivatives = Derivatives::new(env.media.clone(), renditions(), signer.clone())
        .expect("renditions")
        .with_wait(Duration::from_secs(5))
        .with_limits(corlith_media::ImageLimits::default());
    assert!(derivatives.rendition("thumb").is_some());
    assert!(derivatives.rendition("nope").is_none());
    let text = env
        .media
        .upload(
            &request("a.txt", None, None),
            &b"text"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored")
        .file;
    assert!(derivatives.url("/s", "thumb", &text, None).is_err());
    assert!(derivatives.generate("thumb", &text).await.is_err());
    assert!(derivatives.url("/s", "nope", &text, None).is_err());
    let mut private = request("p.png", None, None);
    private.visibility = Visibility::Private;
    let image = env
        .media
        .upload(&private, &png(12, 12)[..], &images_only())
        .await
        .expect("stored")
        .file;
    assert!(
        derivatives.url("/s", "thumb", &image, None).is_err(),
        "private needs an expiry"
    );
    let expires = env.clock.now() + TimeDelta::minutes(1);
    let url = derivatives
        .url("/s", "thumb", &image, Some(expires))
        .expect("signed");
    let signature = Signature::from_query(url.split_once('?').expect("query").1).expect("parses");
    assert!(
        derivatives
            .resolve("thumb", image.id, &signature)
            .await
            .is_ok()
    );
    // A permanent signature (as for public files) is not enough for a private file.
    let forever = signer
        .sign(
            corlith_media::derivatives::PURPOSE,
            &format!("thumb/{}/{}", derivatives_digest(&derivatives), image.id),
            None,
        )
        .expect("signed");
    assert!(matches!(
        derivatives.resolve("thumb", image.id, &forever).await,
        Err(Error::AccessDenied(_))
    ));
    env.clock.advance(Duration::from_secs(61));
    assert!(
        derivatives
            .resolve("thumb", image.id, &signature)
            .await
            .is_err(),
        "expired"
    );
    // Duplicate or invalid renditions are refused.
    let mut twice = renditions();
    twice.push(renditions().remove(0));
    assert!(Derivatives::new(env.media.clone(), twice, signer.clone()).is_err());
    let invalid = vec![ImageRendition::new(
        Identifier::new("x").expect("valid"),
        Vec::new(),
    )];
    assert!(Derivatives::new(env.media.clone(), invalid, signer).is_err());
}

fn derivatives_digest(derivatives: &Derivatives) -> String {
    derivatives
        .rendition("thumb")
        .expect("defined")
        .digest()
        .expect("digest")
}
