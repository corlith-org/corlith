//! Image headers, container structure and normalisation under tight limits: never panics;
//! the structure walks always report at least one frame; anything inspection accepts has
//! dimensions within the limits; normalisation ends (the deadline holds).
#![no_main]

use std::time::{Duration, Instant};

use corlith_media::image::{self, structure};
use corlith_media::{ImageLimits, RasterFormat};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for walk in [structure::gif, structure::png, structure::webp] {
        assert!(walk(data).frames >= 1);
    }
    let limits = ImageLimits {
        max_width: 2048,
        max_height: 2048,
        max_pixels: 1 << 20,
        max_alloc_bytes: 32 << 20,
        max_millis: 2_000,
        ..ImageLimits::default()
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("input");
    std::fs::write(&input, data).expect("written");
    for format in [
        RasterFormat::Jpeg,
        RasterFormat::Png,
        RasterFormat::Gif,
        RasterFormat::Webp,
    ] {
        if let Ok(info) = image::inspect(&input, format, &limits) {
            assert!(info.width >= 1 && info.width <= limits.max_width.max(limits.max_height));
            assert!(info.height >= 1 && info.height <= limits.max_width.max(limits.max_height));
            let started = Instant::now();
            let _ = image::normalize(&input, &dir.path().join("output"), format, &limits);
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the deadline held"
            );
        }
    }
});
