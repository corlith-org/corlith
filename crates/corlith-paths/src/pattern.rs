//! Patterns: text with `{token}` placeholders, filled from a content item.
//!
//! The replacer is deliberately small: a pattern is parsed once into literal text and
//! tokens from a fixed list ([`Token`]); an unknown token, an unclosed `{` or a stray `}` is
//! refused when the pattern is saved ([`Pattern::parse`]). Filling it ([`Pattern::render`])
//! only concatenates: a value is never parsed again, so a title containing `{id}` stays that
//! text, and nothing in a pattern or a value can run code or reach anything but the values
//! given. `{{` and `}}` write literal braces.

use std::fmt;

use chrono::{DateTime, Utc};
use corlith_core::{Message, Text, msg};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Longest pattern, in characters.
pub const MAX_PATTERN_CHARS: usize = 512;
/// Most tokens in one pattern.
pub const MAX_TOKENS: usize = 32;

/// The values a pattern may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    /// The item's title.
    Title,
    /// The identifier of its content type (subtype).
    Type,
    /// The label of its content type.
    TypeLabel,
    /// Its id.
    Id,
    /// Its creation date: `2026-12-14`, or one part of it.
    CreatedDate,
    CreatedYear,
    CreatedMonth,
    CreatedDay,
    /// The site's name.
    Site,
    /// The titles of a term's parents, top first, each as one segment of an alias (nothing
    /// for content items): only the parents a visitor who is not signed in may view, through
    /// a `parent` field such a visitor may see.
    Parents,
    /// The language of the version the value comes from (its code).
    Language,
}

impl Token {
    /// Every token, as written in a pattern (the admin lists them with
    /// [`description`](Self::description)).
    pub const ALL: [(Token, &'static str); 11] = [
        (Token::Title, "title"),
        (Token::Type, "type"),
        (Token::TypeLabel, "type_label"),
        (Token::Id, "id"),
        (Token::CreatedDate, "created"),
        (Token::CreatedYear, "created_year"),
        (Token::CreatedMonth, "created_month"),
        (Token::CreatedDay, "created_day"),
        (Token::Site, "site"),
        (Token::Parents, "parents"),
        (Token::Language, "language"),
    ];

    /// What the token stands for.
    pub fn description(self) -> Message {
        match self {
            Self::Title => msg!("paths-token-title"),
            Self::Type => msg!("paths-token-type"),
            Self::TypeLabel => msg!("paths-token-type-label"),
            Self::Id => msg!("paths-token-id"),
            Self::CreatedDate => msg!("paths-token-created"),
            Self::CreatedYear => msg!("paths-token-created-year"),
            Self::CreatedMonth => msg!("paths-token-created-month"),
            Self::CreatedDay => msg!("paths-token-created-day"),
            Self::Site => msg!("paths-token-site"),
            Self::Parents => msg!("paths-token-parents"),
            Self::Language => msg!("paths-token-language"),
        }
    }

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(token, _)| *token == self)
            .map_or("", |(_, name)| name)
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(token, _)| *token)
    }
}

/// Why a pattern was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    TooLong,
    TooManyTokens,
    Unknown(String),
    Unclosed,
    StrayBrace,
    Forbidden,
}

impl PatternError {
    /// What is wrong, as a message.
    pub fn message(&self) -> Message {
        match self {
            Self::TooLong => msg!("paths-pattern-too-long", max = MAX_PATTERN_CHARS),
            Self::TooManyTokens => msg!("paths-pattern-too-many-tokens", max = MAX_TOKENS),
            Self::Unknown(name) => {
                let known: Vec<String> = Token::ALL
                    .iter()
                    .map(|(_, name)| format!("{{{name}}}"))
                    .collect();
                msg!(
                    "paths-pattern-unknown-token",
                    name = name.as_str(),
                    known = known.join(", ")
                )
            }
            Self::Unclosed => msg!("paths-pattern-unclosed"),
            Self::StrayBrace => msg!("paths-pattern-stray-brace"),
            Self::Forbidden => msg!("paths-pattern-forbidden"),
        }
    }
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Text::from(self.message()))
    }
}

impl std::error::Error for PatternError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Token(Token),
}

/// A parsed pattern. Serialized as its source text; deserializing parses (and so refuses
/// what [`Pattern::parse`] refuses).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pattern {
    source: String,
    parts: Vec<Part>,
}

/// The values of one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenValues {
    pub title: String,
    pub subtype: String,
    pub subtype_label: String,
    pub id: String,
    pub created: DateTime<Utc>,
    pub site: String,
    /// A term's parents' titles, top first (empty for anything else).
    pub parents: Vec<String>,
    /// The version's language code.
    pub language: String,
}

impl TokenValues {
    fn get(&self, token: Token) -> String {
        match token {
            Token::Title => self.title.clone(),
            Token::Type => self.subtype.clone(),
            Token::TypeLabel => self.subtype_label.clone(),
            Token::Id => self.id.clone(),
            Token::CreatedDate => self.created.format("%Y-%m-%d").to_string(),
            Token::CreatedYear => self.created.format("%Y").to_string(),
            Token::CreatedMonth => self.created.format("%m").to_string(),
            Token::CreatedDay => self.created.format("%d").to_string(),
            Token::Site => self.site.clone(),
            Token::Parents => self.parents.join("/"),
            Token::Language => self.language.clone(),
        }
    }
}

impl Pattern {
    /// Parse `source` (see the module documentation). An empty pattern is valid and renders
    /// as nothing.
    pub fn parse(source: &str) -> Result<Self, PatternError> {
        if source.chars().count() > MAX_PATTERN_CHARS {
            return Err(PatternError::TooLong);
        }
        if source.chars().any(crate::canonical::is_invisible)
            || source.chars().any(char::is_control)
        {
            return Err(PatternError::Forbidden);
        }
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut tokens = 0;
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    text.push('{');
                }
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    text.push('}');
                }
                '}' => return Err(PatternError::StrayBrace),
                '{' => {
                    let mut name = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some('{') | None => return Err(PatternError::Unclosed),
                            Some(c) => name.push(c),
                        }
                    }
                    let token = Token::from_name(name.trim())
                        .ok_or_else(|| PatternError::Unknown(name.clone()))?;
                    tokens += 1;
                    if tokens > MAX_TOKENS {
                        return Err(PatternError::TooManyTokens);
                    }
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(Part::Token(token));
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(Self {
            source: source.to_owned(),
            parts,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The tokens it uses, in order.
    pub fn tokens(&self) -> impl Iterator<Item = Token> + '_ {
        self.parts.iter().filter_map(|part| match part {
            Part::Token(token) => Some(*token),
            Part::Text(_) => None,
        })
    }

    /// The pattern filled with `values`, each value passed through `value` first (an alias
    /// pattern cleans each value as one segment, so a `/` in a title cannot add a segment).
    /// `{parents}` is each parent's title passed through `value` on its own, joined by `/`:
    /// one segment per parent, however a title is spelled.
    pub fn render(&self, values: &TokenValues, value: impl Fn(&str) -> String) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Token(Token::Parents) => {
                    let parents: Vec<String> =
                        values.parents.iter().map(|title| value(title)).collect();
                    out.push_str(&parents.join("/"));
                }
                Part::Token(token) => out.push_str(&value(&values.get(*token))),
            }
        }
        out
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

impl Serialize for Pattern {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.source)
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = String::deserialize(deserializer)?;
        Self::parse(&source).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> TokenValues {
        TokenValues {
            title: "Hello {id} World".into(),
            subtype: "article".into(),
            subtype_label: "Article".into(),
            id: "0193".into(),
            created: DateTime::parse_from_rfc3339("2026-03-04T05:06:07Z")
                .expect("date")
                .with_timezone(&Utc),
            site: "Corlith".into(),
            parents: vec!["Top / level".into(), "Middle".into()],
            language: "fr".into(),
        }
    }

    #[test]
    fn parents_are_one_segment_each() {
        let pattern = Pattern::parse("{language}/{parents}/{title}").expect("valid");
        let slug = |text: &str| text.replace('/', "-").replace(' ', "");
        assert_eq!(
            pattern.render(&values(), slug),
            "fr/Top-level/Middle/Hello{id}World"
        );
        let mut flat = values();
        flat.parents.clear();
        assert_eq!(pattern.render(&flat, slug), "fr//Hello{id}World");
    }

    #[test]
    fn tokens_are_replaced_once() {
        let pattern = Pattern::parse("{type}/{created_year}/{ title }").expect("valid");
        assert_eq!(
            pattern.render(&values(), str::to_owned),
            "article/2026/Hello {id} World"
        );
        let braces =
            Pattern::parse("{{title}} {created} {created_month}-{created_day}").expect("valid");
        assert_eq!(
            braces.render(&values(), str::to_owned),
            "{title} 2026-03-04 03-04"
        );
        assert!(Pattern::parse("").expect("empty").is_empty());
    }

    #[test]
    fn bad_patterns_are_refused() {
        assert_eq!(
            Pattern::parse("{nope}"),
            Err(PatternError::Unknown("nope".into()))
        );
        assert_eq!(Pattern::parse("{title"), Err(PatternError::Unclosed));
        assert_eq!(Pattern::parse("{ti{tle}"), Err(PatternError::Unclosed));
        assert_eq!(Pattern::parse("title}"), Err(PatternError::StrayBrace));
        assert_eq!(Pattern::parse("a\u{202e}b"), Err(PatternError::Forbidden));
        assert_eq!(
            Pattern::parse(&"{id}".repeat(33)),
            Err(PatternError::TooManyTokens)
        );
        assert_eq!(Pattern::parse(&"x".repeat(513)), Err(PatternError::TooLong));
        assert!(
            PatternError::Unknown("x".into())
                .to_string()
                .contains("{title}")
        );
        let parsed: Result<Pattern, _> = serde_json::from_value(serde_json::json!("{bad}"));
        assert!(parsed.is_err());
    }
}
