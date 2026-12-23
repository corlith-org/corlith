//! Exploit tests for the fourth security review (F10a: limiter defaults; F10b: the deadline
//! inside codec compute) and the media crate's own adversarial pass (the header and
//! structure pre-walks must agree with what the decoders then do, for every format).

mod common;

use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::*;
use corlith_core::Error;
use corlith_media::image::{self as pipeline, structure};
use corlith_media::{
    Animation, ClientKey, ImageLimits, ImageWork, ImageWorkLimits, RasterFormat, Requester,
};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, RgbImage};
use uuid::Uuid;

fn anonymous(n: u8) -> Requester {
    Requester::anonymous(ClientKey::from_ip(IpAddr::V4(Ipv4Addr::new(
        198, 51, 100, n,
    ))))
}

fn user(n: u128) -> Requester {
    Requester::User(Uuid::from_u128(n))
}

/// Start a job for `requester` that runs until the returned sender is used or dropped.
fn hold(
    work: &ImageWork,
    requester: Requester,
) -> (
    tokio::task::JoinHandle<corlith_core::Result<()>>,
    mpsc::Sender<()>,
) {
    let (release, wait) = mpsc::channel::<()>();
    let work = work.clone();
    let task = tokio::spawn(async move {
        work.run(requester, Duration::from_secs(60), move || {
            let _ = wait.recv();
            Ok(())
        })
        .await
    });
    (task, release)
}

async fn settle() {
    for _ in 0..40 {
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Whether a quick job for `requester` starts within half a second.
async fn runs_promptly(work: &ImageWork, requester: Requester) -> bool {
    let quick = work.run(requester, Duration::from_secs(60), || Ok(()));
    matches!(
        tokio::time::timeout(Duration::from_millis(500), quick).await,
        Ok(Ok(()))
    )
}

/// F10a. Invariant: with the default limits, anonymous uploaders cannot hold every image
/// slot: a signed-in user's job still runs at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn f10a_anonymous_uploads_cannot_hold_every_slot() {
    let work = ImageWork::default();
    let mut held = Vec::new();
    for n in 0..16 {
        // Every anonymous client the attacker controls tries to take a slot.
        let (task, release) = hold(&work, anonymous(n));
        held.push((task, release));
    }
    settle().await;
    assert!(
        runs_promptly(&work, user(1)).await,
        "anonymous uploads hold every image slot"
    );
    drop(held);
}

/// F10a. Derivative generation (driven by visitors requesting derivative URLs) cannot hold
/// every slot either.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn f10a_derivative_generation_cannot_hold_every_slot() {
    let work = ImageWork::default();
    let held: Vec<_> = (0..16)
        .map(|_| hold(&work, Requester::Derivatives))
        .collect();
    settle().await;
    assert!(
        runs_promptly(&work, user(1)).await,
        "derivative generation holds every image slot"
    );
    drop(held);
}

/// F10a. Anonymous requesters are distinct by client key: one anonymous client at its
/// limit does not lock out every other anonymous uploader.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn f10a_one_anonymous_client_does_not_block_the_others() {
    let work = ImageWork::default();
    let per = work.limits().per_requester;
    let held: Vec<_> = (0..per).map(|_| hold(&work, anonymous(1))).collect();
    settle().await;
    let over = work
        .run(anonymous(1), Duration::from_secs(60), || Ok(()))
        .await;
    assert!(matches!(over, Err(Error::Conflict(_))), "{over:?}");
    // Client 1 is at its limit; client 2 is not, and the anonymous class has room.
    assert!(
        runs_promptly(&work, anonymous(2)).await,
        "another anonymous client was refused"
    );
    drop(held);
}

/// F10a. The defaults never let one requester or one class fill the site-wide slots.
#[test]
fn f10a_default_limits_reserve_capacity() {
    let limits = ImageWorkLimits::default();
    assert!(limits.per_requester < limits.running, "{limits:?}");
    assert!(limits.anonymous < limits.running, "{limits:?}");
    assert!(limits.derivatives < limits.running, "{limits:?}");
    assert!(limits.users < limits.running, "{limits:?}");
    assert!(
        limits.anonymous + limits.derivatives < limits.running,
        "nothing is left for signed-in users: {limits:?}"
    );
    // Whatever is configured, the limiter keeps the same shape.
    let squeezed = ImageWork::new(ImageWorkLimits {
        running: 3,
        per_requester: 9,
        anonymous: 9,
        derivatives: 9,
        users: 9,
        ..limits
    })
    .limits();
    assert!(squeezed.per_requester < squeezed.running, "{squeezed:?}");
    assert!(
        squeezed.anonymous + squeezed.derivatives < squeezed.running,
        "{squeezed:?}"
    );
    assert!(squeezed.users < squeezed.running, "{squeezed:?}");
}

/// A large photo-like JPEG: cheap to send, costly to decode.
fn big_jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut state = 0x2545_F491_u32;
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [a, b, c, _] = state.to_le_bytes();
        image::Rgb([a, b, c])
    }));
    encode(&image, ImageFormat::Jpeg)
}

/// What a slot-holding job does in [`slot_time`].
enum Job {
    Normalize(RasterFormat),
    /// Scale down to 200×200.
    Thumbnail(RasterFormat),
}

/// Run `job` on `bytes` under a `max_millis` budget through the limiter; returns the
/// result, when the caller was answered and when the slot was free again.
async fn slot_time(
    bytes: Vec<u8>,
    job: Job,
    max_millis: u64,
) -> (corlith_core::Result<()>, Duration, Duration) {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("input");
    let output = dir.path().join("output");
    std::fs::write(&input, bytes).expect("written");
    let limits = ImageLimits {
        max_millis,
        max_alloc_bytes: 1 << 30,
        ..ImageLimits::default()
    };
    let work = ImageWork::default();
    let requester = user(7);
    let started = Instant::now();
    let result = work
        .run(requester, Duration::from_millis(max_millis), move || {
            match job {
                Job::Normalize(format) => pipeline::normalize(&input, &output, format, &limits),
                Job::Thumbnail(format) => {
                    let rendition = corlith_media::ImageRendition::new(
                        corlith_core::Identifier::new("thumb").expect("valid"),
                        vec![corlith_media::Operation::Scale {
                            width: Some(200),
                            height: Some(200),
                            upscale: false,
                        }],
                    );
                    pipeline::derive(&input, &output, format, &rendition, &limits)
                }
            }
            .map(drop)
        })
        .await;
    let answered = started.elapsed();
    // The slot is free again when nothing of this requester's is in flight.
    while work.in_flight(requester) > 0 && started.elapsed() < Duration::from_secs(60) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    (result, answered, started.elapsed())
}

/// F10b. Invariant: an image job never holds its slot past its deadline plus a small
/// grace, whatever the codec spends its time on (decoding, resizing, encoding). Each case
/// below spent most of its time in codec compute the deadline did not reach (a resize of
/// a flat 6000×6000 PNG ran ~850 ms past a 100 ms budget).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn f10b_a_costly_image_cannot_hold_a_slot_past_its_deadline() {
    let flat = DynamicImage::ImageRgb8(RgbImage::new(6000, 6000));
    let grace = Duration::from_millis(250);
    for (name, bytes, job) in [
        (
            "thumbnail of a flat 6000×6000 PNG",
            encode(&flat, ImageFormat::Png),
            Job::Thumbnail(RasterFormat::Png),
        ),
        (
            "normalising a flat 6000×6000 PNG",
            encode(&flat, ImageFormat::Png),
            Job::Normalize(RasterFormat::Png),
        ),
        (
            "normalising a noisy 2000×2000 GIF",
            {
                let mut state = 0x2545_F491_u32;
                let noisy = DynamicImage::ImageRgb8(RgbImage::from_fn(2000, 2000, |_, _| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let [a, b, c, _] = state.to_le_bytes();
                    image::Rgb([a, b, c])
                }));
                encode(&noisy, ImageFormat::Gif)
            },
            Job::Normalize(RasterFormat::Gif),
        ),
        (
            "normalising a noisy 4000×4000 JPEG",
            big_jpeg(4000, 4000),
            Job::Normalize(RasterFormat::Jpeg),
        ),
    ] {
        let budget = Duration::from_millis(100);
        let (result, answered, released) = slot_time(bytes, job, 100).await;
        assert!(result.is_err(), "{name}: done within 100 ms? {result:?}");
        assert!(
            answered <= budget + grace && released <= budget + grace,
            "{name}: answered after {answered:?}, slot held for {released:?}"
        );
    }
}

/// F10b (own pass). The cost model also bounds what a structure can multiply: a JPEG
/// with very many scans is refused before decoding.
#[test]
fn f10b_a_jpeg_with_very_many_scans_is_refused_up_front() {
    let plain = jpeg(64, 64);
    let sos = plain
        .windows(2)
        .position(|w| w == [0xFF, 0xDA])
        .expect("a scan");
    let eoi = plain.len() - 2;
    let scan = plain[sos..eoi].to_vec();
    let mut bytes = plain[..eoi].to_vec();
    for _ in 0..5000 {
        bytes.extend_from_slice(&scan);
    }
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    assert!(structure::jpeg(&bytes).scans > 1000);
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("scans.jpg");
    std::fs::write(&input, &bytes).expect("written");
    let started = Instant::now();
    let refused = pipeline::inspect(&input, RasterFormat::Jpeg, &ImageLimits::default());
    assert!(
        matches!(&refused, Err(error) if error.to_string().contains("scans")),
        "{refused:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

// --- (c) The pre-walks agree with the decoders. -----------------------------------------

/// What a decoder makes of `bytes`: its reported dimensions and, frame by frame, each
/// frame's size and its position on the canvas (stills: one frame of the canvas).
/// A decoder's canvas size and its frames as `(left, top, width, height)`.
type Decoded = ((u32, u32), Vec<(u32, u32, u32, u32)>);

fn decoded(bytes: &[u8], format: RasterFormat) -> Option<Decoded> {
    let format = match format {
        RasterFormat::Gif => ImageFormat::Gif,
        RasterFormat::Png => ImageFormat::Png,
        RasterFormat::Webp => ImageFormat::WebP,
        RasterFormat::Jpeg => ImageFormat::Jpeg,
    };
    if format == ImageFormat::Gif {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
        let dims = decoder.dimensions();
        let frames = decoder
            .into_frames()
            .map_while(Result::ok)
            .map(|frame| {
                let buffer = frame.buffer();
                (frame.left(), frame.top(), buffer.width(), buffer.height())
            })
            .collect();
        return Some((dims, frames));
    }
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let decoder = reader.into_decoder().ok()?;
    let dims = decoder.dimensions();
    let decoded = DynamicImage::from_decoder(decoder).ok()?;
    Some((dims, vec![(0, 0, decoded.width(), decoded.height())]))
}

/// The walk must never under-count what the decoder yields, must flag a frame the
/// decoder places outside the canvas, and a still image must decode to its header's size.
fn assert_agrees(name: &str, bytes: &[u8], format: RasterFormat) {
    let walked = match format {
        RasterFormat::Gif => structure::gif(bytes),
        RasterFormat::Png => structure::png(bytes),
        RasterFormat::Webp => structure::webp(bytes),
        RasterFormat::Jpeg => structure::Structure::STILL,
    };
    let Some(((width, height), frames)) = decoded(bytes, format) else {
        return; // The decoder refuses it: nothing is decoded, nothing to bound.
    };
    assert!(
        frames.len() <= walked.frames as usize,
        "{name}: the decoder yields {} frames, the walk counted {}",
        frames.len(),
        walked.frames
    );
    for (x, y, w, h) in &frames {
        let outside = x + w > width || y + h > height;
        assert!(
            !outside || walked.frame_outside,
            "{name}: a frame at {x},{y} of {w}×{h} lies outside the {width}×{height} canvas unflagged"
        );
        assert!(
            u64::from(*w) * u64::from(*h) <= u64::from(width) * u64::from(height),
            "{name}: a {w}×{h} frame is larger than the {width}×{height} canvas the checks used"
        );
    }
}

/// A GIF: `frames` 1×1 frames, then `tail` appended before the trailer.
fn gif_with_tail(frames: u32, tail: &[u8], extra: u32) -> Vec<u8> {
    let mut bytes = gif_frame_bomb(16, 16, frames);
    bytes.pop();
    bytes.extend_from_slice(tail);
    let more = gif_frame_bomb(16, 16, extra);
    // The frames of `more`, without its header and trailer.
    bytes.extend_from_slice(&more[19..more.len() - 1]);
    bytes.push(0x3B);
    bytes
}

/// A 1×1 GIF frame descriptor at `x`,`y` claiming `w`×`h`, with minimal data.
fn gif_frame(x: u16, y: u16, w: u16, h: u16) -> Vec<u8> {
    let mut out = vec![0x2C];
    for value in [x, y, w, h] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.push(0);
    out.extend_from_slice(&[2, 2, 0x44, 0x01, 0]);
    out
}

#[test]
fn walks_agree_with_the_gif_decoder() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("plain", gif_frame_bomb(16, 16, 3)),
        ("garbage block between frames", gif_with_tail(2, &[0x99], 5)),
        ("zero byte between frames", gif_with_tail(2, &[0x00], 5)),
        ("trailer then frames", gif_with_tail(2, &[0x3B], 5)),
        (
            "unterminated extension",
            gif_with_tail(1, &[0x21, 0xFE, 0x05, 1, 2], 4),
        ),
        ("extension without label", gif_with_tail(1, &[0x21], 3)),
        ("frame far outside", {
            let mut bytes = gif_frame_bomb(16, 16, 1);
            bytes.pop();
            bytes.extend(gif_frame(60_000, 60_000, 1, 1));
            bytes.push(0x3B);
            bytes
        }),
        ("frame larger than canvas", {
            let mut bytes = gif_frame_bomb(16, 16, 1);
            bytes.pop();
            bytes.extend(gif_frame(0, 0, 4000, 4000));
            bytes.push(0x3B);
            bytes
        }),
        ("frame after garbage, outside", {
            let mut bytes = gif_frame_bomb(16, 16, 1);
            bytes.pop();
            bytes.push(0x99);
            bytes.extend(gif_frame(0, 0, 4000, 4000));
            bytes.push(0x3B);
            bytes
        }),
        ("no trailer", {
            let mut bytes = gif_frame_bomb(16, 16, 4);
            bytes.pop();
            bytes
        }),
        ("truncated mid frame", {
            let bytes = gif_frame_bomb(16, 16, 4);
            bytes[..bytes.len() - 4].to_vec()
        }),
    ];
    for (name, bytes) in cases {
        assert_agrees(name, &bytes, RasterFormat::Gif);
    }
}

/// The `Keep` path decodes every frame: a frame the walk did not see (here, after a block
/// the walk stops at) is never decoded beyond the frames the checks allowed for.
#[test]
fn the_keep_path_never_decodes_more_than_the_walk_saw() {
    let dir = tempfile::tempdir().expect("temp dir");
    let limits = ImageLimits {
        animation: Animation::Keep,
        max_frames: 1000,
        max_total_pixels: u64::MAX,
        ..ImageLimits::default()
    };
    for (name, bytes) in [
        ("garbage", gif_with_tail(2, &[0x99], 50)),
        ("zero", gif_with_tail(2, &[0x00], 50)),
        ("big frame after garbage", {
            let mut bytes = gif_frame_bomb(16, 16, 2);
            bytes.pop();
            bytes.push(0x99);
            bytes.extend(gif_frame(0, 0, 8000, 8000));
            bytes.push(0x3B);
            bytes
        }),
    ] {
        let input = dir.path().join(format!("{name}.gif"));
        let output = dir.path().join(format!("{name}.out.gif"));
        std::fs::write(&input, &bytes).expect("written");
        let walked = structure::gif(&bytes).frames;
        if let Ok(info) = pipeline::normalize(&input, &output, RasterFormat::Gif, &limits) {
            let stored = std::fs::read(&output).expect("output");
            let frames = image::codecs::gif::GifDecoder::new(Cursor::new(stored))
                .expect("a gif")
                .into_frames()
                .count();
            assert!(frames as u32 <= walked, "{name}: {frames} > {walked}");
            assert!(info.width <= 16 && info.height <= 16, "{name}: {info:?}");
        }
    }
}

/// An animated PNG's frame count lives in `acTL`; it must be seen wherever the decoder
/// accepts it, and a PNG's frames never exceed its header.
#[test]
fn walks_agree_with_the_png_decoder() {
    let plain = png(8, 8);
    let actl = |frames: u32| {
        let mut chunk = 8u32.to_be_bytes().to_vec();
        chunk.extend_from_slice(b"acTL");
        chunk.extend_from_slice(&frames.to_be_bytes());
        chunk.extend_from_slice(&0u32.to_be_bytes());
        let crc = crc32(&chunk[4..]);
        chunk.extend_from_slice(&crc.to_be_bytes());
        chunk
    };
    let idat = plain
        .windows(4)
        .position(|w| w == b"IDAT")
        .expect("image data")
        - 4;
    let after_idat = {
        let iend = plain.len() - 12;
        let mut bytes = plain[..iend].to_vec();
        bytes.extend(actl(1_000_000));
        bytes.extend_from_slice(&plain[iend..]);
        bytes
    };
    let before_idat = {
        let mut bytes = plain[..idat].to_vec();
        bytes.extend(actl(1_000_000));
        bytes.extend_from_slice(&plain[idat..]);
        bytes
    };
    for (name, bytes) in [
        ("plain", plain.clone()),
        ("acTL after IDAT", after_idat),
        ("acTL before IDAT", before_idat.clone()),
    ] {
        assert_agrees(name, &bytes, RasterFormat::Png);
    }
    assert!(structure::png(&before_idat).frames > 1000);
}

#[test]
fn walks_agree_with_the_webp_decoder() {
    let still = webp(4, 4);
    for (name, bytes) in [
        ("plain", still.clone()),
        ("truncated", still[..20].to_vec()),
    ] {
        assert_agrees(name, &bytes, RasterFormat::Webp);
    }
}

/// A JPEG's size is what its first frame header says; a second frame header (claiming
/// more) must not be what the decoder then allocates for.
#[test]
fn a_second_jpeg_frame_header_is_refused_or_ignored() {
    let plain = jpeg(16, 16);
    let sof = plain
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .expect("a frame header");
    let length = usize::from(u16::from_be_bytes([plain[sof + 2], plain[sof + 3]]));
    let mut header = plain[sof..sof + 2 + length].to_vec();
    header[5..7].copy_from_slice(&8000u16.to_be_bytes());
    header[7..9].copy_from_slice(&8000u16.to_be_bytes());
    let sos = plain
        .windows(2)
        .position(|w| w == [0xFF, 0xDA])
        .expect("a scan");
    let mut bytes = plain[..sos].to_vec();
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&plain[sos..]);
    assert_agrees("second SOF", &bytes, RasterFormat::Jpeg);
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("two.jpg");
    let output = dir.path().join("two.out.jpg");
    std::fs::write(&input, &bytes).expect("written");
    if let Ok(info) =
        pipeline::normalize(&input, &output, RasterFormat::Jpeg, &ImageLimits::default())
    {
        assert!(info.width <= 16 && info.height <= 16, "{info:?}");
    }
    let _ = Path::new("");
}

/// F10b. The cost model is an upper bound on what the codecs actually spend (measured
/// here, in the reference build the tests run in), so a job it admits finishes within its
/// budget and never holds its slot past the deadline.
#[test]
fn f10b_the_cost_model_is_an_upper_bound() {
    let noisy = |w: u32, h: u32| {
        let mut state = 0x2545_F491_u32;
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |_, _| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let [a, b, c, _] = state.to_le_bytes();
            image::Rgb([a, b, c])
        }))
    };
    let thumb = corlith_media::ImageRendition::new(
        corlith_core::Identifier::new("thumb").expect("valid"),
        vec![corlith_media::Operation::Scale {
            width: Some(200),
            height: Some(200),
            upscale: false,
        }],
    );
    let dir = tempfile::tempdir().expect("temp dir");
    let limits = ImageLimits {
        max_millis: 600_000,
        max_alloc_bytes: 1 << 30,
        ..ImageLimits::default()
    };
    let cases = [
        (
            "jpeg",
            encode(&noisy(1500, 1500), ImageFormat::Jpeg),
            RasterFormat::Jpeg,
            None,
        ),
        (
            "png",
            encode(&noisy(1500, 1500), ImageFormat::Png),
            RasterFormat::Png,
            None,
        ),
        (
            "webp",
            encode(&noisy(1000, 1000), ImageFormat::WebP),
            RasterFormat::Webp,
            None,
        ),
        (
            "gif",
            encode(&noisy(1000, 1000), ImageFormat::Gif),
            RasterFormat::Gif,
            None,
        ),
        (
            "thumbnail",
            encode(
                &DynamicImage::ImageRgb8(RgbImage::new(3000, 3000)),
                ImageFormat::Png,
            ),
            RasterFormat::Png,
            Some(&thumb),
        ),
    ];
    for (name, bytes, format, rendition) in cases {
        let input = dir.path().join(name);
        let output = dir.path().join(format!("{name}.out"));
        std::fs::write(&input, bytes).expect("written");
        let estimate = pipeline::estimate(&input, format, rendition, &limits).expect("estimates");
        // The fastest of up to three runs: what else the machine does can only add to the time,
        // and the model is of what the codecs spend.
        let mut spent = Duration::MAX;
        for _ in 0..3 {
            let started = Instant::now();
            match rendition {
                Some(rendition) => {
                    pipeline::derive(&input, &output, format, rendition, &limits).map(drop)
                }
                None => pipeline::normalize(&input, &output, format, &limits).map(drop),
            }
            .expect("processes");
            spent = spent.min(started.elapsed());
            if spent <= estimate {
                break;
            }
        }
        eprintln!("{name}: spent {spent:?}, estimated {estimate:?}");
        assert!(
            spent <= estimate,
            "{name}: spent {spent:?}, estimated {estimate:?}"
        );
    }
}
