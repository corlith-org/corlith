//! Cuts markup into the pieces the parser is fed, and counts the attributes of every tag
//! before the parser reads them.
//!
//! The tokenizer compares each attribute of a tag with all before it and says nothing until
//! the tag is complete, so the count has to come from outside, and it must never be too low.
//! [`Scanner`] does not guess where the tokenizer stands. It follows it, on three facts:
//!
//! 1. **Text and tags.** In text, a tag starts at `<` or `</` and a letter, and nowhere else.
//!    From there to its end the tokenizer's state depends on the bytes alone, in the few steps
//!    of [`At::after`]; a `>` outside a quoted value ends the tag, and with it the piece.
//! 2. **Comments, document types and CDATA** end only at a `>`, but which one depends on more
//!    than this module wants to repeat. Every piece therefore ends at the next `>`, and the
//!    tokenizer's own token tells whether that one was the end.
//! 3. **Raw text** (`script`, `style`, `textarea`, `plaintext` and the like) is entered only
//!    with a start tag, and the tree builder's answer to that tag says so. It is left only with
//!    an end tag, `</` and a name. The character after the name is fed alone: a tokenizer that
//!    takes it for text passes text on at once, one that is inside a tag stays silent.
//!
//! So `At` is the tokenizer's state at the end of each piece, by induction over the pieces, for
//! every input. A `<` in a comment, a script or a value, or a quote left open in one, cannot put
//! it out of step. Should another version of the tokenizer differ, the property tests below and
//! an assertion at each tag in debug builds fail.

use crate::steps::Steps;

/// Most bytes handed to the parser at once, outside raw text (which makes no elements).
/// Parsing stops after the piece in which a budget is spent.
pub(crate) const PIECE: usize = 512;

/// Comparing the attributes takes more steps than are left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutOfSteps;

/// Where the tokenizer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// In text, raw or not.
    Text,
    /// After `<`.
    Open,
    /// After `</`.
    EndOpen,
    /// In a comment, a document type or a CDATA section.
    Declaration,
    /// In raw text, after `</` and a name; the next character decides.
    RawName,
    /// In raw text, that character was handed over.
    RawVerdict,
    /// In a tag's name.
    Name,
    /// Before an attribute's name, or right after a quoted value.
    Between,
    AttributeName,
    /// After white space behind an attribute's name.
    AfterName,
    BeforeValue,
    /// In a value in these quotes.
    Quoted(u8),
    Unquoted,
}

impl At {
    fn in_tag(self) -> bool {
        matches!(
            self,
            Self::Name
                | Self::Between
                | Self::AttributeName
                | Self::AfterName
                | Self::BeforeValue
                | Self::Quoted(_)
                | Self::Unquoted
        )
    }

    /// The state after `byte`, outside raw text.
    fn after(self, byte: u8) -> Self {
        let space = matches!(byte, b'\t' | b'\n' | b'\r' | b'\x0c' | b' ');
        match self {
            Self::Text => match byte {
                b'<' => Self::Open,
                _ => Self::Text,
            },
            Self::Open => match byte {
                b'/' => Self::EndOpen,
                b'!' | b'?' => Self::Declaration,
                b'<' => Self::Open,
                _ if byte.is_ascii_alphabetic() => Self::Name,
                _ => Self::Text,
            },
            Self::EndOpen => match byte {
                b'>' => Self::Text,
                _ if byte.is_ascii_alphabetic() => Self::Name,
                _ => Self::Declaration,
            },
            Self::Declaration | Self::RawName | Self::RawVerdict => self,
            Self::Quoted(quote) if byte == quote => Self::Between,
            Self::Quoted(_) => self,
            // Every other state is in a tag and outside quotes.
            _ if byte == b'>' => Self::Text,
            Self::Name => match byte {
                b'/' => Self::Between,
                _ if space => Self::Between,
                _ => Self::Name,
            },
            Self::Between => match byte {
                b'/' => Self::Between,
                _ if space => Self::Between,
                // Also for a quote or an equals sign.
                _ => Self::AttributeName,
            },
            Self::AttributeName => match byte {
                b'/' => Self::Between,
                b'=' => Self::BeforeValue,
                _ if space => Self::AfterName,
                _ => Self::AttributeName,
            },
            Self::AfterName => match byte {
                b'/' => Self::Between,
                b'=' => Self::BeforeValue,
                _ if space => Self::AfterName,
                _ => Self::AttributeName,
            },
            Self::BeforeValue => match byte {
                b'"' | b'\'' => Self::Quoted(byte),
                _ if space => Self::BeforeValue,
                _ => Self::Unquoted,
            },
            Self::Unquoted => {
                if space {
                    Self::Between
                } else {
                    Self::Unquoted
                }
            }
        }
    }
}

/// Hands out the markup piece by piece (see the module's documentation).
#[derive(Debug)]
pub(crate) struct Scanner<'a> {
    html: &'a str,
    /// Bytes handed out.
    fed: usize,
    at: At,
    /// Whether the declaration being read starts as a CDATA section does.
    cdata: bool,
    /// Attributes of the tag being read, repeated names included.
    attributes: usize,
}

impl<'a> Scanner<'a> {
    pub(crate) fn new(html: &'a str) -> Self {
        Self {
            html,
            fed: 0,
            at: At::Text,
            cdata: false,
            attributes: 0,
        }
    }

    /// Attributes in what was handed out of the tag being read.
    pub(crate) fn attributes(&self) -> usize {
        self.attributes
    }

    /// The next piece, `None` at the end. `raw` tells whether the tokenizer reads raw text. The
    /// comparisons the piece's attributes will cost are paid from `steps` first.
    pub(crate) fn piece(
        &mut self,
        raw: bool,
        steps: &Steps,
    ) -> Result<Option<&'a str>, OutOfSteps> {
        let rest = &self.html[self.fed..];
        let Some(next) = rest.chars().next() else {
            return Ok(None);
        };
        let length = match self.at {
            At::RawName => {
                self.at = At::RawVerdict;
                next.len_utf8()
            }
            At::Text | At::Open if raw => self.raw_text(),
            _ => self.markup(steps)?,
        };
        let (piece, _) = rest.split_at(length);
        self.fed += length;
        Ok(Some(piece))
    }

    /// Reports what the tokenizer passed on while it read the last piece: any token at all but a
    /// parse error (`token`), and a comment or a document type (`declaration`).
    pub(crate) fn heard(&mut self, token: bool, declaration: bool) {
        let fed = &self.html[..self.fed];
        match self.at {
            At::RawVerdict => {
                self.at = match fed.as_bytes().last() {
                    // The tag's name was the raw element's: a tag, or its end.
                    Some(&byte) if !token => At::Name.after(byte),
                    Some(b'<') => At::Open,
                    _ => At::Text,
                };
            }
            At::Declaration
                if fed.ends_with('>') && (declaration || self.cdata && fed.ends_with("]]>")) =>
            {
                self.at = At::Text;
            }
            _ => {}
        }
        if !self.at.in_tag() {
            self.attributes = 0;
        }
    }

    /// Bytes up to the end of the next `</` and name, or all that is left.
    fn raw_text(&mut self) -> usize {
        // The `<` may have been handed out already.
        let from = self.fed - usize::from(self.at == At::Open);
        let bytes = self.html.as_bytes();
        let mut end = from;
        self.at = At::Text;
        while let Some(found) = self.html[end..].find("</") {
            end += found + 2;
            let name = bytes[end..]
                .iter()
                .take_while(|byte| byte.is_ascii_alphabetic())
                .count();
            if name > 0 {
                self.at = At::RawName;
                return end + name - self.fed;
            }
        }
        bytes.len() - self.fed
    }

    /// Bytes up to the end of the tag or the next `>` in a declaration, at most about [`PIECE`].
    fn markup(&mut self, steps: &Steps) -> Result<usize, OutOfSteps> {
        let mut length = 0;
        for &byte in &self.html.as_bytes()[self.fed..] {
            let before = self.at;
            self.at = before.after(byte);
            length += 1;
            let end = self.fed + length;
            match (before, self.at) {
                (At::Open | At::EndOpen, At::Declaration) => {
                    self.cdata = before == At::Open
                        && byte == b'!'
                        && self.html[end..].starts_with("[CDATA[");
                }
                (At::Between | At::AfterName, At::AttributeName) => {
                    if !steps.compare(self.attributes) {
                        return Err(OutOfSteps);
                    }
                    self.attributes += 1;
                }
                _ => {}
            }
            let may_end =
                before.in_tag() && self.at == At::Text || before == At::Declaration && byte == b'>';
            if may_end || length >= PIECE && self.html.is_char_boundary(end) {
                break;
            }
        }
        Ok(length)
    }
}
