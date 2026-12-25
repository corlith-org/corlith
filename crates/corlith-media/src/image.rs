//! Raster images: inspection, normalisation and derivatives, with bounded memory and time.
//!
//! The format always comes from the sniffed type, never from guessing. Every job is
//! bounded **before** any pixel is decoded and again **while** decoding:
//!
//! 1. **Header.** Width, height and pixel count are checked against [`ImageLimits`].
//! 2. **Structure.** The container is walked without decoding ([`structure`]): the frames
//!    of a GIF, the declared frames of an animated PNG, the frames of an animated WebP.
//!    Frame count and canvas × frames are checked, and frames must lie inside the canvas.
//! 3. **Working set.** The peak memory of the whole job (the input bytes, the decoder's
//!    own buffers, the decoded image, rotation, each rendition operation's intermediate
//!    buffers and the encoder's) is estimated from the header with per-format factors
//!    ([`working_set`]) and refused if it exceeds `max_alloc_bytes`. The decoders also
//!    run with that allocation limit, as a second line.
//! 4. **Time.** A cost model estimates every step (decode, orientation, each operation,
//!    encode) from the header: nanoseconds per pixel per format, times a JPEG's scans
//!    ([`ImageLimits::max_scans`] bounds them), scaled by
//!    [`ImageLimits::throughput_percent`]. A job whose estimate exceeds its budget
//!    (`max_millis`) is refused before any pixel is decoded, and each later step starts
//!    only while the rest of the budget covers it, because codec compute cannot be
//!    interrupted once it runs. Input and output also go through the deadline: every read
//!    and write after it fails, which aborts the decoder or the encoder. Callers run jobs
//!    through [`ImageWork`](crate::ImageWork), whose watchdog answers at the deadline
//!    plus a short grace whatever happens.
//!
//! Animations are flattened to their first frame by default ([`Animation`]); kept
//! animations (GIF only) are streamed one frame at a time, never materialised. Encoders
//! run at bounded effort: GIF quantisation at speed 10, PNG with fast compression.
//!
//! Normalisation decodes and re-encodes, which drops every metadata block (EXIF with its
//! GPS position, XMP, comments) except the colour profile, and applies the EXIF
//! orientation to the pixels so the stored image needs no metadata to display upright.
//!
//! These functions do blocking I/O and heavy computation: call them from
//! `spawn_blocking` (the media service does, within its concurrency limits).

use std::fs::File;
use std::io::{self, BufRead, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use corlith_core::{Error, Result, ValidationErrors, msg};
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{
    AnimationDecoder, ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageError, ImageFormat,
    ImageReader, Limits,
};
use serde::{Deserialize, Serialize};

use crate::rendition::{Anchor, ImageRendition, Operation};

/// What happens to an animated image (GIF, APNG, animated WebP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Animation {
    /// Keep only the first frame when re-encoding (the default: an animation then costs
    /// no more than a still image).
    #[default]
    Flatten,
    /// Keep every frame of an animated GIF, streamed one at a time within the frame and
    /// total-pixel limits (APNG and animated WebP are still flattened).
    Keep,
    /// Refuse animated images.
    Refuse,
}

/// Bounds on what one image job may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageLimits {
    pub max_width: u32,
    pub max_height: u32,
    /// Width × height of one frame.
    pub max_pixels: u64,
    /// Most bytes one job may hold at once: the estimated working set is checked against
    /// it before decoding, and the decoders get it as their allocation limit.
    pub max_alloc_bytes: u64,
    /// Most frames of an animation (also when it is flattened: such a file is refused).
    pub max_frames: u32,
    /// Canvas width × height × frames of an animation.
    pub max_total_pixels: u64,
    /// Wall-clock budget of one job (decode, operations and encode), milliseconds. A job
    /// the cost model says cannot finish within it is refused before any pixel is
    /// decoded, and every step is admitted only while the rest of the budget covers it.
    pub max_millis: u64,
    /// Most scans (`SOS` segments) of a JPEG: each one is a pass over the image's blocks.
    pub max_scans: u32,
    /// How fast this machine runs the codecs, in percent of the cost model's reference
    /// (an unoptimised-dependency build, conservative for a release build): 300 estimates
    /// jobs at a third of the reference time.
    pub throughput_percent: u32,
    pub animation: Animation,
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            max_width: 12_000,
            max_height: 12_000,
            max_pixels: 40_000_000,
            max_alloc_bytes: 256 * 1024 * 1024,
            max_frames: 100,
            max_total_pixels: 50_000_000,
            max_millis: 20_000,
            max_scans: 100,
            throughput_percent: 100,
            animation: Animation::Flatten,
        }
    }
}

/// The raster formats the pipeline reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RasterFormat {
    Jpeg,
    Png,
    Gif,
    Webp,
}

impl RasterFormat {
    pub const ALL: [Self; 4] = [Self::Jpeg, Self::Png, Self::Gif, Self::Webp];

    pub fn from_mime(mime: &str) -> Option<Self> {
        match mime {
            "image/jpeg" => Some(Self::Jpeg),
            "image/png" => Some(Self::Png),
            "image/gif" => Some(Self::Gif),
            "image/webp" => Some(Self::Webp),
            _ => None,
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }

    fn image_format(self) -> ImageFormat {
        match self {
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::Gif => ImageFormat::Gif,
            Self::Webp => ImageFormat::WebP,
        }
    }

    /// Bytes per pixel a decoder of this format may hold besides its output buffer
    /// (progressive JPEG coefficients and up-sampling rows, the GIF canvas and frame,
    /// WebP's ARGB working image and transforms), rounded up. The hostile-image corpus
    /// (`tests/hostile_images.rs`) checks these against the real peak at the allocator.
    fn decode_overhead(self) -> u64 {
        match self {
            Self::Jpeg => 16,
            Self::Png => 4,
            Self::Gif => 12,
            Self::Webp => 16,
        }
    }

    /// Nanoseconds per pixel to decode, at the cost model's reference speed (see
    /// [`ImageLimits::throughput_percent`]); a JPEG pays again for every scan past the first.
    /// Each is about twice what the reference build measured on noise (the costliest
    /// content); `tests/review4.rs` checks the model is an upper bound.
    fn decode_nanos(self, scans: u32) -> u64 {
        match self {
            Self::Jpeg => 60 + 20 * u64::from(scans.saturating_sub(1)),
            Self::Png => 100,
            Self::Gif => 100,
            Self::Webp => 250,
        }
    }

    /// Nanoseconds per pixel to encode, as [`decode_nanos`](Self::decode_nanos).
    fn encode_nanos(self) -> u64 {
        match self {
            Self::Jpeg => 1000,
            Self::Png => 450,
            Self::Gif => 350,
            Self::Webp => 450,
        }
    }

    /// Bytes per pixel an encoder of this format may hold besides the image it encodes
    /// (the converted copy, quantisation, compression buffers).
    fn encode_overhead(self) -> u64 {
        match self {
            Self::Jpeg => 8,
            Self::Png => 16,
            Self::Gif => 24,
            Self::Webp => 24,
        }
    }
}

/// What inspection found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    pub format: RasterFormat,
    /// As displayed, i.e. after applying the orientation.
    pub width: u32,
    pub height: u32,
    /// Whether the image (as inspected) or the result (as normalised) is animated.
    pub animated: bool,
}

fn invalid(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid("file", message)
}

/// The refusal of work that ran out of time, which says as much of the machine at that moment as
/// of the picture: it is not remembered ([`ran_out_of_time`]).
pub(crate) fn too_slow() -> Error {
    invalid(msg!("media-too-slow"))
}

/// The refusal of work that no moment would have the time for.
fn too_costly() -> Error {
    invalid("would take too long to process")
}

/// Whether `why` is [`too_slow`]'s refusal and nothing the picture itself decides.
pub(crate) fn ran_out_of_time(why: &ValidationErrors) -> bool {
    matches!(too_slow(), Error::Validation(slow) if slow == *why)
}

fn io_error(error: io::Error) -> Error {
    Error::storage(format!("image file: {error}"))
}

/// When a job must stop. Every read and write after it fails.
#[derive(Debug, Clone, Copy)]
struct Deadline {
    at: Instant,
    /// The whole budget, in milliseconds.
    budget: u64,
}

impl Deadline {
    fn new(limits: &ImageLimits) -> Self {
        let now = Instant::now();
        let budget = limits.max_millis.max(1);
        let at = now.checked_add(Duration::from_millis(budget));
        Self {
            at: at.unwrap_or(now),
            budget,
        }
    }

    fn passed(self) -> bool {
        Instant::now() >= self.at
    }

    fn check(self) -> Result<()> {
        if self.passed() {
            Err(too_slow())
        } else {
            Ok(())
        }
    }

    /// Refuse a step the cost model says needs `millis` when less than that is left: the
    /// step would hold its slot past the deadline, and codec compute cannot be interrupted.
    fn admit(self, millis: u64) -> Result<()> {
        let left = self.at.saturating_duration_since(Instant::now());
        if millis > self.budget {
            Err(too_costly())
        } else if u128::from(millis) > left.as_millis() {
            Err(too_slow())
        } else {
            Ok(())
        }
    }

    fn io(self) -> io::Result<()> {
        if self.passed() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "image work took too long",
            ))
        } else {
            Ok(())
        }
    }

    /// An image error, reported as the deadline when that is what stopped the codec.
    fn error(self, error: ImageError) -> Error {
        if self.passed() {
            return too_slow();
        }
        match error {
            ImageError::Limits(_) => invalid(msg!("media-image-limits")),
            // Input is read from memory: running out of it or finding nonsense is the
            // file's fault; anything else (writing the output) is storage.
            ImageError::IoError(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
                ) =>
            {
                invalid(msg!("media-image-corrupt"))
            }
            ImageError::IoError(error) => io_error(error),
            other => invalid(msg!("media-image-invalid", error = other.to_string())),
        }
    }
}

/// A reader or writer that fails once its deadline has passed.
struct Timed<T> {
    inner: T,
    deadline: Deadline,
}

impl<R: Read> Read for Timed<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.deadline.io()?;
        self.inner.read(buf)
    }
}

impl<R: BufRead> BufRead for Timed<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.deadline.io()?;
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.inner.consume(amount);
    }
}

impl<R: Seek> Seek for Timed<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.deadline.io()?;
        self.inner.seek(position)
    }
}

impl<W: Write> Write for Timed<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.deadline.io()?;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Refuse dimensions outside the limits; this runs on the header, before decoding.
pub fn check_dimensions(width: u32, height: u32, limits: &ImageLimits) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(invalid(msg!("media-image-no-pixels")));
    }
    if width > limits.max_width || height > limits.max_height {
        return Err(invalid(msg!(
            "media-image-too-large-pixels",
            width = width,
            height = height,
            max_width = limits.max_width,
            max_height = limits.max_height
        )));
    }
    if pixels(width, height) > limits.max_pixels {
        return Err(invalid(msg!(
            "media-image-too-many-pixels",
            pixels = pixels(width, height),
            max = limits.max_pixels
        )));
    }
    Ok(())
}

fn decoder_limits(limits: &ImageLimits) -> Limits {
    let mut decoder = Limits::default();
    decoder.max_image_width = Some(limits.max_width);
    decoder.max_image_height = Some(limits.max_height);
    decoder.max_alloc = Some(limits.max_alloc_bytes);
    decoder
}

fn pixels(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height)
}

/// The container structure of an image, read without decoding any pixel. Every walk is
/// linear in the file's size and allocates nothing.
pub mod structure {
    /// What a walk found.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Structure {
        /// Frames (1 for a still image); for an animated PNG, the declared count.
        pub frames: u32,
        pub animated: bool,
        /// Whether a frame extends beyond the canvas.
        pub frame_outside: bool,
        /// JPEG scans (`SOS` segments): passes the decoder makes over the image. 1 for
        /// other formats.
        pub scans: u32,
    }

    impl Structure {
        pub const STILL: Self = Self {
            frames: 1,
            animated: false,
            frame_outside: false,
            scans: 1,
        };

        const EMPTY: Self = Self {
            frames: 0,
            animated: false,
            frame_outside: false,
            scans: 1,
        };

        fn finish(mut self) -> Self {
            self.frames = self.frames.max(1);
            self.animated |= self.frames > 1;
            self
        }
    }

    fn u16_le(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from(u16::from_le_bytes([
            *bytes.get(at)?,
            *bytes.get(at.checked_add(1)?)?,
        ])))
    }

    fn u24_le(bytes: &[u8], at: usize) -> Option<u32> {
        let b = bytes.get(at..at.checked_add(3)?)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
    }

    fn u32_be(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_be_bytes(
            bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    }

    fn u32_le(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    }

    /// Skip GIF data sub-blocks starting at `at`: the position after the terminator.
    fn skip_sub_blocks(bytes: &[u8], mut at: usize) -> Option<usize> {
        loop {
            let length = usize::from(*bytes.get(at)?);
            at = at.checked_add(1)?;
            if length == 0 {
                return Some(at);
            }
            at = at.checked_add(length)?;
        }
    }

    /// The frames of a GIF. A truncated or malformed tail ends the walk (the decoder
    /// stops or fails there too).
    pub fn gif(bytes: &[u8]) -> Structure {
        let (Some(width), Some(height), Some(packed)) =
            (u16_le(bytes, 6), u16_le(bytes, 8), bytes.get(10).copied())
        else {
            return Structure::STILL;
        };
        let mut at = 13_usize;
        if packed & 0x80 != 0 {
            at += 3 << ((packed & 7) + 1);
        }
        let mut found = Structure::EMPTY;
        while let Some(&block) = bytes.get(at) {
            let next = match block {
                // An extension: label, then sub-blocks.
                0x21 => skip_sub_blocks(bytes, at + 2),
                0x2C => {
                    let (Some(x), Some(y), Some(w), Some(h), Some(local)) = (
                        u16_le(bytes, at + 1),
                        u16_le(bytes, at + 3),
                        u16_le(bytes, at + 5),
                        u16_le(bytes, at + 7),
                        bytes.get(at + 9).copied(),
                    ) else {
                        break;
                    };
                    found.frames = found.frames.saturating_add(1);
                    if x + w > width || y + h > height {
                        found.frame_outside = true;
                    }
                    let mut data = at + 10;
                    if local & 0x80 != 0 {
                        data += 3 << ((local & 7) + 1);
                    }
                    // The LZW minimum code size, then the image data.
                    skip_sub_blocks(bytes, data + 1)
                }
                _ => None,
            };
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        found.finish()
    }

    /// An animated PNG declares its frame count in `acTL`, before the image data.
    pub fn png(bytes: &[u8]) -> Structure {
        let mut at = 8_usize;
        while let (Some(length), Some(kind)) = (u32_be(bytes, at), bytes.get(at + 4..at + 8)) {
            match kind {
                b"acTL" => {
                    return Structure {
                        frames: u32_be(bytes, at + 8).unwrap_or(u32::MAX),
                        animated: true,
                        frame_outside: false,
                        scans: 1,
                    }
                    .finish();
                }
                b"IDAT" | b"IEND" => break,
                _ => {}
            }
            match usize::try_from(length)
                .ok()
                .and_then(|length| at.checked_add(12)?.checked_add(length))
            {
                Some(next) => at = next,
                None => break,
            }
        }
        Structure::STILL
    }

    fn u16_be(bytes: &[u8], at: usize) -> Option<usize> {
        Some(usize::from(u16::from_be_bytes([
            *bytes.get(at)?,
            *bytes.get(at.checked_add(1)?)?,
        ])))
    }

    /// A JPEG's frame headers (`SOF*`, counted as `frames`: one is a valid image; a second
    /// could describe a different size from the one checked) and scans (`SOS`), walked
    /// marker by marker: segment payloads (where embedded thumbnails live) are skipped by
    /// their length, entropy-coded data up to the next marker. Ends at `EOI` or at
    /// anything malformed.
    pub fn jpeg(bytes: &[u8]) -> Structure {
        let mut found = Structure {
            frames: 0,
            animated: false,
            frame_outside: false,
            scans: 0,
        };
        if bytes.get(..2) != Some(&[0xFF, 0xD8]) {
            return Structure::STILL;
        }
        let mut at = 2_usize;
        while bytes.get(at) == Some(&0xFF) {
            // Fill bytes before a marker.
            while bytes.get(at + 1) == Some(&0xFF) {
                at += 1;
            }
            let Some(&marker) = bytes.get(at + 1) else {
                break;
            };
            at += 2;
            match marker {
                // Markers without a length.
                0x01 | 0xD0..=0xD8 => continue,
                0xD9 => break,
                _ => {}
            }
            let Some(length) = u16_be(bytes, at) else {
                break;
            };
            let Some(end) = at.checked_add(length) else {
                break;
            };
            match marker {
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                    found.frames = found.frames.saturating_add(1);
                }
                0xDA => {
                    found.scans = found.scans.saturating_add(1);
                    // Entropy-coded data: up to the next marker that is not a stuffed
                    // zero or a restart.
                    let mut next = end;
                    while let Some(&byte) = bytes.get(next) {
                        if byte == 0xFF
                            && bytes
                                .get(next + 1)
                                .is_some_and(|&b| b != 0 && !(0xD0..=0xD7).contains(&b))
                        {
                            break;
                        }
                        next += 1;
                    }
                    at = next;
                    continue;
                }
                _ => {}
            }
            at = end;
        }
        found.frames = found.frames.max(1);
        found.scans = found.scans.max(1);
        found
    }

    /// An animated WebP: the `VP8X` animation flag and one `ANMF` chunk per frame.
    pub fn webp(bytes: &[u8]) -> Structure {
        let mut at = 12_usize;
        let mut canvas = None;
        let mut found = Structure::EMPTY;
        while let (Some(kind), Some(size)) = (bytes.get(at..at + 4), u32_le(bytes, at + 4)) {
            let data = at + 8;
            match kind {
                b"VP8X" => {
                    found.animated = bytes.get(data).is_some_and(|flags| flags & 0x02 != 0);
                    canvas = u24_le(bytes, data + 4)
                        .zip(u24_le(bytes, data + 7))
                        .map(|(w, h)| (w + 1, h + 1));
                }
                b"ANMF" => {
                    found.frames = found.frames.saturating_add(1);
                    let frame = (
                        u24_le(bytes, data),
                        u24_le(bytes, data + 3),
                        u24_le(bytes, data + 6),
                        u24_le(bytes, data + 9),
                    );
                    if let ((Some(x), Some(y), Some(w), Some(h)), Some((cw, ch))) = (frame, canvas)
                        && (x * 2 + w + 1 > cw || y * 2 + h + 1 > ch)
                    {
                        found.frame_outside = true;
                    }
                }
                _ => {}
            }
            // Chunks are padded to an even size.
            let padded = usize::try_from(size)
                .ok()
                .and_then(|size| size.checked_add(size & 1));
            match padded.and_then(|padded| data.checked_add(padded)) {
                Some(next) => at = next,
                None => break,
            }
        }
        found.finish()
    }
}

/// The structure of `bytes` as `format`.
fn walk(bytes: &[u8], format: RasterFormat) -> structure::Structure {
    match format {
        RasterFormat::Gif => structure::gif(bytes),
        RasterFormat::Png => structure::png(bytes),
        RasterFormat::Webp => structure::webp(bytes),
        RasterFormat::Jpeg => structure::jpeg(bytes),
    }
}

/// Refuse what the structure shows to be over the limits or not allowed.
fn check_structure(
    found: &structure::Structure,
    width: u32,
    height: u32,
    limits: &ImageLimits,
) -> Result<()> {
    if found.frame_outside {
        return Err(invalid("has a frame outside its canvas"));
    }
    if found.frames > 1 && !found.animated {
        // Only a JPEG walk reports this: a second frame header, which could describe a
        // different size from the one checked.
        return Err(invalid(msg!("media-image-frame-headers")));
    }
    if found.scans > limits.max_scans {
        return Err(invalid(msg!(
            "media-image-too-many-scans",
            max = limits.max_scans
        )));
    }
    if found.animated && limits.animation == Animation::Refuse {
        return Err(invalid(msg!("media-image-animated")));
    }
    let total = pixels(width, height).saturating_mul(u64::from(found.frames));
    if found.frames > limits.max_frames || total > limits.max_total_pixels {
        return Err(invalid(msg!(
            "media-image-too-many-frames",
            frames = limits.max_frames,
            pixels = limits.max_total_pixels
        )));
    }
    Ok(())
}

/// The size of a `width`×`height` image after `operation` (see `apply`).
pub(crate) fn after(width: u32, height: u32, operation: &Operation) -> (u32, u32) {
    match *operation {
        Operation::Scale {
            width: max_w,
            height: max_h,
            upscale,
        } => fit(width, height, max_w, max_h, upscale),
        Operation::Resize {
            width: w,
            height: h,
        }
        | Operation::ScaleAndCrop {
            width: w,
            height: h,
        } => (w, h),
        Operation::Crop {
            width: w,
            height: h,
            ..
        } => (w.min(width), h.min(height)),
    }
}

/// The peak bytes one job holds at once, estimated from the header: the input bytes,
/// decoding, orientation, every operation (a resize holds its source, a 16-byte-per-pixel
/// intermediate of source width × target height, and its output) and encoding.
pub fn working_set(
    format: RasterFormat,
    color: ColorType,
    input_bytes: u64,
    (width, height): (u32, u32),
    rotates: bool,
    operations: &[Operation],
    output: RasterFormat,
) -> u64 {
    let bpp = u64::from(color.bytes_per_pixel());
    let mut current = pixels(width, height).saturating_mul(bpp);
    let mut peak = pixels(width, height)
        .saturating_mul(format.decode_overhead())
        .saturating_add(current);
    if rotates {
        peak = peak.max(current.saturating_mul(2));
    }
    let (mut w, mut h) = if rotates {
        (height, width)
    } else {
        (width, height)
    };
    for operation in operations {
        let (nw, nh) = after(w, h, operation);
        let result = pixels(nw, nh).saturating_mul(bpp);
        let step = match operation {
            // Cropped to the target's aspect ratio (a copy), then resized.
            Operation::ScaleAndCrop { .. } => {
                let (cw, ch) = cover_crop(w, h, nw, nh);
                current
                    .saturating_add(pixels(cw, ch).saturating_mul(bpp))
                    .saturating_add(pixels(cw, nh).saturating_mul(16))
                    .saturating_add(result)
            }
            Operation::Crop { .. } => current.saturating_add(result),
            Operation::Scale { .. } | Operation::Resize { .. } => current
                .saturating_add(pixels(w, nh).saturating_mul(16))
                .saturating_add(result),
        };
        peak = peak.max(step);
        current = result;
        (w, h) = (nw, nh);
    }
    let encoding = current.saturating_add(pixels(w, h).saturating_mul(output.encode_overhead()));
    peak.max(encoding).saturating_add(input_bytes)
}

/// Nanoseconds per pixel to copy or rotate a decoded image (orientation, crop).
const COPY_NANOS: u64 = 10;
/// Nanoseconds per source and per target pixel of a Lanczos resize.
const RESIZE_NANOS: u64 = 50;

/// What the cost model needs to know about a job, from the header and the structure.
#[derive(Debug, Clone, Copy)]
struct Job<'a> {
    format: RasterFormat,
    size: (u32, u32),
    found: structure::Structure,
    rotates: bool,
    operations: &'a [Operation],
    output: RasterFormat,
}

/// Each step of a job and its estimated nanoseconds, in order: decode, orientation, every
/// operation, encode. Proportional to the pixels each step touches (and a JPEG's scans).
fn steps(job: &Job<'_>) -> Vec<u64> {
    let (width, height) = job.size;
    let source = pixels(width, height);
    let mut steps = vec![source.saturating_mul(job.format.decode_nanos(job.found.scans))];
    let (mut w, mut h) = if job.rotates {
        steps.push(source.saturating_mul(COPY_NANOS));
        (height, width)
    } else {
        (width, height)
    };
    for operation in job.operations {
        let (nw, nh) = after(w, h, operation);
        let touched = match operation {
            Operation::Crop { .. } => pixels(nw, nh).saturating_mul(COPY_NANOS),
            _ => pixels(w, h)
                .saturating_add(pixels(nw, nh))
                .saturating_mul(RESIZE_NANOS),
        };
        steps.push(touched);
        (w, h) = (nw, nh);
    }
    steps.push(pixels(w, h).saturating_mul(job.output.encode_nanos()));
    steps
}

/// `nanos` at the reference speed, in milliseconds at this machine's
/// [`throughput_percent`](ImageLimits::throughput_percent) (rounded up).
fn millis(nanos: u64, limits: &ImageLimits) -> u64 {
    let percent = u64::from(limits.throughput_percent.max(1));
    nanos
        .saturating_mul(100)
        .div_ceil(percent)
        .div_ceil(1_000_000)
}

/// Refuse a job whose estimated time exceeds what is left of its budget.
fn check_cost(job: &Job<'_>, limits: &ImageLimits, deadline: Deadline) -> Result<()> {
    let total = steps(job).into_iter().fold(0_u64, u64::saturating_add);
    deadline.admit(millis(total, limits))
}

/// The time the cost model allows for normalising (no `rendition`) or deriving `rendition` from the
/// image at `input`, at `limits`' throughput, from its header and structure only. A job is
/// refused when this exceeds its budget.
pub fn estimate(
    input: &Path,
    format: RasterFormat,
    rendition: Option<&ImageRendition>,
    limits: &ImageLimits,
) -> Result<Duration> {
    let bytes = read_input(input)?;
    let deadline = Deadline::new(&ImageLimits {
        max_millis: u64::MAX,
        ..*limits
    });
    let (mut decoder, found) = decoder(bytes, format, limits, deadline)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let operations = rendition.map_or(&[][..], |rendition| rendition.operations.as_slice());
    let job = Job {
        format,
        size: decoder.dimensions(),
        found,
        rotates: rotates(orientation),
        operations,
        output: rendition
            .and_then(|rendition| rendition.format)
            .unwrap_or(format),
    };
    let nanos = if rendition.is_none() && streams(format, &found, limits) {
        streamed_nanos(job.size, &found)
    } else {
        steps(&job).into_iter().fold(0, u64::saturating_add)
    };
    Ok(Duration::from_millis(millis(nanos, limits)))
}

/// Whether normalisation streams this image frame by frame (a kept GIF animation).
fn streams(format: RasterFormat, found: &structure::Structure, limits: &ImageLimits) -> bool {
    format == RasterFormat::Gif && limits.animation == Animation::Keep && found.animated
}

/// A streamed animation: every frame decoded onto the canvas and encoded.
fn streamed_nanos((width, height): (u32, u32), found: &structure::Structure) -> u64 {
    let per_frame = RasterFormat::Gif.decode_nanos(1) + RasterFormat::Gif.encode_nanos();
    pixels(width, height)
        .saturating_mul(u64::from(found.frames))
        .saturating_mul(per_frame)
}

/// Refuse a job whose working set exceeds the allocation limit.
fn check_working_set(bytes: u64, limits: &ImageLimits) -> Result<()> {
    if bytes > limits.max_alloc_bytes {
        let mib = |b: u64| b.div_ceil(1024 * 1024);
        return Err(invalid(msg!(
            "media-image-too-much-memory",
            needed = mib(bytes),
            max = mib(limits.max_alloc_bytes)
        )));
    }
    Ok(())
}

/// The bytes of an image file, in memory (the decoders read them from there; they are
/// counted in the working set).
fn read_input(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(io_error)
}

/// A decoder over `bytes` whose header and structure are within the limits.
fn decoder(
    bytes: Vec<u8>,
    format: RasterFormat,
    limits: &ImageLimits,
    deadline: Deadline,
) -> Result<(impl ImageDecoder + use<>, structure::Structure)> {
    let found = walk(&bytes, format);
    let input = Timed {
        inner: Cursor::new(bytes),
        deadline,
    };
    let mut reader = ImageReader::with_format(input, format.image_format());
    reader.limits(decoder_limits(limits));
    let decoder = reader.into_decoder().map_err(|e| deadline.error(e))?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height, limits)?;
    check_structure(&found, width, height, limits)?;
    Ok((decoder, found))
}

fn rotates(orientation: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    matches!(
        orientation,
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH
    )
}

/// Format and displayed dimensions, from the header and the container structure only
/// (nothing is decoded). Also refuses an image whose normalisation would exceed the
/// allocation limit or, by the cost model, its time budget, so nothing accepted is too costly to process
/// later.
pub fn inspect(path: &Path, format: RasterFormat, limits: &ImageLimits) -> Result<ImageInfo> {
    let deadline = Deadline::new(limits);
    let bytes = read_input(path)?;
    let input_bytes = bytes.len() as u64;
    let (mut decoder, found) = decoder(bytes, format, limits, deadline)?;
    let (width, height) = decoder.dimensions();
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let rotated = rotates(orientation);
    check_working_set(
        working_set(
            format,
            decoder.color_type(),
            input_bytes,
            (width, height),
            rotated,
            &[],
            format,
        ),
        limits,
    )?;
    let job = Job {
        format,
        size: (width, height),
        found,
        rotates: rotated,
        operations: &[],
        output: format,
    };
    if streams(format, &found, limits) {
        deadline.admit(millis(streamed_nanos(job.size, &found), limits))?;
    } else {
        check_cost(&job, limits, deadline)?;
    }
    let (width, height) = if rotated {
        (height, width)
    } else {
        (width, height)
    };
    Ok(ImageInfo {
        format,
        width,
        height,
        animated: found.animated,
    })
}

/// Decode one frame (the first, for an animation), upright, after checking the job's
/// whole working set (`operations`, then encoding as `output`).
fn decode(
    path: &Path,
    format: RasterFormat,
    limits: &ImageLimits,
    deadline: Deadline,
    operations: &[Operation],
    output: RasterFormat,
) -> Result<(DynamicImage, Option<Vec<u8>>)> {
    let bytes = read_input(path)?;
    let input_bytes = bytes.len() as u64;
    let (mut decoder, found) = decoder(bytes, format, limits, deadline)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    check_working_set(
        working_set(
            format,
            decoder.color_type(),
            input_bytes,
            decoder.dimensions(),
            rotates(orientation),
            operations,
            output,
        ),
        limits,
    )?;
    // The whole job, by the cost model, before any pixel is decoded: codec compute cannot
    // be interrupted, so a job that cannot finish in time must not start.
    check_cost(
        &Job {
            format,
            size: decoder.dimensions(),
            found,
            rotates: rotates(orientation),
            operations,
            output,
        },
        limits,
        deadline,
    )?;
    let icc = decoder.icc_profile().ok().flatten();
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| deadline.error(e))?;
    deadline.check()?;
    image.apply_orientation(orientation);
    Ok((image, icc))
}

/// Re-encode `input` into `output` without metadata and upright (see the module docs).
/// Animations are flattened to their first frame unless the limits keep them (GIF only).
pub fn normalize(
    input: &Path,
    output: &Path,
    format: RasterFormat,
    limits: &ImageLimits,
) -> Result<ImageInfo> {
    let deadline = Deadline::new(limits);
    if format == RasterFormat::Gif && limits.animation == Animation::Keep {
        let bytes = read_input(input)?;
        if structure::gif(&bytes).animated {
            return normalize_animation(bytes, output, limits, deadline);
        }
    }
    let (image, icc) = decode(input, format, limits, deadline, &[], format)?;
    admit_encode(&image, format, limits, deadline)?;
    encode(&image, icc, output, format, 90, deadline)?;
    Ok(ImageInfo {
        format,
        width: image.width(),
        height: image.height(),
        animated: false,
    })
}

/// Bytes per canvas pixel one streamed GIF frame holds: the decoder's canvas, the frame
/// and the composed output (RGBA each), and the encoder's copy, palette and indices.
const STREAMED_FRAME_BYTES: u64 = 24;

/// Re-encode an animated GIF one frame at a time: never more than one frame in memory.
fn normalize_animation(
    bytes: Vec<u8>,
    output: &Path,
    limits: &ImageLimits,
    deadline: Deadline,
) -> Result<ImageInfo> {
    let found = structure::gif(&bytes);
    let input_bytes = bytes.len() as u64;
    let mut decoder = GifDecoder::new(Timed {
        inner: Cursor::new(bytes),
        deadline,
    })
    .map_err(|e| deadline.error(e))?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height, limits)?;
    check_structure(&found, width, height, limits)?;
    check_working_set(
        pixels(width, height)
            .saturating_mul(STREAMED_FRAME_BYTES)
            .saturating_add(input_bytes),
        limits,
    )?;
    decoder
        .set_limits(decoder_limits(limits))
        .map_err(|e| deadline.error(e))?;
    deadline.admit(millis(streamed_nanos((width, height), &found), limits))?;
    let per_frame = millis(
        streamed_nanos(
            (width, height),
            &structure::Structure { frames: 1, ..found },
        ),
        limits,
    );
    let file = File::create(output).map_err(io_error)?;
    let mut writer = Timed {
        inner: BufWriter::new(file),
        deadline,
    };
    let mut count = 0_u32;
    {
        let mut encoder = GifEncoder::new_with_speed(&mut writer, 10);
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| deadline.error(e))?;
        // `into_frames` decodes lazily: each frame is encoded and dropped before the
        // next one is decoded.
        for frame in decoder.into_frames() {
            deadline.check()?;
            deadline.admit(per_frame)?;
            let frame = frame.map_err(|e| deadline.error(e))?;
            count += 1;
            if count > found.frames {
                return Err(invalid("has more frames than its structure shows"));
            }
            encoder.encode_frame(frame).map_err(|e| deadline.error(e))?;
        }
    }
    if count == 0 {
        return Err(invalid("has no frames"));
    }
    writer.flush().map_err(io_error)?;
    Ok(ImageInfo {
        format: RasterFormat::Gif,
        width,
        height,
        animated: count > 1,
    })
}

/// Start encoding only while the rest of the budget covers it.
fn admit_encode(
    image: &DynamicImage,
    format: RasterFormat,
    limits: &ImageLimits,
    deadline: Deadline,
) -> Result<()> {
    let nanos = pixels(image.width(), image.height()).saturating_mul(format.encode_nanos());
    deadline.admit(millis(nanos, limits))
}

/// Encode `image` as `format` into a new file at `output`, at bounded effort.
fn encode(
    image: &DynamicImage,
    icc: Option<Vec<u8>>,
    output: &Path,
    format: RasterFormat,
    quality: u8,
    deadline: Deadline,
) -> Result<()> {
    let file = File::create(output).map_err(io_error)?;
    let mut writer = Timed {
        inner: BufWriter::new(file),
        deadline,
    };
    let with_icc = |encoder: &mut dyn ImageEncoderIcc| {
        if let Some(icc) = icc.clone() {
            // A format that cannot carry a profile simply goes without.
            encoder.attach_icc(icc);
        }
    };
    let failed = |error| deadline.error(error);
    match format {
        RasterFormat::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality.clamp(1, 100));
            with_icc(&mut encoder);
            DynamicImage::ImageRgb8(image.to_rgb8())
                .write_with_encoder(encoder)
                .map_err(failed)?;
        }
        RasterFormat::Png => {
            let mut encoder = PngEncoder::new_with_quality(
                &mut writer,
                CompressionType::Fast,
                PngFilter::Adaptive,
            );
            with_icc(&mut encoder);
            match image {
                DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
                    DynamicImage::ImageRgba16(image.to_rgba16()).write_with_encoder(encoder)
                }
                other => other.write_with_encoder(encoder),
            }
            .map_err(failed)?;
        }
        RasterFormat::Webp => {
            let mut encoder = WebPEncoder::new_lossless(&mut writer);
            with_icc(&mut encoder);
            let image = if image.color().has_alpha() {
                DynamicImage::ImageRgba8(image.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(image.to_rgb8())
            };
            image.write_with_encoder(encoder).map_err(failed)?;
        }
        RasterFormat::Gif => {
            let mut encoder = GifEncoder::new_with_speed(&mut writer, 10);
            encoder
                .encode_frame(image::Frame::new(image.to_rgba8()))
                .map_err(failed)?;
        }
    }
    writer.flush().map_err(io_error)
}

/// Lets `encode` attach a profile through one call whatever the encoder.
trait ImageEncoderIcc {
    fn attach_icc(&mut self, icc: Vec<u8>);
}

impl<T: ImageEncoder> ImageEncoderIcc for T {
    fn attach_icc(&mut self, icc: Vec<u8>) {
        let _ = self.set_icc_profile(icc);
    }
}

/// Render `rendition` from the image at `input` into `output`; returns the output's format
/// and dimensions. The whole job (decode, every operation, encode) is checked against
/// the allocation limit before decoding.
pub fn derive(
    input: &Path,
    output: &Path,
    source: RasterFormat,
    rendition: &ImageRendition,
    limits: &ImageLimits,
) -> Result<ImageInfo> {
    let deadline = Deadline::new(limits);
    let format = rendition.format.unwrap_or(source);
    let (mut image, icc) = decode(
        input,
        source,
        limits,
        deadline,
        &rendition.operations,
        format,
    )?;
    for operation in &rendition.operations {
        // Each step starts only while the rest of the budget covers it.
        let (width, height) = (image.width(), image.height());
        let (nw, nh) = after(width, height, operation);
        let nanos = match operation {
            Operation::Crop { .. } => pixels(nw, nh).saturating_mul(COPY_NANOS),
            _ => pixels(width, height)
                .saturating_add(pixels(nw, nh))
                .saturating_mul(RESIZE_NANOS),
        };
        deadline.admit(millis(nanos, limits))?;
        image = apply(image, operation);
        deadline.check()?;
    }
    admit_encode(&image, format, limits, deadline)?;
    encode(&image, icc, output, format, rendition.quality, deadline)?;
    Ok(ImageInfo {
        format,
        width: image.width(),
        height: image.height(),
        animated: false,
    })
}

/// Scale `(width, height)` to fit inside `(max_w, max_h)` keeping the aspect ratio; at
/// least one pixel each way.
fn fit(
    width: u32,
    height: u32,
    max_w: Option<u32>,
    max_h: Option<u32>,
    upscale: bool,
) -> (u32, u32) {
    let (w, h) = (f64::from(width), f64::from(height));
    let scale_w = max_w.map_or(f64::INFINITY, |max| f64::from(max) / w);
    let scale_h = max_h.map_or(f64::INFINITY, |max| f64::from(max) / h);
    let mut scale = scale_w.min(scale_h);
    if !scale.is_finite() || (!upscale && scale > 1.0) {
        scale = 1.0;
    }
    let side = |value: f64| (value * scale).round().clamp(1.0, f64::from(u32::MAX)) as u32;
    (side(w), side(h))
}

/// The largest centred region of a `width`×`height` image with the aspect ratio of
/// `target_w`×`target_h` (at least one pixel each way): what "scale and crop" keeps.
fn cover_crop(width: u32, height: u32, target_w: u32, target_h: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width), u64::from(height));
    let (tw, th) = (u64::from(target_w.max(1)), u64::from(target_h.max(1)));
    // Compare w/h with tw/th without dividing.
    let (cw, ch) = if w * th > h * tw {
        // Wider than the target: keep the full height.
        ((h * tw).div_ceil(th).min(w), h)
    } else {
        (w, (w * th).div_ceil(tw).min(h))
    };
    let side = |v: u64| u32::try_from(v.max(1)).unwrap_or(u32::MAX);
    (side(cw), side(ch))
}

fn apply(image: DynamicImage, operation: &Operation) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    match *operation {
        Operation::Scale {
            width: max_w,
            height: max_h,
            upscale,
        } => {
            let (w, h) = fit(width, height, max_w, max_h, upscale);
            if (w, h) == (width, height) {
                image
            } else {
                image.resize_exact(w, h, FilterType::Lanczos3)
            }
        }
        Operation::Resize {
            width: w,
            height: h,
        } => image.resize_exact(w, h, FilterType::Lanczos3),
        Operation::ScaleAndCrop {
            width: w,
            height: h,
        } => {
            // Crop to the target's aspect ratio first, then resize: no intermediate is
            // larger than the source or the target (resizing first to cover the box is
            // enormous for a very thin source).
            let (cw, ch) = cover_crop(width, height, w, h);
            image
                .crop_imm((width - cw) / 2, (height - ch) / 2, cw, ch)
                .resize_exact(w, h, FilterType::Lanczos3)
        }
        Operation::Crop {
            width: w,
            height: h,
            anchor,
        } => {
            let (w, h) = (w.min(width), h.min(height));
            let (x, y) = match anchor {
                Anchor::Center => ((width - w) / 2, (height - h) / 2),
                Anchor::TopLeft => (0, 0),
                Anchor::Top => ((width - w) / 2, 0),
                Anchor::Bottom => ((width - w) / 2, height - h),
            };
            image.crop_imm(x, y, w, h)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use proptest::prelude::*;

    use super::*;

    fn crc32(bytes: &[u8]) -> u32 {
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

    fn encoded(format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(2, 2)
            .write_to(&mut out, format)
            .expect("encodes");
        out.into_inner()
    }

    /// A valid 2×2 PNG whose header claims `width`×`height`.
    fn png_claiming(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = encoded(ImageFormat::Png);
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        let crc = crc32(&bytes[12..29]);
        bytes[29..33].copy_from_slice(&crc.to_be_bytes());
        bytes
    }

    /// A valid 2×2 GIF whose logical screen claims `width`×`height`.
    fn gif_claiming(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = encoded(ImageFormat::Gif);
        bytes[6..8].copy_from_slice(&width.to_le_bytes());
        bytes[8..10].copy_from_slice(&height.to_le_bytes());
        bytes
    }

    fn within(width: u64, height: u64, limits: &ImageLimits) -> bool {
        width > 0
            && height > 0
            && width <= u64::from(limits.max_width)
            && height <= u64::from(limits.max_height)
            && width * height <= limits.max_pixels
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// Whatever a header claims, inspection (which decodes no pixels) accepts it
        /// exactly when it is within the limits: an independent oracle over the real
        /// decoders' header parsing. The allocation limit is lifted here so the working
        /// set does not refuse first.
        #[test]
        fn header_claims_are_held_to_the_limits(
            width in prop_oneof![1u32..5000, 1u32..=0x7FFF_FFFF],
            height in prop_oneof![1u32..5000, 1u32..=0x7FFF_FFFF],
            max_side in 1u32..6000,
            max_pixels in 1u64..20_000_000,
        ) {
            let limits = ImageLimits {
                max_width: max_side,
                max_height: max_side,
                max_pixels,
                max_alloc_bytes: u64::MAX,
                ..ImageLimits::default()
            };
            let dir = tempfile::tempdir().expect("temp dir");
            let png = dir.path().join("x.png");
            std::fs::write(&png, png_claiming(width, height)).expect("written");
            let accepted = inspect(&png, RasterFormat::Png, &limits).is_ok();
            prop_assert_eq!(accepted, within(u64::from(width), u64::from(height), &limits));

            // Not below the 2×2 of its picture: one that sticks out of its screen is refused as well.
            let side = |claimed: u32| u16::try_from(claimed % 65_536).unwrap_or(2).max(2);
            let (w, h) = (side(width), side(height));
            let gif = dir.path().join("x.gif");
            std::fs::write(&gif, gif_claiming(w, h)).expect("written");
            let accepted = inspect(&gif, RasterFormat::Gif, &limits).is_ok();
            prop_assert_eq!(accepted, within(u64::from(w), u64::from(h), &limits));
        }

        /// The structure walks never panic, whatever the bytes.
        #[test]
        fn structure_walks_survive_any_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            for format in [RasterFormat::Gif, RasterFormat::Png, RasterFormat::Webp, RasterFormat::Jpeg] {
                let found = walk(&bytes, format);
                prop_assert!(found.frames >= 1);
            }
        }

        /// "Scale and crop" keeps the target's aspect ratio within one pixel and never
        /// more than the source.
        #[test]
        fn cover_crops_fit_the_source(
            w in 1u32..20_000, h in 1u32..20_000, tw in 1u32..5000, th in 1u32..5000,
        ) {
            let (cw, ch) = cover_crop(w, h, tw, th);
            prop_assert!(cw >= 1 && ch >= 1 && cw <= w && ch <= h);
            prop_assert!(cw == w || ch == h);
        }
    }

    #[test]
    fn fitting_keeps_the_aspect_ratio() {
        assert_eq!(fit(400, 200, Some(100), None, false), (100, 50));
        assert_eq!(fit(400, 200, None, Some(100), false), (200, 100));
        assert_eq!(fit(400, 200, Some(100), Some(10), false), (20, 10));
        assert_eq!(fit(40, 20, Some(100), None, false), (40, 20));
        assert_eq!(fit(40, 20, Some(100), None, true), (100, 50));
        assert_eq!(fit(40, 20, None, None, true), (40, 20));
        assert_eq!(fit(10_000, 1, Some(10), None, false), (10, 1));
        assert_eq!(cover_crop(4000, 1, 100, 100), (1, 1));
        assert_eq!(cover_crop(400, 200, 100, 100), (200, 200));
        assert_eq!(cover_crop(200, 400, 100, 50), (200, 100));
    }

    #[test]
    fn dimension_checks() {
        let limits = ImageLimits {
            max_width: 100,
            max_height: 100,
            max_pixels: 5000,
            ..ImageLimits::default()
        };
        assert!(check_dimensions(50, 100, &limits).is_ok());
        assert!(check_dimensions(0, 1, &limits).is_err());
        assert!(check_dimensions(101, 1, &limits).is_err());
        assert!(check_dimensions(1, 101, &limits).is_err());
        assert!(check_dimensions(100, 100, &limits).is_err());
        for format in [
            RasterFormat::Jpeg,
            RasterFormat::Png,
            RasterFormat::Gif,
            RasterFormat::Webp,
        ] {
            assert_eq!(RasterFormat::from_mime(format.mime()), Some(format));
            assert!(!format.extension().is_empty());
        }
        assert_eq!(RasterFormat::from_mime("image/svg+xml"), None);
    }

    #[test]
    fn working_sets_count_every_step() {
        let still = working_set(
            RasterFormat::Png,
            ColorType::Rgb8,
            10,
            (100, 100),
            false,
            &[],
            RasterFormat::Png,
        );
        assert_eq!(still, 10_000 * (3 + 16) + 10);
        let rotated = working_set(
            RasterFormat::Png,
            ColorType::Rgb8,
            0,
            (100, 100),
            true,
            &[],
            RasterFormat::Png,
        );
        assert_eq!(rotated, 10_000 * (3 + 16));
        // A thin source scaled and cropped to a large box: bounded by the target.
        let thin = working_set(
            RasterFormat::Png,
            ColorType::Rgb8,
            0,
            (4000, 1),
            false,
            &[Operation::ScaleAndCrop {
                width: 1000,
                height: 1000,
            }],
            RasterFormat::Png,
        );
        assert!(thin < 40 * 1024 * 1024, "{thin}");
        let crop = working_set(
            RasterFormat::Jpeg,
            ColorType::Rgb8,
            0,
            (100, 100),
            false,
            &[
                Operation::Crop {
                    width: 10,
                    height: 10,
                    anchor: Anchor::Center,
                },
                Operation::Resize {
                    width: 20,
                    height: 20,
                },
            ],
            RasterFormat::Jpeg,
        );
        assert_eq!(crop, 10_000 * (3 + 16));
    }

    #[test]
    fn deadlines_stop_readers_and_writers() {
        let limits = ImageLimits {
            max_millis: 1,
            ..ImageLimits::default()
        };
        let deadline = Deadline::new(&limits);
        std::thread::sleep(Duration::from_millis(5));
        assert!(deadline.check().is_err());
        let mut reader = Timed {
            inner: Cursor::new(vec![1_u8; 4]),
            deadline,
        };
        let mut buf = [0_u8; 4];
        assert!(reader.read(&mut buf).is_err());
        assert!(reader.fill_buf().is_err());
        assert!(reader.seek(SeekFrom::Start(0)).is_err());
        reader.consume(0);
        let mut writer = Timed {
            inner: Vec::new(),
            deadline,
        };
        assert!(writer.write(b"x").is_err());
        assert!(writer.flush().is_ok());
        assert!(matches!(
            deadline.error(ImageError::IoError(io::Error::other("x"))),
            Error::Validation(_)
        ));
        let fresh = Deadline::new(&ImageLimits::default());
        assert!(matches!(
            fresh.error(ImageError::IoError(io::Error::other("x"))),
            Error::Storage(_)
        ));
    }
}
