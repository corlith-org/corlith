//! Shared fixtures: images built in memory, hostile variants of them, and a media
//! service over a temporary directory.
#![allow(dead_code)] // each test binary uses a different subset

pub mod memory;

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use corlith_cache::{Clock, ManualClock};
use corlith_db::Db;
use corlith_media::{
    FileStore, LocalStorage, MediaService, Storage, StorageRegistry, UploadPolicy, UploadRequest,
    Visibility,
};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use tempfile::TempDir;
use uuid::Uuid;

pub const KEY: [u8; 32] = [42; 32];

pub fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).expect("encodes");
    out.into_inner()
}

/// A `width`×`height` gradient.
pub fn picture(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, 128])
    }))
}

pub fn png(width: u32, height: u32) -> Vec<u8> {
    encode(&picture(width, height), ImageFormat::Png)
}

pub fn jpeg(width: u32, height: u32) -> Vec<u8> {
    encode(&picture(width, height), ImageFormat::Jpeg)
}

pub fn gif(width: u32, height: u32) -> Vec<u8> {
    encode(&picture(width, height), ImageFormat::Gif)
}

pub fn webp(width: u32, height: u32) -> Vec<u8> {
    encode(&picture(width, height), ImageFormat::WebP)
}

/// An animated GIF with `frames` frames.
pub fn animated_gif(width: u32, height: u32, frames: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
        let frames = (0..frames).map(|i| {
            image::Frame::new(RgbaImage::from_pixel(
                width,
                height,
                Rgba([i as u8 * 40, 0, 0, 255]),
            ))
        });
        encoder.encode_frames(frames).expect("encodes");
    }
    out
}

/// A GIF whose logical screen is `width`×`height` and which has `frames` frames of one
/// pixel each: a few bytes per frame on the wire, a full canvas per frame once decoded
/// (the frame bomb of review finding T6).
pub fn gif_frame_bomb(width: u16, height: u16, frames: u32) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    // A global colour table of two entries; background 0; no aspect ratio.
    out.extend_from_slice(&[0x80, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
    for _ in 0..frames {
        // Graphic control: keep the previous frame, 10 ms.
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x04, 0x01, 0x00, 0x00, 0x00]);
        // A 1×1 image at the origin, no local colour table.
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
        // LZW, minimum code size 2: clear (4), pixel 0, end (5) in 3-bit codes.
        out.extend_from_slice(&[2, 2, 0x44, 0x01, 0]);
    }
    out.push(0x3B);
    out
}

/// CRC-32 (ISO-HDLC), for patching PNG chunks.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A valid PNG whose header claims `width`×`height` (CRC fixed), with the original
/// tiny pixel data: a decompression bomb's header.
pub fn png_claiming(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = png(2, 2);
    // Signature (8), length (4), "IHDR" (4), then width and height.
    bytes[16..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..24].copy_from_slice(&height.to_be_bytes());
    let crc = crc32(&bytes[12..29]);
    bytes[29..33].copy_from_slice(&crc.to_be_bytes());
    bytes
}

/// A valid JPEG whose frame header claims `width`×`height`.
pub fn jpeg_claiming(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = jpeg(8, 8);
    let sof = bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .expect("a baseline frame header");
    // Marker (2), length (2), precision (1), then height and width.
    bytes[sof + 5..sof + 7].copy_from_slice(&height.to_be_bytes());
    bytes[sof + 7..sof + 9].copy_from_slice(&width.to_be_bytes());
    bytes
}

/// A valid GIF whose logical screen claims `width`×`height`.
pub fn gif_claiming(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = gif(2, 2);
    bytes[6..8].copy_from_slice(&width.to_le_bytes());
    bytes[8..10].copy_from_slice(&height.to_le_bytes());
    bytes
}

/// A valid lossless WebP whose header claims `width`×`height` (each at most 16384).
pub fn webp_claiming(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = webp(2, 2);
    assert_eq!(&bytes[12..16], b"VP8L", "a lossless WebP");
    assert_eq!(bytes[20], 0x2F, "the VP8L signature");
    let packed = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
    let packed = (packed & 0xF000_0000) | (width - 1) | ((height - 1) << 14);
    bytes[21..25].copy_from_slice(&packed.to_le_bytes());
    bytes
}

/// A JPEG of `width`×`height` carrying EXIF orientation 6 (rotate 90° clockwise) and a
/// GPS block with a latitude reference.
pub fn jpeg_with_exif(width: u32, height: u32) -> Vec<u8> {
    let plain = jpeg(width, height);
    let mut tiff = b"MM\0\x2A\0\0\0\x08".to_vec();
    // IFD0 at 8: two entries.
    tiff.extend_from_slice(&2u16.to_be_bytes());
    // Orientation (0x0112), SHORT, 1, value 6.
    tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0]);
    // GPS IFD pointer (0x8825), LONG, 1, offset 38.
    tiff.extend_from_slice(&[0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 38]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    // GPS IFD at 38: GPSLatitudeRef (0x0001), ASCII, 2, "N\0".
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0, 1, 0, 2, 0, 0, 0, 2, b'N', 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    let mut out = plain[..2].to_vec();
    out.extend_from_slice(&app1);
    out.extend_from_slice(&plain[2..]);
    out
}

/// What a telephone writes: its name (`PhoneCam`), held on its side (orientation 6) and the
/// place, 52° 30' N.
pub fn phone_exif() -> Vec<u8> {
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        let mut entry = tag.to_be_bytes().to_vec();
        entry.extend(kind.to_be_bytes());
        entry.extend(count.to_be_bytes());
        entry.extend(value);
        entry
    };
    let at = |offset: u32| offset.to_be_bytes();
    let mut tiff = b"MM\0\x2A\0\0\0\x08\0\x03".to_vec();
    // The first directory ends at 50, the name at 59, one byte of room.
    tiff.extend(entry(0x010F, 2, 9, at(50)));
    tiff.extend(entry(0x0112, 3, 1, [0, 6, 0, 0]));
    tiff.extend(entry(0x8825, 4, 1, at(60)));
    tiff.extend([0; 4]);
    tiff.extend(b"PhoneCam\0\0");
    tiff.extend([0, 2]);
    tiff.extend(entry(0x0001, 2, 2, *b"N\0\0\0"));
    tiff.extend(entry(0x0002, 5, 3, at(90)));
    tiff.extend([0; 4]);
    for number in [52_u32, 1, 30, 1, 0, 1] {
        tiff.extend(number.to_be_bytes());
    }
    tiff
}

/// Not a real profile: bytes to find again.
pub const PROFILE: &[u8] = b"the colour profile";

/// 8 × 4 pixels as they are stored, the left half red and the right half blue, with
/// [`phone_exif`], [`PROFILE`], XMP and comments (`XmpPlace`, `IptcPlace`, `SaidPlace`).
pub fn phone_picture(format: ImageFormat) -> Vec<u8> {
    use image::ImageEncoder;
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(8, 4, |x, _| {
        Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
    }));
    fn write(image: &DynamicImage, mut encoder: impl ImageEncoder) {
        encoder
            .set_icc_profile(PROFILE.to_vec())
            .expect("a profile");
        encoder.set_exif_metadata(phone_exif()).expect("EXIF");
        image.write_with_encoder(encoder).expect("encodes");
    }
    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
            write(
                &image,
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 100),
            );
            let mut more = Vec::new();
            for (marker, text) in [
                (0xE1, &b"http://ns.adobe.com/xap/1.0/\0<x>XmpPlace</x>"[..]),
                (0xED, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\x09IptcPlace"),
                (0xFE, b"SaidPlace"),
            ] {
                more.extend([0xFF, marker]);
                more.extend(u16::try_from(text.len() + 2).expect("short").to_be_bytes());
                more.extend(text);
            }
            out.splice(2..2, more);
        }
        ImageFormat::Png => {
            write(&image, image::codecs::png::PngEncoder::new(&mut out));
            let mut more = Vec::new();
            for (kind, text) in [
                (b"iTXt", &b"XML:com.adobe.xmp\0\0\0\0\0<x>XmpPlace</x>"[..]),
                (b"tEXt", b"Comment\0SaidPlace"),
            ] {
                more.extend(u32::try_from(text.len()).expect("short").to_be_bytes());
                let typed = [&kind[..], text].concat();
                more.extend(&typed);
                more.extend(crc32(&typed).to_be_bytes());
            }
            // After the header.
            out.splice(33..33, more);
        }
        _ => {
            write(
                &image,
                image::codecs::webp::WebPEncoder::new_lossless(&mut out),
            );
            let text = b"<x>XmpPlace</x>!";
            out.extend(b"XMP ");
            out.extend(u32::try_from(text.len()).expect("short").to_le_bytes());
            out.extend(text);
            let size = u32::try_from(out.len() - 8).expect("short");
            out[4..8].copy_from_slice(&size.to_le_bytes());
            // "There is XMP", in the header's flags.
            assert_eq!(&out[12..16], b"VP8X");
            out[20] |= 0b100;
        }
    }
    out
}

pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// A migrated database, a clock, a local storage directory and the media service.
pub struct Env {
    pub db: Db,
    pub clock: Arc<ManualClock>,
    pub dir: TempDir,
    pub local: Arc<LocalStorage>,
    pub storages: StorageRegistry,
    pub files: FileStore,
    pub media: MediaService,
}

pub async fn env(db: Db) -> Env {
    db.migrate(corlith_media::SCHEMA)
        .await
        .expect("media schema applies");
    let clock = ManualClock::fixed();
    let dir = tempfile::tempdir().expect("temp dir");
    let local = Arc::new(LocalStorage::new(dir.path().join("files")).expect("storage root"));
    let storages = StorageRegistry::new()
        .with("local", Arc::clone(&local) as Arc<dyn Storage>)
        .expect("registered");
    let staging = dir.path().join("staging");
    std::fs::create_dir_all(&staging).expect("staging dir");
    let files = FileStore::new(db.clone(), Arc::clone(&clock) as Arc<dyn Clock>);
    let media = MediaService::new(files.clone(), storages.clone(), "local")
        .expect("service")
        .with_temp_dir(staging);
    Env {
        db,
        clock,
        dir,
        local,
        storages,
        files,
        media,
    }
}

impl Env {
    pub fn staging(&self) -> std::path::PathBuf {
        self.dir.path().join("staging")
    }

    /// Nothing left behind in the staging directory.
    pub fn staging_is_empty(&self) -> bool {
        std::fs::read_dir(self.staging())
            .expect("readable")
            .next()
            .is_none()
    }
}

pub fn request(filename: &str, declared: Option<&str>, owner: Option<Uuid>) -> UploadRequest {
    UploadRequest {
        filename: filename.to_owned(),
        declared_type: declared.map(str::to_owned),
        owner_id: owner,
        client: corlith_media::ClientKey::Unknown,
        visibility: Visibility::Public,
    }
}

pub fn images_only() -> UploadPolicy {
    UploadPolicy {
        allowed_types: ["image/jpeg", "image/png", "image/gif", "image/webp"]
            .map(str::to_owned)
            .to_vec(),
        ..UploadPolicy::default()
    }
}

pub async fn read_all(storage: &dyn Storage, key: &corlith_media::StorageKey) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut reader = storage.get(key, None).await.expect("stored");
    let mut out = Vec::new();
    reader.read_to_end(&mut out).await.expect("readable");
    out
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}
