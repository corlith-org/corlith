//! Content-type detection from the bytes themselves, and the table of types this crate
//! knows.
//!
//! The declared type and the file name are never trusted: [`sniff`] looks at the first
//! bytes (magic numbers, then markup and script markers), and the upload pipeline checks
//! the result against the allow-list, the declared type and the extension. Anything that
//! a browser could execute or render as a document (HTML, XML, scripts, executables) is
//! detected as such and is never on any allow-list.

/// Bytes [`sniff`] needs (it looks no further).
pub const SNIFF_BYTES: usize = 8192;

/// One file type this crate can accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileType {
    pub mime: &'static str,
    /// Accepted file-name extensions, lower case; the first is canonical.
    pub extensions: &'static [&'static str],
    /// Served inline (displayed by the browser) rather than as a download.
    pub inline: bool,
    /// A raster image the image pipeline can decode.
    pub raster: bool,
}

/// Every type an upload may have. A site's allow-list is a subset.
pub const SUPPORTED: &[FileType] = &[
    FileType {
        mime: "image/jpeg",
        extensions: &["jpg", "jpeg", "jpe"],
        inline: true,
        raster: true,
    },
    FileType {
        mime: "image/png",
        extensions: &["png"],
        inline: true,
        raster: true,
    },
    FileType {
        mime: "image/gif",
        extensions: &["gif"],
        inline: true,
        raster: true,
    },
    FileType {
        mime: "image/webp",
        extensions: &["webp"],
        inline: true,
        raster: true,
    },
    // Accepted only after the SVG check (see `svg`), and always served as a download.
    FileType {
        mime: "image/svg+xml",
        extensions: &["svg"],
        inline: false,
        raster: false,
    },
    FileType {
        mime: "application/pdf",
        extensions: &["pdf"],
        inline: false,
        raster: false,
    },
    FileType {
        mime: "text/plain",
        extensions: &["txt", "text", "md", "csv", "log"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "application/zip",
        extensions: &["zip"],
        inline: false,
        raster: false,
    },
    FileType {
        mime: "audio/mpeg",
        extensions: &["mp3"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "audio/ogg",
        extensions: &["ogg", "oga"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "audio/wav",
        extensions: &["wav"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "video/mp4",
        extensions: &["mp4", "m4v"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "video/webm",
        extensions: &["webm"],
        inline: true,
        raster: false,
    },
    FileType {
        mime: "audio/mp4",
        extensions: &["m4a"],
        inline: true,
        raster: false,
    },
];

/// The supported type for a MIME type (aliases such as `image/jpg` included).
pub fn supported(mime: &str) -> Option<&'static FileType> {
    let mime = canonical(mime);
    SUPPORTED.iter().find(|t| t.mime == mime)
}

/// Lower-case, parameters stripped, common aliases mapped.
pub fn canonical(mime: &str) -> String {
    let base = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "image/jpg" | "image/pjpeg" => "image/jpeg".to_owned(),
        "audio/mp3" => "audio/mpeg".to_owned(),
        "audio/x-m4a" | "audio/m4a" => "audio/mp4".to_owned(),
        "audio/x-wav" | "audio/wave" => "audio/wav".to_owned(),
        "application/x-zip-compressed" => "application/zip".to_owned(),
        _ => base,
    }
}

/// What the bytes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    /// One of [`SUPPORTED`].
    Known(&'static FileType),
    /// Something a browser or operating system could run or render as a document:
    /// refused everywhere. The string names it for the error message.
    Dangerous(&'static str),
    /// Not recognised.
    Unknown,
}

const fn known(index: usize) -> Sniffed {
    Sniffed::Known(&SUPPORTED[index])
}

/// Markers that make text a document or script a browser might run, matched
/// case-insensitively anywhere in the sniffed prefix of text-like content.
const MARKUP: &[&[u8]] = &[
    b"<!doctype",
    b"<html",
    b"<head",
    b"<body",
    b"<script",
    b"<iframe",
    b"<object",
    b"<embed",
    b"<svg",
    b"<meta",
    b"<link",
    b"<style",
    b"<img",
    b"<a ",
    b"<form",
    b"<?xml",
    b"<?php",
    b"<%",
    b"javascript:",
    b"<x:xmpmeta",
];

/// Detect the type of a file from its first bytes (up to [`SNIFF_BYTES`]).
pub fn sniff(head: &[u8]) -> Sniffed {
    let head = &head[..head.len().min(SNIFF_BYTES)];
    if let Some(found) = binary(head) {
        return found;
    }
    // Text from here on: a byte-order mark is skipped.
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let trimmed = trim_start(text);
    if starts_with_ignore_case(trimmed, b"#!") {
        return Sniffed::Dangerous("a script");
    }
    if starts_with_ignore_case(trimmed, b"<svg") || svg_after_prolog(trimmed) {
        return known(4);
    }
    if MARKUP
        .iter()
        .any(|marker| contains_ignore_case(text, marker))
    {
        return Sniffed::Dangerous("HTML, XML or script markup");
    }
    if is_text(text) {
        return known(6);
    }
    Sniffed::Unknown
}

fn binary(head: &[u8]) -> Option<Sniffed> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    Some(if at(0, b"\xFF\xD8\xFF") {
        known(0)
    } else if at(0, b"\x89PNG\r\n\x1A\n") {
        known(1)
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        known(2)
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        known(3)
    } else if at(0, b"%PDF-") {
        known(5)
    } else if at(0, b"PK\x03\x04") || at(0, b"PK\x05\x06") {
        known(7)
    } else if at(0, b"ID3") || at(0, b"\xFF\xFB") || at(0, b"\xFF\xF3") || at(0, b"\xFF\xF2") {
        known(8)
    } else if at(0, b"OggS") {
        known(9)
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        known(10)
    } else if at(4, b"ftyp") {
        // ISO media: only the plain MP4 brands, and the one of sound alone; HEIC/AVIF and others are not supported.
        let brand = head.get(8..12)?;
        if [b"isom", b"iso2", b"mp41", b"mp42", b"avc1", b"M4V "]
            .iter()
            .any(|b| brand == *b)
        {
            known(11)
        } else if brand == b"M4A " {
            known(13)
        } else {
            Sniffed::Unknown
        }
    } else if at(0, b"\x1A\x45\xDF\xA3") {
        known(12)
    } else if at(0, b"MZ") {
        Sniffed::Dangerous("a Windows executable")
    } else if at(0, b"\x7FELF") {
        Sniffed::Dangerous("an ELF executable")
    } else if at(0, b"\xFE\xED\xFA\xCE")
        || at(0, b"\xFE\xED\xFA\xCF")
        || at(0, b"\xCE\xFA\xED\xFE")
        || at(0, b"\xCF\xFA\xED\xFE")
        || at(0, b"\xCA\xFE\xBA\xBE")
    {
        Sniffed::Dangerous("a Mach-O executable or Java class")
    } else if at(0, b"\0asm") {
        Sniffed::Dangerous("a WebAssembly module")
    } else if at(0, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        Sniffed::Dangerous("a legacy Office document (may carry macros)")
    } else {
        return None;
    })
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn starts_with_ignore_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

pub(crate) fn contains_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// `<?xml …?>`, comments and whitespace, then `<svg`.
fn svg_after_prolog(text: &[u8]) -> bool {
    let mut rest = text;
    loop {
        rest = trim_start(rest);
        if starts_with_ignore_case(rest, b"<svg") {
            return true;
        }
        let close: &[u8] = if starts_with_ignore_case(rest, b"<?xml") {
            b"?>"
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else {
            return false;
        };
        match rest.windows(close.len()).position(|window| window == close) {
            Some(end) => rest = &rest[end + close.len()..],
            None => return false,
        }
    }
}

/// UTF-8 (a character cut off at the end of the prefix is fine) without NUL or other
/// control characters besides tab, newline, carriage return and form feed.
fn is_text(bytes: &[u8]) -> bool {
    let valid = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() => {
            // Only an incomplete character at the very end.
            match std::str::from_utf8(&bytes[..error.valid_up_to()]) {
                Ok(text) => text,
                Err(_) => return false,
            }
        }
        Err(_) => return false,
    };
    !valid.is_empty()
        && valid
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\x0C'))
}

/// The refusal of an upload [`Sniffed::Dangerous`] as `what` names it: a sentence for the
/// person who uploaded it, in their language.
pub fn refusal(what: &str) -> corlith_core::Message {
    use corlith_core::msg;
    match what {
        "a script" => msg!("media-never-script"),
        "HTML, XML or script markup" => msg!("media-never-markup"),
        "a Windows executable" => msg!("media-never-windows-executable"),
        "an ELF executable" => msg!("media-never-elf-executable"),
        "a Mach-O executable or Java class" => msg!("media-never-macho-executable"),
        "a WebAssembly module" => msg!("media-never-webassembly"),
        "a legacy Office document (may carry macros)" => msg!("media-never-legacy-office"),
        other => msg!("media-never-other", what = other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_danger_has_its_own_refusal() {
        let heads: [&[u8]; 5] = [
            b"#!/bin/sh\necho",
            b"<html><script>",
            b"MZ\x90\x00\x03",
            b"\x7fELF\x02\x01",
            b"\x00asm\x01\x00\x00\x00",
        ];
        for head in heads {
            let Sniffed::Dangerous(what) = sniff(head) else {
                panic!("{head:?} is dangerous");
            };
            assert_ne!(refusal(what).id, "media-never-other", "{what}");
        }
    }

    fn mime(head: &[u8]) -> &'static str {
        match sniff(head) {
            Sniffed::Known(t) => t.mime,
            Sniffed::Dangerous(_) => "dangerous",
            Sniffed::Unknown => "unknown",
        }
    }

    #[test]
    fn magic_numbers() {
        assert_eq!(mime(b"\xFF\xD8\xFF\xE0rest"), "image/jpeg");
        assert_eq!(mime(b"\x89PNG\r\n\x1A\n...."), "image/png");
        assert_eq!(mime(b"GIF89a...."), "image/gif");
        assert_eq!(mime(b"GIF87a...."), "image/gif");
        assert_eq!(mime(b"RIFF\0\0\0\0WEBPVP8 "), "image/webp");
        assert_eq!(mime(b"RIFF\0\0\0\0WAVEfmt "), "audio/wav");
        assert_eq!(mime(b"%PDF-1.7"), "application/pdf");
        assert_eq!(mime(b"PK\x03\x04...."), "application/zip");
        assert_eq!(mime(b"ID3\x04"), "audio/mpeg");
        assert_eq!(mime(b"OggS\0"), "audio/ogg");
        assert_eq!(mime(b"\0\0\0\x18ftypisom"), "video/mp4");
        assert_eq!(mime(b"\0\0\0\x18ftypheic"), "unknown");
        assert_eq!(mime(b"\0\0\0\x18ftyp"), "unknown");
        assert_eq!(mime(b"\x1A\x45\xDF\xA3"), "video/webm");
    }

    #[test]
    fn executables_and_markup_are_dangerous() {
        for head in [
            &b"MZ\x90\0"[..],
            b"\x7FELF\x02",
            b"\xCF\xFA\xED\xFE",
            b"\xCA\xFE\xBA\xBE",
            b"\0asm\x01",
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1",
            b"#!/bin/sh\nrm -rf /",
            b"  #!/usr/bin/env python",
            b"<!DOCTYPE html><p>hi",
            b"\xEF\xBB\xBF<html>",
            b"hello <ScRiPt>alert(1)</script>",
            b"plain text then <iframe src=x>",
            b"<?xml version=\"1.0\"?><root/>",
            b"<?php system($_GET['c']);",
            b"click javascript:alert(1)",
            b"<% Response.Write(1) %>",
        ] {
            assert_eq!(
                mime(head),
                "dangerous",
                "{:?}",
                String::from_utf8_lossy(head)
            );
        }
    }

    #[test]
    fn svg_is_recognised_with_or_without_a_prolog() {
        assert_eq!(
            mime(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
            "image/svg+xml"
        );
        assert_eq!(
            mime(b"\xEF\xBB\xBF<?xml version='1.0'?>\n<!-- c --><svg></svg>"),
            "image/svg+xml"
        );
        // An unterminated prolog or comment is not SVG (and is markup).
        assert_eq!(mime(b"<?xml version='1.0'"), "dangerous");
        assert_eq!(mime(b"<!-- never closed <svg>"), "dangerous");
    }

    #[test]
    fn text_needs_valid_utf8_without_controls() {
        assert_eq!(mime("plain, ünïcode\ttext\r\n".as_bytes()), "text/plain");
        // A character cut off at the end of the prefix.
        assert_eq!(mime(&"é".as_bytes()[..1]), "unknown");
        assert_eq!(mime(&[b'a', 0xC3]), "text/plain");
        assert_eq!(mime(b"bin\0ary"), "unknown");
        assert_eq!(mime(&[0xFF, 0xFE, 0x00]), "unknown");
        assert_eq!(mime(b""), "unknown");
        assert_eq!(mime(b"\x1B[31m escape"), "unknown");
    }

    #[test]
    fn types_and_aliases() {
        assert_eq!(
            supported("image/JPG; charset=x").map(|t| t.mime),
            Some("image/jpeg")
        );
        assert_eq!(canonical("audio/mp3"), "audio/mpeg");
        assert_eq!(canonical("audio/x-wav"), "audio/wav");
        assert_eq!(canonical("application/x-zip-compressed"), "application/zip");
        assert!(supported("text/html").is_none());
        assert!(supported("image/svg+xml").is_some_and(|t| !t.inline));
        assert!(contains_ignore_case(b"abc", b""));
    }
}
