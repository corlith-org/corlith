//! XML read as events, a bounded piece at a time.
//!
//! The parser under it (`quick-xml`) never opens a file and expands no entity on its own. Here
//! a document type is refused, only the five names XML itself defines and character numbers are
//! resolved (any other reference stays the text it is written as), and one piece of the file may
//! only be so long: the buffer it is read into cannot grow past that.

use std::io::{self, BufRead, Read};

use quick_xml::XmlVersion;
use quick_xml::events::Event;

use crate::{Limits, ReadError};

/// A reader that gives at most `left` more bytes, then an error.
struct Metered<'a> {
    inner: &'a mut dyn BufRead,
    left: usize,
    over: bool,
}

impl Read for Metered<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = {
            let available = self.fill_buf()?;
            let read = available.len().min(buf.len());
            buf[..read].copy_from_slice(&available[..read]);
            read
        };
        self.consume(read);
        Ok(read)
    }
}

impl BufRead for Metered<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let available = self.inner.fill_buf()?;
        if available.is_empty() {
            return Ok(available);
        }
        if self.left == 0 {
            self.over = true;
            return Err(io::Error::other("a piece of the file is too long"));
        }
        let most = available.len().min(self.left);
        Ok(&available[..most])
    }

    fn consume(&mut self, amount: usize) {
        self.left = self.left.saturating_sub(amount);
        self.inner.consume(amount);
    }
}

/// What the document holds next.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
    },
    End,
    Text(String),
    /// The document's element ended, and nothing but space follows.
    Done,
}

pub(crate) struct Xml<'a> {
    reader: quick_xml::Reader<Metered<'a>>,
    buffer: Vec<u8>,
    limits: Limits,
    depth: usize,
    /// The document's element has begun.
    begun: bool,
    /// An empty element whose end is still to be given.
    ending: bool,
}

/// The most attributes of an element that are read.
const MAX_ATTRIBUTES: usize = 32;

impl<'a> Xml<'a> {
    pub(crate) fn new(inner: &'a mut dyn BufRead, limits: &Limits) -> Self {
        let mut reader = quick_xml::Reader::from_reader(Metered {
            inner,
            left: limits.event,
            over: false,
        });
        let config = reader.config_mut();
        // `a & b` is common in files written by hand-made plugins; it is text, not a reference.
        config.allow_dangling_amp = true;
        Self {
            reader,
            buffer: Vec::new(),
            limits: *limits,
            depth: 0,
            begun: false,
            ending: false,
        }
    }

    pub(crate) fn at(&self) -> u64 {
        self.reader.buffer_position()
    }

    pub(crate) fn malformed(&self, why: &'static str) -> ReadError {
        ReadError::Malformed { at: self.at(), why }
    }

    pub(crate) fn over(&self, what: &'static str) -> ReadError {
        ReadError::Limit {
            at: self.at(),
            what,
        }
    }

    fn deeper(&mut self) -> Result<(), ReadError> {
        if self.depth == 0 && self.begun {
            return Err(self.malformed("something follows the document's element"));
        }
        self.begun = true;
        self.depth += 1;
        if self.depth > self.limits.depth {
            return Err(self.over("elements nest too deep"));
        }
        Ok(())
    }

    pub(crate) fn next(&mut self) -> Result<Piece, ReadError> {
        if self.ending {
            self.ending = false;
            self.depth = self.depth.saturating_sub(1);
            return Ok(Piece::End);
        }
        loop {
            // A long text must not keep its memory for the rest of the file.
            if self.buffer.capacity() > 1024 * 1024 {
                self.buffer = Vec::new();
            }
            self.buffer.clear();
            self.reader.get_mut().left = self.limits.event;
            let event = match self.reader.read_event_into(&mut self.buffer) {
                Ok(event) => event.into_owned(),
                Err(quick_xml::Error::Io(error)) => {
                    return Err(if self.reader.get_ref().over {
                        self.over("one text or tag is too long")
                    } else {
                        ReadError::Io(io::Error::new(error.kind(), error.to_string()))
                    });
                }
                // The reader checks that each piece it gives is UTF-8.
                Err(quick_xml::Error::Encoding(_)) => {
                    return Err(self.malformed("it is not written in UTF-8"));
                }
                Err(quick_xml::Error::IllFormed(_)) => {
                    return Err(self.malformed("a tag is not closed, or not opened"));
                }
                Err(_) => return Err(self.malformed("it is not XML")),
            };
            let text = match event {
                Event::Start(start) => {
                    self.deeper()?;
                    return self.start(&start);
                }
                Event::Empty(start) => {
                    self.deeper()?;
                    self.ending = true;
                    return self.start(&start);
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    return Ok(Piece::End);
                }
                Event::Text(text) => cleaned(&text),
                Event::CData(text) => cleaned(&text),
                Event::GeneralRef(reference) => {
                    let name = cleaned(&reference);
                    resolved(&name).unwrap_or_else(|| format!("&{name};"))
                }
                Event::DocType(_) => {
                    return Err(self.malformed("it declares a document type, which is not read"));
                }
                Event::Decl(declaration) => {
                    if let Some(encoding) = declaration.encoding() {
                        let encoding =
                            encoding.map_err(|_| self.malformed("its first line is not XML"))?;
                        if !encoding.eq_ignore_ascii_case("utf-8") {
                            return Err(self.malformed("it is not written in UTF-8"));
                        }
                    }
                    continue;
                }
                Event::Comment(_) | Event::PI(_) => continue,
                Event::Eof => {
                    if self.depth > 0 || !self.begun {
                        return Err(self.malformed("it ends before it is complete"));
                    }
                    return Ok(Piece::Done);
                }
            };
            if self.depth == 0 {
                if text
                    .trim_matches(['\u{FEFF}', ' ', '\t', '\r', '\n'])
                    .is_empty()
                {
                    continue;
                }
                return Err(self.malformed("text stands outside the document's element"));
            }
            return Ok(Piece::Text(text));
        }
    }

    fn start(&self, start: &quick_xml::events::BytesStart<'_>) -> Result<Piece, ReadError> {
        let name = cleaned(start.name().as_ref());
        let mut attributes = Vec::new();
        for attribute in start.attributes().with_checks(false).take(MAX_ATTRIBUTES) {
            let attribute =
                attribute.map_err(|_| self.malformed("an attribute is not written as XML"))?;
            let key = cleaned(attribute.key.as_ref());
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|_| self.malformed("an attribute is not written as XML"))?;
            if value.len() > self.limits.short {
                return Err(self.over("an attribute is too long"));
            }
            attributes.push((key, cleaned(&value)));
        }
        Ok(Piece::Start { name, attributes })
    }
}

/// `text` without the control characters XML does not allow (a character number can still name
/// one), line ends as `\n`.
fn cleaned(text: &str) -> String {
    if !text.contains(|c: char| c.is_control() && c != '\n' && c != '\t') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| if c == '\r' { '\n' } else { c })
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// What the reference `name` stands for: one of XML's own five, or a character's number.
fn resolved(name: &str) -> Option<String> {
    let character = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(digits) => u32::from_str_radix(digits, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some(cleaned(&character.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str, limits: &Limits) -> Result<Vec<Piece>, ReadError> {
        let mut input = text.as_bytes();
        let mut xml = Xml::new(&mut input, limits);
        let mut pieces = Vec::new();
        loop {
            match xml.next()? {
                Piece::Done => return Ok(pieces),
                piece => pieces.push(piece),
            }
        }
    }

    fn text_of(text: &str) -> String {
        all(text, &Limits::DEFAULT)
            .expect("reads")
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Text(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn only_xmls_own_references_are_resolved() {
        assert_eq!(
            text_of("<a>1 &lt; 2 &amp;&#x41;&#66;&#27;[31m &nbsp; a & b<![CDATA[<b>&amp;]]></a>"),
            "1 < 2 &AB[31m &nbsp; a & b<b>&amp;"
        );
    }

    /// An entity that names a file, and one that grows, come from a document type: refused.
    #[test]
    fn a_document_type_is_refused() {
        for hostile in [
            "<!DOCTYPE a [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><a>&x;</a>",
            "<!DOCTYPE a [<!ENTITY l \"lol\"><!ENTITY m \"&l;&l;&l;\">]><a>&m;</a>",
            "<!DOCTYPE a SYSTEM \"http://example.com/x.dtd\"><a/>",
        ] {
            let error = all(hostile, &Limits::DEFAULT).expect_err("refused");
            assert!(error.to_string().contains("document type"), "{error}");
        }
    }

    #[test]
    fn depth_and_the_length_of_a_piece_are_bounded() {
        let limits = Limits {
            depth: 4,
            event: 1000,
            ..Limits::DEFAULT
        };
        assert!(all("<a><a><a><a/></a></a></a>", &limits).is_ok());
        let deep = all("<a><a><a><a><a/></a></a></a></a>", &limits).expect_err("too deep");
        assert!(matches!(deep, ReadError::Limit { .. }), "{deep}");
        for long in [
            format!("<a>{}</a>", "x".repeat(2000)),
            format!("<a><![CDATA[{}]]></a>", "x".repeat(2000)),
            format!("<a><!--{}--></a>", "x".repeat(2000)),
            format!("<{}/>", "x".repeat(2000)),
            format!("<a b=\"{}\"/>", "x".repeat(2000)),
        ] {
            let error = all(&long, &limits).expect_err("too long");
            assert!(matches!(error, ReadError::Limit { .. }), "{error}");
        }
    }

    #[test]
    fn a_file_cut_short_or_with_more_behind_it_is_refused() {
        for broken in [
            "",
            "   ",
            "<a>",
            "<a><b></a>",
            "<a/><b/>",
            "<a/>text",
            "text<a/>",
            "</a>",
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a/>",
        ] {
            assert!(all(broken, &Limits::DEFAULT).is_err(), "{broken}");
        }
        let mut latin: &[u8] = b"<a>\xe9</a>";
        let mut xml = Xml::new(&mut latin, &Limits::DEFAULT);
        assert!(xml.next().is_ok());
        assert!(xml.next().is_err());
    }

    /// Wherever a byte that is not UTF-8 stands, the file is refused and said to be so.
    #[test]
    fn a_byte_that_is_not_utf8_is_refused_wherever_it_stands() {
        let broken: [&[u8]; 7] = [
            b"<a>\xe9</a>",
            b"<\xe9/>",
            b"<a \xe9=\"x\"/>",
            b"<a b=\"\xe9\"/>",
            b"<a><![CDATA[\xe9]]></a>",
            b"<a>&\xe9;</a>",
            b"<a><!--\xe9--></a>",
        ];
        for mut input in broken {
            let shown = String::from_utf8_lossy(input).into_owned();
            let mut xml = Xml::new(&mut input, &Limits::DEFAULT);
            let error = loop {
                match xml.next() {
                    Ok(Piece::Done) => panic!("{shown} was read"),
                    Ok(_) => {}
                    Err(error) => break error,
                }
            };
            assert!(error.to_string().contains("UTF-8"), "{shown}: {error}");
        }
    }
}
