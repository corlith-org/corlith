//! The hostile-image corpus: every case runs the real image pipeline in a child process
//! under a counting allocator (see `common/memory.rs`), and the parent asserts on the peak
//! the allocator saw, not on what the decoders claim to limit.
//!
//! The invariant: whatever the file, a job never holds more than `max_alloc_bytes` at
//! once, a file refused from its header or structure costs almost nothing, and every job
//! ends within its time budget.

mod common;

use std::alloc::System;
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use cap::Cap;
use common::memory::{self, MIB};
use common::*;
use corlith_media::image::{self as pipeline, structure};
use corlith_media::{Animation, ImageLimits, ImageRendition, Operation, RasterFormat};
use image::{DynamicImage, ImageFormat, RgbImage};

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

/// The allocation budget most cases run under.
const BUDGET: u64 = 64 * MIB as u64;

/// What one case expects.
enum Expect {
    /// Refused, with this in the message, at a cost below `bound` bytes.
    Refused(&'static str, usize),
    /// Accepted with this many frames (or any), within the budget.
    Accepted(Option<usize>),
    /// Garbage a decoder may or may not reject: either way within the budget.
    Either,
}

struct Case {
    name: &'static str,
    expect: Expect,
}

const fn refused(name: &'static str, needle: &'static str, bound: usize) -> Case {
    Case {
        name,
        expect: Expect::Refused(needle, bound),
    }
}

const fn either(name: &'static str) -> Case {
    Case {
        name,
        expect: Expect::Either,
    }
}

const fn accepted(name: &'static str, frames: Option<usize>) -> Case {
    Case {
        name,
        expect: Expect::Accepted(frames),
    }
}

/// Refused from the header or the structure: nothing decoded.
const TINY: usize = 4 * MIB;

const CASES: &[Case] = &[
    // GIF frame bombs (T6).
    refused("gif_frame_bomb_default_limits", "frames", TINY),
    accepted("gif_frame_bomb_flattened", Some(1)),
    accepted("gif_frame_bomb_streamed", Some(120)),
    refused("gif_frame_bomb_deadline", "too long", BUDGET as usize),
    refused("gif_canvas_over_budget_streamed", "MiB", TINY),
    refused("gif_frame_outside_canvas", "outside its canvas", TINY),
    refused("gif_huge_canvas", "limit", TINY),
    // PNG: huge declared dimensions, interlaced bombs, near the budget.
    refused("png_huge_dimensions", "limit", TINY),
    refused("png_interlaced_over_budget", "MiB", TINY),
    either("png_interlaced_truncated"),
    accepted("png_near_budget", Some(1)),
    refused("apng_too_many_frames", "frames", TINY),
    // JPEG: extreme sampling factors, progressive, near the budget.
    refused("jpeg_extreme_sampling_huge", "MiB", TINY),
    either("jpeg_extreme_sampling"),
    either("jpeg_progressive_truncated"),
    accepted("jpeg_near_budget", Some(1)),
    // WebP: animation, near the budget.
    refused("webp_animation_too_many_frames", "frames", TINY),
    accepted("webp_animation_flattened", Some(1)),
    accepted("webp_near_budget", Some(1)),
    // Truncated, corrupt, polyglot.
    either("truncated_png"),
    either("truncated_gif"),
    either("truncated_webp"),
    either("corrupt_jpeg"),
    accepted("polyglot_gif_html", Some(1)),
    // Derivatives: a resize near the budget, and a thin source scaled and cropped.
    accepted("derive_near_budget", Some(1)),
    accepted("derive_thin_scale_and_crop", Some(1)),
];

#[test]
fn hostile_image_corpus_stays_within_its_bounds() {
    if memory::child_case().is_some() {
        return;
    }
    // Every case runs, so one run shows every bound that does not hold.
    let mut failed = Vec::new();
    for case in CASES {
        let checked = std::panic::catch_unwind(|| check(case));
        if checked.is_err() {
            failed.push(case.name);
        }
    }
    assert!(failed.is_empty(), "cases over their bounds: {failed:?}");
}

fn check(case: &Case) {
    {
        let measured = memory::measure("corpus_child", case.name, Duration::from_secs(180));
        let name = case.name;
        eprintln!(
            "{name}: peak {} KiB, {:?}, {}",
            measured.peak / 1024,
            measured.elapsed,
            measured.outcome
        );
        assert!(
            measured.peak <= BUDGET as usize,
            "{name}: peaked at {} MiB, over the {} MiB budget ({measured:?})",
            measured.peak / MIB,
            BUDGET as usize / MIB
        );
        match case.expect {
            Expect::Refused(needle, bound) => {
                assert!(
                    measured.outcome.starts_with("refused:") && measured.outcome.contains(needle),
                    "{name}: expected a refusal mentioning {needle:?}: {measured:?}"
                );
                assert!(
                    measured.peak <= bound,
                    "{name}: refused, but only after holding {} bytes ({measured:?})",
                    measured.peak
                );
            }
            Expect::Either => {}
            Expect::Accepted(frames) => {
                let expected = frames.map_or("accepted:".to_owned(), |n| format!("accepted:{n}"));
                assert!(
                    measured.outcome.starts_with(&expected),
                    "{name}: expected {expected}: {measured:?}"
                );
            }
        }
        assert!(
            measured.elapsed < Duration::from_secs(90),
            "{name}: took {:?}",
            measured.elapsed
        );
    }
}

fn limits() -> ImageLimits {
    ImageLimits {
        max_alloc_bytes: BUDGET,
        ..ImageLimits::default()
    }
}

/// Frame limits lifted, so only memory and time bound the job.
fn lifted(animation: Animation) -> ImageLimits {
    ImageLimits {
        max_frames: 10_000,
        max_total_pixels: u64::MAX,
        max_millis: 120_000,
        animation,
        ..limits()
    }
}

fn noise(width: u32, height: u32) -> DynamicImage {
    let mut state = 0x2545_F491_u32;
    DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [a, b, c, _] = state.to_le_bytes();
        image::Rgb([a, b, c])
    }))
}

fn set_png_header(bytes: &mut [u8], width: u32, height: u32, interlaced: bool) {
    bytes[16..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..24].copy_from_slice(&height.to_be_bytes());
    bytes[28] = u8::from(interlaced);
    let crc = crc32(&bytes[12..29]);
    bytes[29..33].copy_from_slice(&crc.to_be_bytes());
}

/// An animated PNG header: `acTL` declaring `frames`, inserted after `IHDR`.
fn apng(frames: u32) -> Vec<u8> {
    let plain = png(4, 4);
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&8u32.to_be_bytes());
    chunk.extend_from_slice(b"acTL");
    chunk.extend_from_slice(&frames.to_be_bytes());
    chunk.extend_from_slice(&0u32.to_be_bytes());
    let crc = crc32(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let mut out = plain[..33].to_vec();
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&plain[33..]);
    out
}

/// A JPEG whose frame header claims `width`×`height` with luma sampled 4×4 and chroma
/// 1×1 (the most lopsided the format allows), optionally progressive.
fn jpeg_lopsided(width: u16, height: u16, progressive: bool) -> Vec<u8> {
    let mut bytes = jpeg(16, 16);
    let sof = bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .expect("a baseline frame header");
    if progressive {
        bytes[sof + 1] = 0xC2;
    }
    bytes[sof + 5..sof + 7].copy_from_slice(&height.to_be_bytes());
    bytes[sof + 7..sof + 9].copy_from_slice(&width.to_be_bytes());
    let components = usize::from(bytes[sof + 9]);
    for component in 0..components {
        bytes[sof + 11 + component * 3] = if component == 0 { 0x44 } else { 0x11 };
    }
    bytes
}

fn riff_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = kind.to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn u24(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

/// An animated WebP: a `width`×`height` canvas and `frames` frames of 1×1 pixel.
fn webp_animation(width: u32, height: u32, frames: u32) -> Vec<u8> {
    let still = webp(1, 1);
    let vp8l = &still[12..];
    let mut vp8x = vec![0x02 | 0x10, 0, 0, 0];
    vp8x.extend_from_slice(&u24(width - 1));
    vp8x.extend_from_slice(&u24(height - 1));
    let mut body = b"WEBP".to_vec();
    body.extend(riff_chunk(b"VP8X", &vp8x));
    body.extend(riff_chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for _ in 0..frames {
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(10));
        anmf.push(0);
        anmf.extend_from_slice(vp8l);
        body.extend(riff_chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

/// What the child does: the input bytes, its format, the limits, and the rendition for a
/// derivative (normalisation otherwise).
fn build(case: &str) -> (Vec<u8>, RasterFormat, ImageLimits, Option<ImageRendition>) {
    use RasterFormat::{Gif, Jpeg, Png, Webp};
    let name = |n: &str| corlith_core::Identifier::new(n).expect("valid");
    match case {
        "gif_frame_bomb_default_limits" => (gif_frame_bomb(816, 816, 300), Gif, limits(), None),
        "gif_frame_bomb_flattened" => (
            gif_frame_bomb(816, 816, 300),
            Gif,
            lifted(Animation::Flatten),
            None,
        ),
        "gif_frame_bomb_streamed" => (
            gif_frame_bomb(400, 400, 120),
            Gif,
            lifted(Animation::Keep),
            None,
        ),
        "gif_frame_bomb_deadline" => (
            gif_frame_bomb(800, 800, 2000),
            Gif,
            ImageLimits {
                max_millis: 300,
                ..lifted(Animation::Keep)
            },
            None,
        ),
        "gif_canvas_over_budget_streamed" => (
            gif_frame_bomb(4000, 4000, 2),
            Gif,
            lifted(Animation::Keep),
            None,
        ),
        "gif_frame_outside_canvas" => {
            let mut bytes = gif_frame_bomb(4, 4, 1);
            // The first frame's width (after header, palette and graphic control).
            let descriptor = 13 + 6 + 8;
            bytes[descriptor + 5..descriptor + 7].copy_from_slice(&60_000u16.to_le_bytes());
            (bytes, Gif, limits(), None)
        }
        "gif_huge_canvas" => (gif_claiming(65_000, 65_000), Gif, limits(), None),
        "png_huge_dimensions" => (png_claiming(100_000, 100_000), Png, limits(), None),
        "png_interlaced_over_budget" => {
            let mut bytes = png(2, 2);
            set_png_header(&mut bytes, 5000, 5000, true);
            (bytes, Png, limits(), None)
        }
        "png_interlaced_truncated" => {
            let mut bytes = png(2, 2);
            set_png_header(&mut bytes, 1000, 1000, true);
            (bytes, Png, limits(), None)
        }
        "png_near_budget" => (
            encode(&noise(1500, 1500), ImageFormat::Png),
            Png,
            limits(),
            None,
        ),
        "apng_too_many_frames" => (apng(1_000_000), Png, limits(), None),
        "jpeg_extreme_sampling_huge" => (jpeg_lopsided(12_000, 3_000, false), Jpeg, limits(), None),
        "jpeg_extreme_sampling" => (jpeg_lopsided(1_500, 1_000, false), Jpeg, limits(), None),
        "jpeg_progressive_truncated" => (jpeg_lopsided(1_500, 1_000, true), Jpeg, limits(), None),
        "jpeg_near_budget" => (
            encode(&noise(1500, 1500), ImageFormat::Jpeg),
            Jpeg,
            limits(),
            None,
        ),
        "webp_animation_too_many_frames" => (webp_animation(1000, 1000, 500), Webp, limits(), None),
        "webp_animation_flattened" => (
            webp_animation(1000, 1000, 50),
            Webp,
            lifted(Animation::Flatten),
            None,
        ),
        "webp_near_budget" => (
            encode(&noise(1200, 1200), ImageFormat::WebP),
            Webp,
            limits(),
            None,
        ),
        "truncated_png" => {
            let bytes = png(300, 300);
            (bytes[..bytes.len() / 2].to_vec(), Png, limits(), None)
        }
        "truncated_gif" => {
            let bytes = gif(300, 300);
            (bytes[..bytes.len() / 2].to_vec(), Gif, limits(), None)
        }
        "truncated_webp" => {
            let bytes = webp(300, 300);
            (bytes[..bytes.len() / 2].to_vec(), Webp, limits(), None)
        }
        "corrupt_jpeg" => {
            let mut bytes = jpeg(300, 300);
            let middle = bytes.len() / 2;
            for byte in &mut bytes[middle..] {
                *byte = 0xFF;
            }
            (bytes, Jpeg, limits(), None)
        }
        "polyglot_gif_html" => {
            let mut bytes = gif(8, 8);
            bytes.extend_from_slice(b"<html><script>alert(document.domain)</script></html>");
            (bytes, Gif, limits(), None)
        }
        "derive_near_budget" => (
            encode(&noise(1200, 1200), ImageFormat::Png),
            Png,
            limits(),
            Some(ImageRendition::new(
                name("big"),
                vec![Operation::Resize {
                    width: 1000,
                    height: 1000,
                }],
            )),
        ),
        "derive_thin_scale_and_crop" => (
            png(4000, 1),
            Png,
            limits(),
            Some(ImageRendition::new(
                name("square"),
                vec![Operation::ScaleAndCrop {
                    width: 1000,
                    height: 1000,
                }],
            )),
        ),
        other => panic!("unknown case {other}"),
    }
}

fn frames(path: &Path, format: RasterFormat) -> usize {
    let bytes = std::fs::read(path).expect("output");
    match format {
        RasterFormat::Gif => {
            use image::AnimationDecoder;
            image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
                .expect("a gif")
                .into_frames()
                .count()
        }
        _ => usize::try_from(structure::png(&bytes).frames).unwrap_or(0),
    }
}

#[test]
fn corpus_child() {
    let Some(case) = memory::child_case() else {
        return;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let (bytes, format, limits, rendition) = build(&case);
    let input = dir.path().join("input");
    let output = dir.path().join("output");
    std::fs::write(&input, &bytes).expect("written");
    drop(bytes);
    let base = memory::start(&ALLOCATOR);
    let result = match &rendition {
        None => pipeline::inspect(&input, format, &limits)
            .and_then(|_| pipeline::normalize(&input, &output, format, &limits)),
        Some(rendition) => pipeline::derive(&input, &output, format, rendition, &limits),
    };
    let peak = memory::peak_since(&ALLOCATOR, base);
    let outcome = match result {
        Ok(info) => {
            let written = rendition
                .as_ref()
                .and_then(|s| s.format)
                .unwrap_or(info.format);
            let count = if written == RasterFormat::Gif {
                frames(&output, written)
            } else {
                1
            };
            if case == "polyglot_gif_html" {
                let stored = std::fs::read(&output).expect("output");
                assert!(!contains(&stored, b"<script"), "the payload was dropped");
            }
            format!("accepted:{count}")
        }
        Err(error) => format!("refused:{}", error.to_string().replace('\n', " ")),
    };
    memory::report(peak, &outcome);
}

#[test]
fn structure_walks_count_what_decoders_see() {
    assert_eq!(structure::gif(&gif_frame_bomb(10, 10, 7)).frames, 7);
    assert!(structure::gif(&gif_frame_bomb(10, 10, 2)).animated);
    assert!(!structure::gif(&gif(4, 4)).animated);
    assert_eq!(structure::png(&apng(12)).frames, 12);
    assert!(!structure::png(&png(4, 4)).animated);
    let animation = structure::webp(&webp_animation(10, 10, 5));
    assert_eq!((animation.frames, animation.animated), (5, true));
    assert!(!structure::webp(&webp(4, 4)).animated);
    // Truncated or empty input is a still image with no surprises.
    assert_eq!(structure::gif(b"GIF89a"), structure::Structure::STILL);
    assert_eq!(structure::png(b""), structure::Structure::STILL);
}
