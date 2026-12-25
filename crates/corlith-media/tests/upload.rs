//! The upload pipeline against hostile inputs, on whichever database `TEST_DATABASE_URL`
//! selects.

mod common;

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::task::{Context, Poll};

use async_trait::async_trait;
use common::*;
use corlith_core::{Error, HookBus, Result, handler_fn};
use corlith_db::Db;
use corlith_media::{
    ByteRange, ByteReader, ClientKey, DuplicatePolicy, ImageLimits, MediaService, ObjectMeta,
    Quotas, Requester, ScanSubject, ScanVerdict, Scanner, Storage, StorageKey, StorageRegistry,
    UploadPolicy, Visibility,
};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, ReadBuf};
use uuid::Uuid;

fn message(error: &Error) -> String {
    match error {
        Error::Validation(errors) => errors.get("file").join("; "),
        other => other.to_string(),
    }
}

/// Assert an upload of `bytes` as `filename` (declared `declared`) is refused with a
/// message containing `needle`, and that nothing was kept.
async fn refused(
    env: &Env,
    filename: &str,
    declared: Option<&str>,
    bytes: &[u8],
    policy: &UploadPolicy,
    needle: &str,
) {
    let before = env.files.usage(None).await.expect("usage").files;
    let outcome = env
        .media
        .upload(&request(filename, declared, None), bytes, policy)
        .await;
    let error = outcome.expect_err(&format!("{filename} must be refused"));
    assert!(matches!(error, Error::Validation(_)), "{filename}: {error}");
    let text = message(&error);
    assert!(
        text.contains(needle),
        "{filename}: expected {needle:?} in {text:?}"
    );
    assert!(env.staging_is_empty(), "{filename}: staging cleaned up");
    assert_eq!(env.files.usage(None).await.expect("usage").files, before);
}

/// An endless stream of `byte`s that counts what it handed out.
struct Endless {
    sent: Arc<AtomicU64>,
}

impl AsyncRead for Endless {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let n = buf.remaining().min(16 * 1024);
        buf.put_slice(&vec![b'a'; n]);
        self.sent.fetch_add(n as u64, Ordering::SeqCst);
        Poll::Ready(Ok(()))
    }
}

/// A body that fails half way, like a dropped connection.
struct Broken;

impl AsyncRead for Broken {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Ready(Err(std::io::Error::other("connection reset")))
    }
}

#[corlith_db::test]
async fn stores_a_valid_image_with_a_generated_key(db: Db) {
    let env = env(db).await;
    let owner = Uuid::now_v7();
    let bytes = png(40, 20);
    let upload = env
        .media
        .upload(
            &request("../../Holiday Photo.PNG", Some("image/png"), Some(owner)),
            &bytes[..],
            &images_only(),
        )
        .await
        .expect("stored");
    let file = upload.file;
    assert!(!upload.duplicate);
    assert_eq!(file.mime, "image/png");
    assert_eq!(file.filename, "Holiday Photo.PNG");
    assert_eq!((file.width, file.height), (Some(40), Some(20)));
    assert_eq!(file.owner_id, Some(owner));
    assert_eq!(file.status, corlith_media::FileStatus::Temporary);
    assert!(file.storage_key.as_str().starts_with("files/"));
    assert!(!file.storage_key.as_str().to_lowercase().contains("holiday"));
    let stored = read_all(env.local.as_ref(), &file.storage_key).await;
    assert_eq!(stored.len() as u64, file.size);
    assert_eq!(hex::encode(sha2_digest(&stored)), file.sha256);
    assert_eq!(env.files.get(file.id).await.expect("recorded"), file);
    assert!(env.staging_is_empty());
    let usage = env.files.usage(Some(owner)).await.expect("usage");
    assert_eq!((usage.files, usage.bytes), (1, file.size));
    // Every supported raster format goes through.
    for (name, bytes) in [
        ("a.jpg", jpeg(9, 9)),
        ("a.gif", gif(9, 9)),
        ("a.webp", webp(9, 9)),
    ] {
        let upload = env
            .media
            .upload(&request(name, None, None), &bytes[..], &images_only())
            .await;
        assert!(upload.is_ok(), "{name}: {:?}", upload.err());
    }
    // Text and PDF with the default policy; text keeps its bytes exactly.
    let text = b"plain notes\n".to_vec();
    let upload = env
        .media
        .upload(
            &request("notes.txt", Some("text/plain; charset=utf-8"), None),
            &text[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored");
    assert_eq!(
        read_all(env.local.as_ref(), &upload.file.storage_key).await,
        text
    );
    let pdf = b"%PDF-1.7\n1 0 obj\n".to_vec();
    assert!(
        env.media
            .upload(
                &request("r.pdf", None, None),
                &pdf[..],
                &UploadPolicy::default()
            )
            .await
            .is_ok()
    );
}

fn sha2_digest(bytes: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).to_vec()
}

#[corlith_db::test]
async fn hostile_types_names_and_sizes_are_refused(db: Db) {
    let env = env(db).await;
    let images = images_only();
    let all = UploadPolicy::default();
    let png = png(4, 4);
    // Declared type, extension and content must agree.
    refused(
        &env,
        "x.png",
        Some("image/jpeg"),
        &png,
        &images,
        "sent as image/jpeg",
    )
    .await;
    refused(&env, "x.jpg", None, &png, &images, "extension .jpg").await;
    refused(&env, "shell.php", None, &png, &images, "extension .php").await;
    refused(
        &env,
        "x.png.php",
        Some("image/png"),
        &png,
        &images,
        "extension .php",
    )
    .await;
    refused(&env, "noextension", None, &png, &images, "extension").await;
    // Dangerous content, whatever it is called.
    refused(
        &env,
        "page.txt",
        Some("text/plain"),
        b"<!DOCTYPE html><script>alert(1)</script>",
        &all,
        "never accepted",
    )
    .await;
    refused(
        &env,
        "cat.jpg",
        Some("image/jpeg"),
        b"<html><body onload=x>",
        &images,
        "never accepted",
    )
    .await;
    refused(
        &env,
        "tool.jpg",
        None,
        b"MZ\x90\0\x03\0\0\0",
        &images,
        "Windows executable",
    )
    .await;
    refused(
        &env,
        "run.txt",
        None,
        b"#!/bin/sh\nrm -rf /\n",
        &all,
        "script",
    )
    .await;
    refused(&env, "x.txt", None, b"\x7FELF\x02\x01\x01", &all, "ELF").await;
    refused(
        &env,
        "x.svg",
        None,
        b"<?xml version='1.0'?><svg><script>x</script></svg>",
        &all,
        "not allowed",
    )
    .await;
    // A GIF header followed by script: sniffed as GIF, then refused by the image checks.
    refused(
        &env,
        "poly.gif",
        None,
        b"GIF89a<script>alert(1)</script>",
        &images,
        "",
    )
    .await;
    // A valid GIF with script appended: stored re-encoded, without the payload.
    let mut polyglot = gif(4, 4);
    polyglot.extend_from_slice(b"<script>alert(1)</script>");
    let upload = env
        .media
        .upload(&request("poly.gif", None, None), &polyglot[..], &images)
        .await
        .expect("a valid image");
    let stored = read_all(env.local.as_ref(), &upload.file.storage_key).await;
    assert!(!contains(&stored, b"<script"));
    env.files
        .delete(upload.file.id, &env.storages)
        .await
        .expect("deleted");
    // Allowed lists and unknown content.
    refused(&env, "r.pdf", None, b"%PDF-1.7", &images, "not allowed").await;
    refused(
        &env,
        "blob.bin",
        None,
        &[0, 1, 2, 3, 0, 0, 7],
        &all,
        "not accepted",
    )
    .await;
    refused(&env, "empty.txt", None, b"", &all, "empty").await;
    // Size limit, enforced while streaming: an endless body stops right after the limit.
    let small = UploadPolicy {
        max_bytes: 100_000,
        ..all.clone()
    };
    let sent = Arc::new(AtomicU64::new(0));
    let error = env
        .media
        .upload(
            &request("big.txt", None, None),
            Endless {
                sent: Arc::clone(&sent),
            },
            &small,
        )
        .await
        .expect_err("too large");
    assert!(message(&error).contains("larger than this site takes"));
    assert!(
        sent.load(Ordering::SeqCst) < 100_000 + 64 * 1024 + 16 * 1024,
        "stopped reading early"
    );
    assert!(env.staging_is_empty());
    let error = env
        .media
        .upload(&request("x.txt", None, None), Broken, &all)
        .await
        .expect_err("interrupted");
    assert!(message(&error).contains("interrupted"));
    // A policy that allows something unsupported is refused before reading anything.
    let html = UploadPolicy {
        allowed_types: vec!["text/html".into()],
        ..all.clone()
    };
    assert!(matches!(
        env.media
            .upload(&request("x.html", None, None), &b"<p>"[..], &html)
            .await,
        Err(Error::Config(_))
    ));
}

#[corlith_db::test]
async fn svg_is_accepted_only_when_static(db: Db) {
    let env = env(db).await;
    let policy = UploadPolicy {
        allowed_types: vec!["image/svg+xml".into()],
        ..UploadPolicy::default()
    };
    let clean = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#09f"/></svg>"##;
    let upload = env
        .media
        .upload(
            &request("logo.svg", Some("image/svg+xml"), None),
            &clean[..],
            &policy,
        )
        .await
        .expect("static SVG accepted");
    assert_eq!(upload.file.mime, "image/svg+xml");
    assert_eq!(upload.file.width, None, "SVG is not decoded");
    refused(
        &env,
        "x.svg",
        None,
        br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#,
        &policy,
        "event handler",
    )
    .await;
    refused(
        &env,
        "x.svg",
        None,
        br#"<svg xmlns="http://www.w3.org/2000/svg"><use href="https://evil.example/#x"/></svg>"#,
        &policy,
        "external",
    )
    .await;
    let mut huge = b"<svg>".to_vec();
    huge.resize(corlith_media::svg::MAX_SVG_BYTES + 10, b' ');
    refused(&env, "x.svg", None, &huge, &policy, "too large").await;
}

#[corlith_db::test]
async fn decompression_bombs_are_refused_before_decoding(db: Db) {
    let env = env(db).await;
    let images = images_only();
    // Headers claiming enormous canvases over a few bytes of data.
    refused(
        &env,
        "bomb.png",
        None,
        &png_claiming(100_000, 100_000),
        &images,
        "limit",
    )
    .await;
    refused(
        &env,
        "bomb.jpg",
        None,
        &jpeg_claiming(65_000, 65_000),
        &images,
        "limit",
    )
    .await;
    refused(
        &env,
        "bomb.gif",
        None,
        &gif_claiming(65_000, 65_000),
        &images,
        "limit",
    )
    .await;
    refused(
        &env,
        "bomb.webp",
        None,
        &webp_claiming(16_384, 16_384),
        &images,
        "limit",
    )
    .await;
    // Within width and height but over the pixel budget.
    let tight = UploadPolicy {
        image: ImageLimits {
            max_pixels: 10_000,
            ..ImageLimits::default()
        },
        ..images.clone()
    };
    refused(&env, "wide.png", None, &png(200, 200), &tight, "pixels").await;
    // Animations: frame count and total pixels.
    let frames = UploadPolicy {
        image: ImageLimits {
            max_frames: 3,
            ..ImageLimits::default()
        },
        ..images.clone()
    };
    refused(
        &env,
        "anim.gif",
        None,
        &animated_gif(8, 8, 5),
        &frames,
        "frames",
    )
    .await;
    let total = UploadPolicy {
        image: ImageLimits {
            max_total_pixels: 64 * 3,
            ..ImageLimits::default()
        },
        ..images.clone()
    };
    refused(
        &env,
        "anim.gif",
        None,
        &animated_gif(8, 8, 4),
        &total,
        "frames",
    )
    .await;
    // An animation inside the limits is flattened by default, also when metadata is
    // kept; kept animations keep their frames; refused ones are refused.
    use image::AnimationDecoder;
    let frames_of = |bytes: Vec<u8>| {
        image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
            .expect("gif")
            .into_frames()
            .count()
    };
    for (strip_metadata, animation, expected) in [
        (true, corlith_media::Animation::Flatten, 1),
        (false, corlith_media::Animation::Flatten, 1),
        (true, corlith_media::Animation::Keep, 3),
        (false, corlith_media::Animation::Keep, 3),
    ] {
        let policy = UploadPolicy {
            strip_metadata,
            image: ImageLimits {
                animation,
                ..ImageLimits::default()
            },
            ..images.clone()
        };
        let upload = env
            .media
            .upload(
                &request("ok.gif", None, None),
                &animated_gif(8, 8, 3)[..],
                &policy,
            )
            .await
            .expect("stored");
        let stored = read_all(env.local.as_ref(), &upload.file.storage_key).await;
        assert_eq!(
            frames_of(stored),
            expected,
            "{strip_metadata} {animation:?}"
        );
    }
    let refuse = UploadPolicy {
        image: ImageLimits {
            animation: corlith_media::Animation::Refuse,
            ..ImageLimits::default()
        },
        ..images.clone()
    };
    refused(
        &env,
        "anim.gif",
        None,
        &animated_gif(8, 8, 2),
        &refuse,
        "animated",
    )
    .await;
    assert!(
        env.media
            .upload(&request("still.gif", None, None), &gif(8, 8)[..], &refuse)
            .await
            .is_ok(),
        "a still GIF is not animated"
    );
    // The site's maximum dimensions.
    let max = UploadPolicy {
        max_width: Some(30),
        max_height: Some(30),
        ..images
    };
    refused(&env, "big.png", None, &png(31, 10), &max, "largest allowed").await;
    assert!(
        env.media
            .upload(&request("ok.png", None, None), &png(30, 30)[..], &max)
            .await
            .is_ok()
    );
}

#[corlith_db::test]
async fn exif_and_gps_are_stripped_and_orientation_applied(db: Db) {
    let env = env(db).await;
    let original = jpeg_with_exif(8, 4);
    assert!(contains(&original, b"Exif\0\0"));
    let upload = env
        .media
        .upload(
            &request("phone.jpg", None, None),
            &original[..],
            &images_only(),
        )
        .await
        .expect("stored");
    let stored = read_all(env.local.as_ref(), &upload.file.storage_key).await;
    assert!(!contains(&stored, b"Exif\0\0"), "EXIF removed");
    assert!(!contains(&stored, &[0x88, 0x25]), "no GPS pointer");
    // Rotated upright: 8×4 with orientation 6 is displayed 4×8.
    assert_eq!((upload.file.width, upload.file.height), (Some(4), Some(8)));
    let decoded = image::load_from_memory(&stored).expect("decodes");
    assert_eq!((decoded.width(), decoded.height()), (4, 8));
    // Keeping metadata stores the exact bytes (and still reports the displayed size).
    let keep = UploadPolicy {
        strip_metadata: false,
        duplicates: DuplicatePolicy::Allow,
        ..images_only()
    };
    let upload = env
        .media
        .upload(&request("phone.jpg", None, None), &original[..], &keep)
        .await
        .expect("stored");
    assert_eq!(
        read_all(env.local.as_ref(), &upload.file.storage_key).await,
        original
    );
    assert_eq!((upload.file.width, upload.file.height), (Some(4), Some(8)));
}

/// What is kept outside the library (visitors' files): nothing the picture's file says beside the
/// picture, but its colours, and the right way up. A damaged one is refused or comes out clean.
#[corlith_db::test]
async fn a_telephones_picture_keeps_its_colours_and_nothing_it_says(db: Db) {
    use image::{GenericImageView, ImageFormat};
    let env = env(db).await;
    let said: [&[u8]; 6] = [
        b"PhoneCam",
        b"XmpPlace",
        b"IptcPlace",
        b"SaidPlace",
        // The place, as EXIF has it.
        &[0, 0, 0, 52, 0, 0, 0, 1, 0, 0, 0, 30],
        &[0x88, 0x25, 0, 4],
    ];
    let examine = async |name: &str, bytes: Vec<u8>| {
        let policy = UploadPolicy::default();
        let requester = Requester::anonymous(ClientKey::Unknown);
        env.media.examine(requester, name, bytes, &policy).await
    };
    for (name, format, sayings) in [
        ("a.jpg", ImageFormat::Jpeg, 6),
        ("a.png", ImageFormat::Png, 5),
        ("a.webp", ImageFormat::WebP, 4),
    ] {
        let sent = phone_picture(format);
        let there = said.iter().filter(|said| contains(&sent, said)).count();
        assert_eq!(there, sayings, "{name}: or its absence says nothing");
        let (_, kept) = examine(name, sent.clone()).await.expect(name);
        for said in said {
            assert!(!contains(&kept, said), "{name}: {said:?}");
        }
        let mut decoder = image::ImageReader::with_format(std::io::Cursor::new(&kept), format)
            .into_decoder()
            .expect(name);
        let profile = image::ImageDecoder::icc_profile(&mut decoder).expect(name);
        assert_eq!(profile.as_deref(), Some(PROFILE), "{name}");
        // Turned to the right: what was left is above.
        let shown = image::load_from_memory(&kept).expect(name);
        assert_eq!(shown.dimensions(), (4, 8), "{name}");
        let (above, below) = (shown.get_pixel(1, 1).0, shown.get_pixel(1, 6).0);
        assert!(above[0] > 200 && above[2] < 60, "{name}: {above:?}");
        assert!(below[2] > 200 && below[0] < 60, "{name}: {below:?}");

        for cut in (12..sent.len()).step_by(7) {
            if let Ok((_, kept)) = examine(name, sent[..cut].to_vec()).await {
                for said in said {
                    assert!(!contains(&kept, said), "{name} cut at {cut}: {said:?}");
                }
            }
        }
        let start = examine(name, sent[..60].to_vec()).await;
        assert!(matches!(start, Err(Error::Validation(_))), "{name}");
    }
    // Metadata that is itself damaged costs nobody their picture.
    let mut sent = phone_picture(ImageFormat::Jpeg);
    let at = sent
        .windows(4)
        .position(|part| part == b"MM\0\x2A")
        .expect("EXIF");
    sent[at + 4..at + 8].copy_from_slice(&[0xFF; 4]);
    let (_, kept) = examine("a.jpg", sent).await.expect("a picture");
    assert!(!contains(&kept, b"PhoneCam"));
    assert!(env.staging_is_empty());
}

#[corlith_db::test]
async fn duplicates_follow_the_policy(db: Db) {
    let env = env(db).await;
    let owner = Some(Uuid::now_v7());
    let bytes = b"same content\n".to_vec();
    let all = UploadPolicy::default();
    let first = env
        .media
        .upload(&request("a.txt", None, owner), &bytes[..], &all)
        .await
        .expect("stored");
    let again = env
        .media
        .upload(&request("b.txt", None, owner), &bytes[..], &all)
        .await
        .expect("reused");
    assert!(again.duplicate);
    assert_eq!(again.file.id, first.file.id);
    // Another owner gets their own file.
    let other = env
        .media
        .upload(&request("a.txt", None, None), &bytes[..], &all)
        .await
        .expect("stored");
    assert!(!other.duplicate);
    let reject = UploadPolicy {
        duplicates: DuplicatePolicy::Reject,
        ..all.clone()
    };
    let error = env
        .media
        .upload(&request("c.txt", None, owner), &bytes[..], &reject)
        .await
        .expect_err("refused");
    assert!(message(&error).contains("already uploaded"));
    let allow = UploadPolicy {
        duplicates: DuplicatePolicy::Allow,
        ..all
    };
    let copy = env
        .media
        .upload(&request("d.txt", None, owner), &bytes[..], &allow)
        .await
        .expect("stored");
    assert_ne!(copy.file.id, first.file.id);
}

#[corlith_db::test]
async fn quotas_hold_per_user_and_site_and_are_released(db: Db) {
    let env = env(db).await;
    let media = env.media.clone().with_quotas(Quotas {
        user_bytes: Some(30),
        user_files: Some(2),
        site_bytes: Some(1000),
        site_files: None,
    });
    let alice = Some(Uuid::now_v7());
    let bob = Some(Uuid::now_v7());
    let policy = UploadPolicy {
        duplicates: DuplicatePolicy::Allow,
        ..UploadPolicy::default()
    };
    let a = media
        .upload(&request("a.txt", None, alice), &b"0123456789"[..], &policy)
        .await
        .expect("stored");
    media
        .upload(&request("b.txt", None, alice), &b"0123456789"[..], &policy)
        .await
        .expect("stored");
    let error = media
        .upload(&request("c.txt", None, alice), &b"x"[..], &policy)
        .await
        .expect_err("file quota");
    assert!(message(&error).contains("file quota"));
    let error = media
        .upload(&request("big.txt", None, bob), &[b'b'; 31][..], &policy)
        .await
        .expect_err("byte quota");
    assert!(message(&error).contains("storage quota"));
    assert_eq!(
        media
            .files()
            .delete(a.file.id, media.storages())
            .await
            .expect("deleted")
            .map(|deleted| deleted.pending),
        Some(0)
    );
    assert!(
        !env.local
            .exists(&a.file.storage_key)
            .await
            .expect("checked")
    );
    media
        .upload(&request("c.txt", None, alice), &b"x"[..], &policy)
        .await
        .expect("room again");
    let site = UploadPolicy {
        duplicates: DuplicatePolicy::Allow,
        ..UploadPolicy::default()
    };
    let tiny_site = env.media.clone().with_quotas(Quotas {
        site_bytes: Some(25),
        ..Quotas::default()
    });
    let error = tiny_site
        .upload(&request("s.txt", None, None), &[b's'; 20][..], &site)
        .await
        .expect_err("site quota");
    assert!(message(&error).contains("site's storage quota"));
    let site_files = env.media.clone().with_quotas(Quotas {
        site_files: Some(2),
        ..Quotas::default()
    });
    let error = site_files
        .upload(&request("s.txt", None, None), &b"s"[..], &site)
        .await
        .expect_err("site files");
    assert!(message(&error).contains("site's file quota"));
}

#[derive(Debug)]
struct FakeScanner {
    verdict: Result<ScanVerdict>,
    seen: AtomicUsize,
}

#[async_trait]
impl Scanner for FakeScanner {
    async fn scan(&self, subject: &ScanSubject<'_>) -> Result<ScanVerdict> {
        assert!(subject.path.exists());
        assert_eq!(subject.sha256.len(), 64);
        self.seen.fetch_add(1, Ordering::SeqCst);
        match &self.verdict {
            Ok(verdict) => Ok(verdict.clone()),
            Err(_) => Err(Error::storage("daemon down")),
        }
    }
}

#[corlith_db::test]
async fn scanners_and_the_scan_hook_fail_closed(db: Db) {
    let env = env(db).await;
    let policy = UploadPolicy::default();
    // Plain text standing in for a malicious file (a real test signature would be
    // quarantined by the host's own antivirus before the test could read it back).
    let eicar = b"pretend this is malware\n";
    for (verdict, ok) in [
        (Ok(ScanVerdict::Clean), true),
        (Ok(ScanVerdict::Infected("EICAR test file".into())), false),
        (Err(Error::storage("down")), false),
    ] {
        let scanner = Arc::new(FakeScanner {
            verdict,
            seen: AtomicUsize::new(0),
        });
        let media = env.media.clone().with_scanner(scanner.clone());
        let outcome = media
            .upload(
                &request("e.txt", None, Some(Uuid::now_v7())),
                &eicar[..],
                &policy,
            )
            .await;
        assert_eq!(outcome.is_ok(), ok, "{outcome:?}");
        assert_eq!(scanner.seen.load(Ordering::SeqCst), 1);
        if let Err(error) = outcome {
            assert!(message(&error).contains("content scanner"));
        }
    }
    let replies: [(Value, bool); 4] = [
        (json!({"verdict": "clean"}), true),
        (
            json!({"verdict": "infected", "reason": "matched rule 7"}),
            false,
        ),
        (json!({"verdict": "maybe"}), false),
        (json!({}), false),
    ];
    for (reply, ok) in replies {
        let bus = Arc::new(HookBus::new());
        bus.register(
            corlith_media::HOOK_SCAN,
            "scanner",
            0,
            handler_fn(move |payload: Value| {
                let reply = reply.clone();
                async move {
                    assert_eq!(payload["mime"], "text/plain");
                    assert_eq!(payload["verdict"], "clean");
                    // What the content is, never who uploaded it or its name: the hook is
                    // open to plugins.
                    let mut keys: Vec<&str> = payload
                        .as_object()
                        .map(|o| o.keys().map(String::as_str).collect())
                        .unwrap_or_default();
                    keys.sort_unstable();
                    assert_eq!(keys, ["mime", "sha256", "size", "verdict"]);
                    let mut out = payload;
                    if let (Some(out), Some(reply)) = (out.as_object_mut(), reply.as_object()) {
                        out.remove("verdict");
                        out.extend(reply.clone());
                    }
                    Ok(out)
                }
            }),
        );
        let media = env.media.clone().with_hooks(bus);
        let outcome = media
            .upload(
                &request("e.txt", None, Some(Uuid::now_v7())),
                &eicar[..],
                &policy,
            )
            .await;
        assert_eq!(outcome.is_ok(), ok, "{outcome:?}");
    }
    let bus = Arc::new(HookBus::new());
    bus.register(
        corlith_media::HOOK_SCAN,
        "scanner",
        0,
        handler_fn(|_| async { Err(Error::plugin("crashed")) }),
    );
    let outcome = env
        .media
        .clone()
        .with_hooks(bus)
        .upload(
            &request("e.txt", None, Some(Uuid::now_v7())),
            &eicar[..],
            &policy,
        )
        .await;
    assert!(message(&outcome.expect_err("fails closed")).contains("unavailable"));
    // A bus without scan handlers changes nothing.
    let quiet = env.media.clone().with_hooks(Arc::new(HookBus::new()));
    assert!(
        quiet
            .upload(
                &request("e.txt", None, Some(Uuid::now_v7())),
                &eicar[..],
                &policy
            )
            .await
            .is_ok()
    );
}

/// A backend whose writes fail.
#[derive(Debug)]
struct FailingStorage;

#[async_trait]
impl Storage for FailingStorage {
    async fn put(&self, _key: &StorageKey, _body: ByteReader) -> Result<ObjectMeta> {
        Err(Error::storage("disk full"))
    }
    async fn get(&self, _key: &StorageKey, _range: Option<ByteRange>) -> Result<ByteReader> {
        Err(Error::not_found("file"))
    }
    async fn delete(&self, _key: &StorageKey) -> Result<()> {
        Ok(())
    }
    async fn metadata(&self, _key: &StorageKey) -> Result<Option<ObjectMeta>> {
        Ok(None)
    }
}

#[corlith_db::test]
async fn a_failed_write_leaves_no_record_and_private_files_use_their_backend(db: Db) {
    let env = env(db).await;
    let storages = env
        .storages
        .clone()
        .with("broken", Arc::new(FailingStorage))
        .expect("registered");
    let media = MediaService::new(env.files.clone(), storages, "local")
        .expect("service")
        .with_private_backend("broken")
        .expect("known backend")
        .with_temp_dir(env.staging())
        .with_image_concurrency(1);
    let owner = Some(Uuid::now_v7());
    let mut private = request("secret.txt", None, owner);
    private.visibility = Visibility::Private;
    let error = media
        .upload(&private, &b"secret"[..], &UploadPolicy::default())
        .await
        .expect_err("write fails");
    assert!(matches!(error, Error::Storage(_)));
    assert_eq!(
        env.files.usage(owner).await.expect("usage").files,
        0,
        "quota released"
    );
    let public = media
        .upload(
            &request("open.txt", None, owner),
            &b"open"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored");
    assert_eq!(public.file.backend, "local");
    assert!(MediaService::new(env.files.clone(), StorageRegistry::new(), "local").is_err());
    assert!(media.clone().with_private_backend("nope").is_err());
}
