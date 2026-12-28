//! The theme stylesheet filter: parse, check against allow-lists, scope, re-serialise.
//!
//! A theme's stylesheet is never served as written. It is tokenised by the rules of CSS
//! Syntax Level 3 ([`tokenize`]), parsed into rules, and every rule, selector, property,
//! value, function and `url()` is checked against the allow-lists below. Anything outside
//! them refuses the whole stylesheet with the reasons (and line numbers), so an author sees
//! what to change; nothing is silently dropped (a silent drop could leave a theme looking
//! right in one browser and differently in another). What passes is written out again by
//! this module, canonically, from the parsed values: comments are gone, identifiers are
//! limited to a plain character set, strings are re-escaped, every `url()` is rewritten to
//! the theme's own fingerprinted file, and every selector is put inside the theme's scope
//! ([`SCOPE_CLASS`]), so the stylesheet can only reach elements inside a public page's
//! themed root — never the admin, never a page that takes credentials.
//!
//! What a theme stylesheet cannot do, by construction:
//!
//! * load anything from elsewhere: no `@import`, no `@font-face` (fonts are declared in the
//!   manifest), no `url()` that does not name a file of the package (no scheme, no `//`,
//!   no `data:`, no query or fragment, no way out of the package with `..`);
//! * run anything: no `expression()`, `behavior`, `-moz-binding`, `attr()`, `image-set()`,
//!   `element()`, `paint()` or any other function outside the allow-list;
//! * read form values: attribute selectors only on presentational attributes
//!   (`aria-*` states, `dir`, `lang`, `role`, `hidden`, `open`, `disabled`, Corlith's
//!   `data-zone`/`data-piece`/`data-kind`/`data-arrangement`), never `value`, `name`,
//!   `type`, `href` or `src` — and with no remote `url()` there is nowhere to send a match. A
//!   field itself can be reached and styled, by its id (`#password`), its element name or its
//!   place, and so can the states a pseudo-class tells (`:focus`, `:placeholder-shown`,
//!   `:invalid`): that says whether something was typed, never what;
//! * escape its scope: `html`, `body` and `:root` may only start a selector and then mean
//!   the theme's root; `:host`, `:scope` and nesting (`&`) are refused;
//! * override reduced motion: `!important` on animation, transition and scroll-behaviour
//!   properties is refused (Corlith's own reduced-motion rule uses `!important`);
//! * change Corlith's design tokens: custom properties named `--corlith-…` are the
//!   settings' (contrast-checked at save) and cannot be declared;
//! * collide with Corlith's own animations: `@keyframes` names start with `theme-`.
//!
//! The Page Designer's sheets are written by Corlith's own compiler from typed values, never by
//! a person. [`check_design`] reads each with the same parser against a much shorter list
//! before it is served, so a fault in the compiler cannot reach a visitor.

use std::fmt::Write as _;

/// The class of the element every theme rule is scoped to: the public pages' root while the
/// theme's stylesheets apply, sign-in and the other account pages included (never on admin pages).
pub const SCOPE_CLASS: &str = "corlith-themed";
/// Largest stylesheet accepted, in bytes.
pub const MAX_STYLESHEET_BYTES: usize = 256 * 1024;
/// Most tokens in one stylesheet.
pub const MAX_TOKENS: usize = 200_000;
/// Most rules (style rules and at-rules) in one stylesheet.
pub const MAX_RULES: usize = 5_000;
/// Deepest nesting of brackets, parentheses and functions.
pub const MAX_NESTING: usize = 16;
/// Deepest nesting of `@media` / `@supports` blocks.
pub const MAX_AT_NESTING: usize = 3;
/// Most selectors in one selector list.
pub const MAX_SELECTORS: usize = 64;
/// Most problems reported for one stylesheet.
pub const MAX_PROBLEMS: usize = 20;
/// Longest identifier.
const MAX_IDENT: usize = 128;
/// Longest string.
const MAX_STRING: usize = 1_024;

/// Properties a theme may declare (lower case).
pub const PROPERTIES: &[&str] = &[
    "accent-color",
    "align-content",
    "align-items",
    "align-self",
    "all",
    "animation",
    "animation-delay",
    "animation-direction",
    "animation-duration",
    "animation-fill-mode",
    "animation-iteration-count",
    "animation-name",
    "animation-play-state",
    "animation-timing-function",
    "appearance",
    "aspect-ratio",
    "backface-visibility",
    "background",
    "background-attachment",
    "background-blend-mode",
    "background-clip",
    "background-color",
    "background-image",
    "background-origin",
    "background-position",
    "background-position-x",
    "background-position-y",
    "background-repeat",
    "background-size",
    "block-size",
    "border",
    "border-block",
    "border-block-color",
    "border-block-end",
    "border-block-end-color",
    "border-block-end-style",
    "border-block-end-width",
    "border-block-start",
    "border-block-start-color",
    "border-block-start-style",
    "border-block-start-width",
    "border-block-style",
    "border-block-width",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-end-end-radius",
    "border-end-start-radius",
    "border-image",
    "border-image-outset",
    "border-image-repeat",
    "border-image-slice",
    "border-image-source",
    "border-image-width",
    "border-inline",
    "border-inline-color",
    "border-inline-end",
    "border-inline-end-color",
    "border-inline-end-style",
    "border-inline-end-width",
    "border-inline-start",
    "border-inline-start-color",
    "border-inline-start-style",
    "border-inline-start-width",
    "border-inline-style",
    "border-inline-width",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-start-end-radius",
    "border-start-start-radius",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-width",
    "bottom",
    "box-decoration-break",
    "box-shadow",
    "box-sizing",
    "break-after",
    "break-before",
    "break-inside",
    "caption-side",
    "caret-color",
    "clear",
    "clip-path",
    "color",
    "color-scheme",
    "column-count",
    "column-fill",
    "column-gap",
    "column-rule",
    "column-rule-color",
    "column-rule-style",
    "column-rule-width",
    "column-span",
    "column-width",
    "columns",
    "contain",
    "container",
    "container-name",
    "container-type",
    "content",
    "counter-increment",
    "counter-reset",
    "counter-set",
    "cursor",
    "direction",
    "display",
    "empty-cells",
    "filter",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font",
    "font-family",
    "font-feature-settings",
    "font-kerning",
    "font-optical-sizing",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-synthesis",
    "font-variant",
    "font-variant-caps",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variation-settings",
    "font-weight",
    "gap",
    "grid",
    "grid-area",
    "grid-auto-columns",
    "grid-auto-flow",
    "grid-auto-rows",
    "grid-column",
    "grid-column-end",
    "grid-column-start",
    "grid-row",
    "grid-row-end",
    "grid-row-start",
    "grid-template",
    "grid-template-areas",
    "grid-template-columns",
    "grid-template-rows",
    "hanging-punctuation",
    "height",
    "hyphens",
    "image-rendering",
    "inline-size",
    "inset",
    "inset-block",
    "inset-block-end",
    "inset-block-start",
    "inset-inline",
    "inset-inline-end",
    "inset-inline-start",
    "isolation",
    "justify-content",
    "justify-items",
    "justify-self",
    "left",
    "letter-spacing",
    "line-break",
    "line-height",
    "list-style",
    "list-style-image",
    "list-style-position",
    "list-style-type",
    "margin",
    "margin-block",
    "margin-block-end",
    "margin-block-start",
    "margin-bottom",
    "margin-inline",
    "margin-inline-end",
    "margin-inline-start",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-block-size",
    "max-height",
    "max-inline-size",
    "max-width",
    "min-block-size",
    "min-height",
    "min-inline-size",
    "min-width",
    "mix-blend-mode",
    "object-fit",
    "object-position",
    "opacity",
    "order",
    "orphans",
    "outline",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow",
    "overflow-wrap",
    "overflow-x",
    "overflow-y",
    "overscroll-behavior",
    "padding",
    "padding-block",
    "padding-block-end",
    "padding-block-start",
    "padding-bottom",
    "padding-inline",
    "padding-inline-end",
    "padding-inline-start",
    "padding-left",
    "padding-right",
    "padding-top",
    "place-content",
    "place-items",
    "place-self",
    "pointer-events",
    "position",
    "quotes",
    "resize",
    "right",
    "rotate",
    "row-gap",
    "scale",
    "scroll-behavior",
    "scroll-margin",
    "scroll-margin-block",
    "scroll-margin-top",
    "scroll-padding",
    "scroll-padding-block",
    "scroll-padding-top",
    "scroll-snap-align",
    "scroll-snap-type",
    "scrollbar-color",
    "scrollbar-gutter",
    "scrollbar-width",
    "tab-size",
    "table-layout",
    "text-align",
    "text-align-last",
    "text-decoration",
    "text-decoration-color",
    "text-decoration-line",
    "text-decoration-skip-ink",
    "text-decoration-style",
    "text-decoration-thickness",
    "text-emphasis",
    "text-indent",
    "text-overflow",
    "text-rendering",
    "text-shadow",
    "text-size-adjust",
    "text-transform",
    "text-underline-offset",
    "text-underline-position",
    "text-wrap",
    "top",
    "touch-action",
    "transform",
    "transform-origin",
    "transform-style",
    "transition",
    "transition-behavior",
    "transition-delay",
    "transition-duration",
    "transition-property",
    "transition-timing-function",
    "translate",
    "unicode-bidi",
    "user-select",
    "vertical-align",
    "visibility",
    "white-space",
    "widows",
    "width",
    "will-change",
    "word-break",
    "word-spacing",
    "writing-mode",
    "z-index",
    "-moz-osx-font-smoothing",
    "-webkit-font-smoothing",
    "-webkit-tap-highlight-color",
    "-webkit-text-size-adjust",
];

/// Properties on which `!important` is refused, and why: Corlith's reduced-motion rule and its
/// focus outline (both `!important`) must win over any theme.
const PROTECTED_PROPERTIES: &[(&str, &str)] = &[
    // `all` resets the outline and every animation and transition longhand (thirteenth
    // review D8).
    (
        "all",
        "keyboard focus must stay visible and reduced motion must win",
    ),
    ("animation", "reduced motion must win"),
    ("scroll-behavior", "reduced motion must win"),
    ("transition", "reduced motion must win"),
    ("outline", "keyboard focus must stay visible"),
];

/// Properties a rule about keyboard focus (`:focus`, `:focus-visible`, `:focus-within`) may
/// not set: each could hide, clip, fade, hold back or move away Corlith's focus ring and the
/// element it rings — which the `corlith-protect` layer and the focus indicator drawn outside
/// the theme's scope guarantee anyway (fourteenth review E2, fifteenth review F3: defence in
/// depth). Each name also refuses its longhands (`transition-delay`, `mask-image`,
/// `margin-left`, `inset-block`).
const FOCUS_HIDING: &[&str] = &[
    "bottom",
    "clip",
    "clip-path",
    "contain",
    "display",
    "filter",
    "inset",
    "left",
    "margin",
    "mask",
    "opacity",
    "overflow",
    "position",
    "right",
    "rotate",
    "scale",
    "top",
    "transform",
    "transition",
    "translate",
    "visibility",
    "z-index",
];

/// Functions a value may use (lower case); `url()` is handled on its own.
pub const FUNCTIONS: &[&str] = &[
    "abs",
    "blur",
    "brightness",
    "calc",
    "circle",
    "clamp",
    "color",
    "color-mix",
    "conic-gradient",
    "contrast",
    "counter",
    "counters",
    "cubic-bezier",
    "drop-shadow",
    "ellipse",
    "fit-content",
    "grayscale",
    "hsl",
    "hsla",
    "hue-rotate",
    "hwb",
    "inset",
    "invert",
    "lab",
    "lch",
    "light-dark",
    "linear-gradient",
    "matrix",
    "matrix3d",
    "max",
    "min",
    "minmax",
    "mod",
    "oklab",
    "oklch",
    "opacity",
    "perspective",
    "polygon",
    "radial-gradient",
    "rem",
    "repeat",
    "repeating-conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "rgb",
    "rgba",
    "rotate",
    "rotate3d",
    "rotatex",
    "rotatey",
    "rotatez",
    "round",
    "saturate",
    "scale",
    "scale3d",
    "scalex",
    "scaley",
    "sepia",
    "sign",
    "skew",
    "skewx",
    "skewy",
    "steps",
    "translate",
    "translate3d",
    "translatex",
    "translatey",
    "translatez",
    "var",
];

/// Properties a design's sheet may declare: those the Page Designer's table writes
/// (`corlith-design`, whose tests hold the two to each other). Two are not for themes.
pub const DESIGN_PROPERTIES: &[&str] = &[
    "-webkit-text-stroke",
    "align-content",
    "align-items",
    "align-self",
    "aspect-ratio",
    "backdrop-filter",
    "background",
    "background-clip",
    "border-block-width",
    "border-color",
    "border-end-end-radius",
    "border-end-start-radius",
    "border-inline-width",
    "border-radius",
    "border-start-end-radius",
    "border-start-start-radius",
    "border-style",
    "border-width",
    "box-shadow",
    "clip-path",
    "color",
    "column-count",
    "display",
    "filter",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "gap",
    "grid-auto-flow",
    "grid-column",
    "grid-row",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "inset",
    "inset-block",
    "inset-inline",
    "justify-content",
    "justify-items",
    "justify-self",
    "letter-spacing",
    "line-height",
    "list-style-type",
    "margin",
    "margin-block",
    "margin-inline",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "mix-blend-mode",
    "object-fit",
    "object-position",
    "opacity",
    "order",
    "overflow",
    "padding",
    "padding-block",
    "padding-inline",
    "position",
    "text-align",
    "text-decoration-line",
    "text-shadow",
    "text-transform",
    "text-wrap",
    "transform",
    "transform-origin",
    "transition-delay",
    "transition-duration",
    "transition-property",
    "transition-timing-function",
    "width",
    "word-spacing",
    "writing-mode",
    "z-index",
];

/// Functions a design's sheet may use. `url()` is in neither list, and loads nothing here.
pub const DESIGN_FUNCTIONS: &[&str] = &[
    "blur",
    "brightness",
    "circle",
    "clamp",
    "color-mix",
    "contrast",
    "ellipse",
    "grayscale",
    "hue-rotate",
    "invert",
    "linear-gradient",
    "min",
    "minmax",
    "perspective",
    "polygon",
    "radial-gradient",
    "repeat",
    "rotate",
    "rotatex",
    "rotatey",
    "saturate",
    "scale",
    "sepia",
    "skew",
    "translate",
    "var",
];

/// Highest `z-index` of a design's sheet: Corlith's own layers (skip link, consent, dialogs)
/// are above it.
pub const DESIGN_MAX_STACK: u32 = 50;

/// Most rules in a design's sheet. The shortest rule the compiler writes is 22 bytes, so a
/// sheet of [`MAX_STYLESHEET_BYTES`] never has as many.
const DESIGN_MAX_RULES: usize = 16_384;

/// What may follow the class in a selector of a design's sheet.
const DESIGN_STATES: &[&str] = &[
    "",
    ":hover",
    ":focus-visible",
    ":active",
    "[aria-selected=\"true\"]",
    "[aria-current=\"page\"]",
    "[aria-expanded=\"true\"]",
    "[aria-pressed=\"true\"]",
];

/// Units a dimension may carry (lower case).
pub const UNITS: &[&str] = &[
    "ch", "cm", "cqb", "cqh", "cqi", "cqmax", "cqmin", "cqw", "deg", "dpcm", "dpi", "dppx", "dvh",
    "dvw", "em", "ex", "fr", "grad", "hz", "in", "khz", "lh", "lvh", "lvw", "mm", "ms", "pc", "pt",
    "px", "q", "rad", "rem", "rlh", "s", "svh", "svw", "turn", "vb", "vh", "vi", "vmax", "vmin",
    "vw", "x",
];

/// Pseudo-classes a selector may use (lower case).
pub const PSEUDO_CLASSES: &[&str] = &[
    "active",
    "any-link",
    "checked",
    "default",
    "defined",
    "disabled",
    "empty",
    "enabled",
    "first-child",
    "first-of-type",
    "focus",
    "focus-visible",
    "focus-within",
    "hover",
    "indeterminate",
    "invalid",
    "last-child",
    "last-of-type",
    "link",
    "only-child",
    "only-of-type",
    "optional",
    "placeholder-shown",
    "read-only",
    "read-write",
    "required",
    "target",
    "valid",
    "visited",
];

/// Functional pseudo-classes whose argument is a selector list.
const SELECTOR_FUNCTIONS: &[&str] = &["has", "is", "not", "where"];
/// Functional pseudo-classes whose argument is an `An+B` expression.
const NTH_FUNCTIONS: &[&str] = &[
    "nth-child",
    "nth-last-child",
    "nth-last-of-type",
    "nth-of-type",
];

/// Pseudo-elements a selector may end with (lower case).
pub const PSEUDO_ELEMENTS: &[&str] = &[
    "after",
    "before",
    "first-letter",
    "first-line",
    "marker",
    "placeholder",
    "selection",
];

/// Attributes a selector may test: presentational state only (never form values, names,
/// types or addresses).
pub const ATTRIBUTES: &[&str] = &[
    "aria-busy",
    "aria-current",
    "aria-disabled",
    "aria-expanded",
    "aria-hidden",
    "aria-invalid",
    "aria-pressed",
    "aria-selected",
    "data-arrangement",
    "data-kind",
    "data-piece",
    "data-zone",
    "dir",
    "disabled",
    "hidden",
    "lang",
    "open",
    "role",
];

/// Element names that mean the theme's root when they start a selector.
const ROOT_NAMES: &[&str] = &["body", "html"];

/// One reason a stylesheet was refused, with the line it was found on (1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: u32,
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Rewrites a `url()` of the stylesheet: `Ok(address)` of the package file it names, or
/// `Err(reason)`.
pub type UrlResolver<'a> = dyn Fn(&str) -> Result<String, String> + 'a;

// ---------------------------------------------------------------------------------------
// Tokens (CSS Syntax Level 3, section 4)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ws,
    Ident(String),
    Function(String),
    AtKeyword(String),
    Hash { value: String, id: bool },
    Str(String),
    Url(String),
    Delim(char),
    Number(String),
    Percentage(String),
    Dimension(String, String),
    Colon,
    Semicolon,
    Comma,
    Open(char),
    Close(char),
}

#[derive(Debug, Clone, PartialEq)]
struct Token {
    tok: Tok,
    line: u32,
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
    line: u32,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

fn valid_escape(first: Option<char>, second: Option<char>) -> bool {
    first == Some('\\') && second.is_some_and(|c| c != '\n')
}

fn starts_ident(a: Option<char>, b: Option<char>, c: Option<char>) -> bool {
    match a {
        Some('-') => b.is_some_and(|b| is_name_start(b) || b == '-') || valid_escape(b, c),
        Some(a) if is_name_start(a) => true,
        Some('\\') => valid_escape(a, b),
        _ => false,
    }
}

fn starts_number(a: Option<char>, b: Option<char>, c: Option<char>) -> bool {
    match a {
        Some('+' | '-') => {
            b.is_some_and(|b| b.is_ascii_digit())
                || (b == Some('.') && c.is_some_and(|c| c.is_ascii_digit()))
        }
        Some('.') => b.is_some_and(|b| b.is_ascii_digit()),
        Some(a) => a.is_ascii_digit(),
        None => false,
    }
}

impl Lexer {
    fn new(text: &str) -> Self {
        // Preprocessing: newlines normalised (CR LF, CR and form feed are newlines).
        let mut chars = Vec::with_capacity(text.len());
        let mut iter = text.chars().peekable();
        while let Some(c) = iter.next() {
            match c {
                '\r' => {
                    if iter.peek() == Some(&'\n') {
                        iter.next();
                    }
                    chars.push('\n');
                }
                '\x0c' => chars.push('\n'),
                c => chars.push(c),
            }
        }
        Self {
            chars,
            at: 0,
            line: 1,
        }
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.at + offset).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.chars.get(self.at).copied();
        if let Some(c) = c {
            self.at += 1;
            if c == '\n' {
                self.line += 1;
            }
        }
        c
    }

    fn problem(&self, message: impl Into<String>) -> Problem {
        Problem {
            line: self.line,
            message: message.into(),
        }
    }

    fn tokens(mut self) -> Result<Vec<Token>, Problem> {
        let mut out: Vec<Token> = Vec::new();
        while self.peek(0).is_some() {
            if out.len() >= MAX_TOKENS {
                return Err(self.problem("the stylesheet has too many tokens"));
            }
            let line = self.line;
            let tok = self.token()?;
            // Comments become whitespace (see `token`), and whitespace collapses.
            if tok == Tok::Ws && out.last().is_some_and(|last| last.tok == Tok::Ws) {
                continue;
            }
            out.push(Token { tok, line });
        }
        Ok(out)
    }

    fn token(&mut self) -> Result<Tok, Problem> {
        let Some(c) = self.next() else {
            return Ok(Tok::Ws);
        };
        Ok(match c {
            '/' if self.peek(0) == Some('*') => {
                self.next();
                loop {
                    match self.next() {
                        Some('*') if self.peek(0) == Some('/') => {
                            self.next();
                            break;
                        }
                        Some(_) => {}
                        None => return Err(self.problem("a comment is not closed")),
                    }
                }
                // Treated as whitespace: tokens on both sides stay apart when written out.
                Tok::Ws
            }
            ' ' | '\t' | '\n' => {
                while matches!(self.peek(0), Some(' ' | '\t' | '\n')) {
                    self.next();
                }
                Tok::Ws
            }
            '"' | '\'' => Tok::Str(self.string(c)?),
            '#' => {
                if self.peek(0).is_some_and(is_name) || valid_escape(self.peek(0), self.peek(1)) {
                    let id = starts_ident(self.peek(0), self.peek(1), self.peek(2));
                    Tok::Hash {
                        value: self.name()?,
                        id,
                    }
                } else {
                    Tok::Delim('#')
                }
            }
            '(' | '[' | '{' => Tok::Open(c),
            ')' | ']' | '}' => Tok::Close(c),
            ',' => Tok::Comma,
            ':' => Tok::Colon,
            ';' => Tok::Semicolon,
            '+' | '.' => {
                if starts_number(Some(c), self.peek(0), self.peek(1)) {
                    self.at -= 1;
                    self.numeric()?
                } else {
                    Tok::Delim(c)
                }
            }
            '-' => {
                if starts_number(Some(c), self.peek(0), self.peek(1)) {
                    self.at -= 1;
                    self.numeric()?
                } else if self.peek(0) == Some('-') && self.peek(1) == Some('>') {
                    return Err(self.problem("HTML comment markers (`-->`) are not allowed"));
                } else if starts_ident(Some(c), self.peek(0), self.peek(1)) {
                    self.at -= 1;
                    self.ident_like()?
                } else {
                    Tok::Delim(c)
                }
            }
            '<' => {
                if self.peek(0) == Some('!')
                    && self.peek(1) == Some('-')
                    && self.peek(2) == Some('-')
                {
                    return Err(self.problem("HTML comment markers (`<!--`) are not allowed"));
                }
                Tok::Delim(c)
            }
            '@' => {
                if starts_ident(self.peek(0), self.peek(1), self.peek(2)) {
                    Tok::AtKeyword(self.name()?)
                } else {
                    Tok::Delim('@')
                }
            }
            '\\' => {
                if valid_escape(Some(c), self.peek(0)) {
                    self.at -= 1;
                    self.ident_like()?
                } else {
                    return Err(self.problem("a backslash that escapes nothing"));
                }
            }
            '\0' => return Err(self.problem("NUL characters are not allowed")),
            c if c.is_ascii_digit() => {
                self.at -= 1;
                self.numeric()?
            }
            c if is_name_start(c) => {
                self.at -= 1;
                self.ident_like()?
            }
            c => Tok::Delim(c),
        })
    }

    /// After a backslash that is a valid escape.
    fn escape(&mut self) -> char {
        let Some(c) = self.next() else {
            return '\u{fffd}';
        };
        if !c.is_ascii_hexdigit() {
            return c;
        }
        let mut hex = String::from(c);
        while hex.len() < 6 && self.peek(0).is_some_and(|c| c.is_ascii_hexdigit()) {
            if let Some(c) = self.next() {
                hex.push(c);
            }
        }
        if matches!(self.peek(0), Some(' ' | '\t' | '\n')) {
            self.next();
        }
        u32::from_str_radix(&hex, 16)
            .ok()
            .filter(|&code| code != 0)
            .and_then(char::from_u32)
            .unwrap_or('\u{fffd}')
    }

    fn name(&mut self) -> Result<String, Problem> {
        let mut name = String::new();
        loop {
            match self.peek(0) {
                Some(c) if is_name(c) => {
                    self.next();
                    name.push(c);
                }
                Some('\\') if valid_escape(self.peek(0), self.peek(1)) => {
                    self.next();
                    name.push(self.escape());
                }
                _ => break,
            }
            if name.len() > MAX_IDENT {
                return Err(self.problem("a name is too long"));
            }
        }
        Ok(name)
    }

    fn numeric(&mut self) -> Result<Tok, Problem> {
        let mut repr = String::new();
        if matches!(self.peek(0), Some('+' | '-'))
            && let Some(c) = self.next()
        {
            repr.push(c);
        }
        let digits = |lexer: &mut Self, repr: &mut String| {
            while lexer.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                if let Some(c) = lexer.next() {
                    repr.push(c);
                }
            }
        };
        digits(self, &mut repr);
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            self.next();
            repr.push('.');
            digits(self, &mut repr);
        }
        if matches!(self.peek(0), Some('e' | 'E'))
            && (self.peek(1).is_some_and(|c| c.is_ascii_digit())
                || (matches!(self.peek(1), Some('+' | '-'))
                    && self.peek(2).is_some_and(|c| c.is_ascii_digit())))
        {
            if let Some(c) = self.next() {
                repr.push(c);
            }
            if matches!(self.peek(0), Some('+' | '-'))
                && let Some(c) = self.next()
            {
                repr.push(c);
            }
            digits(self, &mut repr);
        }
        if repr.len() > MAX_IDENT {
            return Err(self.problem("a number is too long"));
        }
        if starts_ident(self.peek(0), self.peek(1), self.peek(2)) {
            let unit = self.name()?;
            Ok(Tok::Dimension(repr, unit))
        } else if self.peek(0) == Some('%') {
            self.next();
            Ok(Tok::Percentage(repr))
        } else {
            Ok(Tok::Number(repr))
        }
    }

    fn ident_like(&mut self) -> Result<Tok, Problem> {
        let name = self.name()?;
        if self.peek(0) != Some('(') {
            return Ok(Tok::Ident(name));
        }
        self.next();
        if !name.eq_ignore_ascii_case("url") {
            return Ok(Tok::Function(name));
        }
        // `url(` followed (after whitespace) by a quote is a function taking a string.
        let mut ahead = 0;
        while matches!(self.peek(ahead), Some(' ' | '\t' | '\n')) {
            ahead += 1;
        }
        if matches!(self.peek(ahead), Some('"' | '\'')) {
            return Ok(Tok::Function(name));
        }
        self.url()
    }

    fn url(&mut self) -> Result<Tok, Problem> {
        while matches!(self.peek(0), Some(' ' | '\t' | '\n')) {
            self.next();
        }
        let mut value = String::new();
        loop {
            match self.next() {
                Some(')') => return Ok(Tok::Url(value)),
                None => return Err(self.problem("a url( is not closed")),
                Some(' ' | '\t' | '\n') => {
                    while matches!(self.peek(0), Some(' ' | '\t' | '\n')) {
                        self.next();
                    }
                    return match self.next() {
                        Some(')') => Ok(Tok::Url(value)),
                        _ => Err(self.problem("a malformed url(")),
                    };
                }
                Some('"' | '\'' | '(') => return Err(self.problem("a malformed url(")),
                Some('\\') => {
                    if valid_escape(Some('\\'), self.peek(0)) {
                        value.push(self.escape());
                    } else {
                        return Err(self.problem("a malformed url("));
                    }
                }
                Some(c) if c.is_control() => return Err(self.problem("a malformed url(")),
                Some(c) => value.push(c),
            }
            if value.len() > MAX_STRING {
                return Err(self.problem("a url( is too long"));
            }
        }
    }

    fn string(&mut self, quote: char) -> Result<String, Problem> {
        let mut value = String::new();
        loop {
            match self.next() {
                Some(c) if c == quote => return Ok(value),
                None => return Err(self.problem("a string is not closed")),
                Some('\n') => return Err(self.problem("a string runs over a line end")),
                Some('\\') => match self.peek(0) {
                    None => {}
                    Some('\n') => {
                        self.next();
                    }
                    Some(_) => value.push(self.escape()),
                },
                Some(c) => value.push(c),
            }
            if value.len() > MAX_STRING {
                return Err(self.problem("a string is too long"));
            }
        }
    }
}

/// The tokens of `text` (comments become whitespace; whitespace runs collapse).
fn tokenize(text: &str) -> Result<Vec<Token>, Problem> {
    Lexer::new(text).tokens()
}

// ---------------------------------------------------------------------------------------
// Component values: tokens with brackets and functions nested
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Cv {
    Tok(Tok, u32),
    /// `(`, `[` or `{` and its contents.
    Block(char, Vec<Cv>, u32),
    /// A function (lower-cased name) and its arguments.
    Func(String, Vec<Cv>, u32),
}

impl Cv {
    fn line(&self) -> u32 {
        match self {
            Self::Tok(_, line) | Self::Block(_, _, line) | Self::Func(_, _, line) => *line,
        }
    }

    fn is_ws(&self) -> bool {
        matches!(self, Self::Tok(Tok::Ws, _))
    }
}

fn closer(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

fn nest(tokens: Vec<Token>) -> Result<Vec<Cv>, Problem> {
    // A stack of open containers: (kind, contents, line).
    enum Open {
        Block(char),
        Func(String),
    }
    let mut stack: Vec<(Open, Vec<Cv>, u32)> = Vec::new();
    let mut top: Vec<Cv> = Vec::new();
    for Token { tok, line } in tokens {
        match tok {
            Tok::Open(c) => {
                if stack.len() >= MAX_NESTING {
                    return Err(Problem {
                        line,
                        message: "brackets are nested too deeply".to_owned(),
                    });
                }
                stack.push((Open::Block(c), Vec::new(), line));
            }
            Tok::Function(name) => {
                if stack.len() >= MAX_NESTING {
                    return Err(Problem {
                        line,
                        message: "functions are nested too deeply".to_owned(),
                    });
                }
                stack.push((Open::Func(name.to_ascii_lowercase()), Vec::new(), line));
            }
            Tok::Close(c) => {
                let Some((open, contents, at)) = stack.pop() else {
                    return Err(Problem {
                        line,
                        message: format!("`{c}` closes nothing"),
                    });
                };
                let value = match open {
                    Open::Block(kind) if closer(kind) == c => Cv::Block(kind, contents, at),
                    Open::Func(name) if c == ')' => Cv::Func(name, contents, at),
                    _ => {
                        return Err(Problem {
                            line,
                            message: format!("`{c}` does not match the bracket it closes"),
                        });
                    }
                };
                match stack.last_mut() {
                    Some((_, parent, _)) => parent.push(value),
                    None => top.push(value),
                }
            }
            tok => {
                let value = Cv::Tok(tok, line);
                match stack.last_mut() {
                    Some((_, parent, _)) => parent.push(value),
                    None => top.push(value),
                }
            }
        }
    }
    if let Some((_, _, line)) = stack.last() {
        return Err(Problem {
            line: *line,
            message: "a bracket or function is not closed".to_owned(),
        });
    }
    Ok(top)
}

// ---------------------------------------------------------------------------------------
// Checks and output
// ---------------------------------------------------------------------------------------

/// A plain identifier: `-`? `-`? then a letter or `_`, then letters, digits, `_` or `-`.
/// Anything else (escaped punctuation, spaces, non-ASCII) is refused rather than escaped.
fn plain_ident(name: &str) -> bool {
    let rest = name
        .strip_prefix("--")
        .or_else(|| name.strip_prefix('-'))
        .unwrap_or(name);
    let mut chars = rest.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && name.len() <= MAX_IDENT
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' | '<' | '>' | '&' => {
                let _ = write!(out, "\\{:x} ", u32::from(c));
            }
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\{:x} ", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_hex_colour(value: &str) -> bool {
    matches!(value.len(), 3 | 4 | 6 | 8) && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// Whose sheet is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Author {
    /// A person: a theme's stylesheet.
    Theme,
    /// The Page Designer's compiler ([`check_design`]).
    Design,
}

struct Filter<'a> {
    author: Author,
    resolve: &'a UrlResolver<'a>,
    problems: Vec<Problem>,
    rules: usize,
}

impl Filter<'_> {
    fn refuse(&mut self, line: u32, message: impl Into<String>) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(Problem {
                line,
                message: message.into(),
            });
        }
    }

    fn max_rules(&self) -> usize {
        match self.author {
            Author::Theme => MAX_RULES,
            Author::Design => DESIGN_MAX_RULES,
        }
    }

    /// The properties and functions allowed.
    fn allowed(&self) -> (&'static [&'static str], &'static [&'static str]) {
        match self.author {
            Author::Theme => (PROPERTIES, FUNCTIONS),
            Author::Design => (DESIGN_PROPERTIES, DESIGN_FUNCTIONS),
        }
    }

    // ---- values ----

    /// Write the value `cvs` out, checking every part; `None` when something was refused.
    fn value(&mut self, cvs: &[Cv], depth: usize) -> Option<String> {
        let mut out = String::new();
        let mut ok = true;
        let mut pending_ws = false;
        for cv in cvs {
            if cv.is_ws() {
                pending_ws = !out.is_empty();
                continue;
            }
            let Some(text) = self.value_part(cv, depth) else {
                ok = false;
                continue;
            };
            if pending_ws {
                out.push(' ');
                pending_ws = false;
            }
            out.push_str(&text);
        }
        ok.then_some(out)
    }

    fn value_part(&mut self, cv: &Cv, depth: usize) -> Option<String> {
        let line = cv.line();
        match cv {
            Cv::Tok(tok, _) => match tok {
                Tok::Ident(name) => {
                    if plain_ident(name) {
                        Some(name.clone())
                    } else {
                        self.refuse(line, format!("`{name}` is not a plain name"));
                        None
                    }
                }
                Tok::Number(repr) => Some(repr.clone()),
                Tok::Percentage(repr) => Some(format!("{repr}%")),
                Tok::Dimension(repr, unit) => {
                    let lower = unit.to_ascii_lowercase();
                    if UNITS.contains(&lower.as_str()) {
                        Some(format!("{repr}{lower}"))
                    } else {
                        self.refuse(line, format!("the unit `{unit}` is not allowed"));
                        None
                    }
                }
                Tok::Hash { value, .. } => {
                    if is_hex_colour(value) {
                        Some(format!("#{}", value.to_ascii_lowercase()))
                    } else {
                        self.refuse(line, format!("`#{value}` is not a hex colour"));
                        None
                    }
                }
                Tok::Str(text) if self.author == Author::Theme => Some(quote(text)),
                Tok::Url(raw) => self.url(raw, line),
                Tok::Delim(c @ ('/' | '+' | '-' | '*')) => Some(c.to_string()),
                Tok::Comma => Some(",".to_owned()),
                Tok::Colon if depth > 0 => Some(":".to_owned()),
                other => {
                    self.refuse(
                        line,
                        format!("`{}` is not allowed in a value", describe(other)),
                    );
                    None
                }
            },
            Cv::Func(name, args, _) => {
                if name == "url" {
                    // `url("…")`: exactly one string.
                    let parts: Vec<&Cv> = args.iter().filter(|cv| !cv.is_ws()).collect();
                    return match parts.as_slice() {
                        [Cv::Tok(Tok::Str(raw), _)] => self.url(raw, line),
                        _ => {
                            self.refuse(line, "url() takes one address");
                            None
                        }
                    };
                }
                if !self.allowed().1.contains(&name.as_str()) {
                    self.refuse(line, format!("the function `{name}()` is not allowed"));
                    return None;
                }
                let inner = self.value(args, depth + 1)?;
                Some(format!("{name}({inner})"))
            }
            Cv::Block('(', inner, _) if depth > 0 => {
                let inner = self.value(inner, depth + 1)?;
                Some(format!("({inner})"))
            }
            Cv::Block('[', inner, _) => {
                // Grid line names: plain names only.
                let mut names = Vec::new();
                for cv in inner.iter().filter(|cv| !cv.is_ws()) {
                    match cv {
                        Cv::Tok(Tok::Ident(name), _) if plain_ident(name) => {
                            names.push(name.clone());
                        }
                        _ => {
                            self.refuse(line, "grid line names are plain names");
                            return None;
                        }
                    }
                }
                Some(format!("[{}]", names.join(" ")))
            }
            Cv::Block(c, _, _) => {
                self.refuse(line, format!("`{c}` is not allowed in a value"));
                None
            }
        }
    }

    fn url(&mut self, raw: &str, line: u32) -> Option<String> {
        match (self.resolve)(raw) {
            Ok(address) => Some(format!("url({})", quote(&address))),
            Err(reason) => {
                self.refuse(line, format!("url(`{raw}`): {reason}"));
                None
            }
        }
    }

    // ---- declarations ----

    /// The declarations of a block; `focus`: the block is a rule about keyboard focus
    /// ([`FOCUS_HIDING`]).
    fn declarations(&mut self, cvs: &[Cv], keyframe: bool, focus: bool) -> Option<String> {
        let mut out = Vec::new();
        let mut ok = true;
        for declaration in cvs.split(|cv| matches!(cv, Cv::Tok(Tok::Semicolon, _))) {
            let parts: Vec<&Cv> = declaration.iter().collect();
            let start = parts.iter().position(|cv| !cv.is_ws());
            let Some(start) = start else {
                continue;
            };
            match self.declaration(&declaration[start..], keyframe, focus) {
                Some(text) => out.push(text),
                None => ok = false,
            }
        }
        ok.then(|| out.join(";"))
    }

    fn declaration(&mut self, cvs: &[Cv], keyframe: bool, focus: bool) -> Option<String> {
        let line = cvs.first().map_or(0, Cv::line);
        let Some(Cv::Tok(Tok::Ident(name), _)) = cvs.first() else {
            match cvs.first() {
                Some(Cv::Block('{', _, _)) => {
                    self.refuse(
                        line,
                        "nested rules are not allowed; write each rule on its own",
                    );
                }
                Some(Cv::Tok(Tok::AtKeyword(at), _)) => {
                    self.refuse(line, format!("`@{at}` is not allowed inside a rule"));
                }
                _ => self.refuse(line, "a declaration must start with a property name"),
            }
            return None;
        };
        let rest: Vec<Cv> = cvs[1..]
            .iter()
            .skip_while(|cv| cv.is_ws())
            .cloned()
            .collect();
        if !matches!(rest.first(), Some(Cv::Tok(Tok::Colon, _))) {
            if rest.iter().any(|cv| matches!(cv, Cv::Block('{', _, _))) {
                self.refuse(
                    line,
                    "nested rules are not allowed; write each rule on its own",
                );
            } else {
                self.refuse(line, format!("`{name}` must be followed by `:`"));
            }
            return None;
        }
        let property = name.to_ascii_lowercase();
        let custom = name.starts_with("--");
        if custom && self.author == Author::Design {
            self.refuse(
                line,
                format!("`{name}`: a design declares no custom property"),
            );
            return None;
        }
        if custom {
            if !plain_ident(name) || name.len() < 3 {
                self.refuse(
                    line,
                    format!("`{name}` is not a plain custom property name"),
                );
                return None;
            }
            if property.starts_with("--corlith-") {
                self.refuse(
                    line,
                    format!("`{name}`: `--corlith-…` properties are the theme settings' and cannot be declared"),
                );
                return None;
            }
        } else if !self.allowed().0.contains(&property.as_str()) {
            self.refuse(line, format!("the property `{name}` is not allowed"));
            return None;
        }
        if focus
            && FOCUS_HIDING
                .iter()
                .any(|hiding| property == *hiding || property.starts_with(&format!("{hiding}-")))
        {
            self.refuse(
                line,
                format!(
                    "`{name}` is not allowed in a rule about keyboard focus: the focus ring must \
                     stay visible"
                ),
            );
            return None;
        }
        let mut value: Vec<Cv> = rest[1..].to_vec();
        while value.last().is_some_and(Cv::is_ws) {
            value.pop();
        }
        // `!important` at the end.
        let mut important = false;
        if let Some(Cv::Tok(Tok::Ident(word), _)) = value.last()
            && word.eq_ignore_ascii_case("important")
        {
            let before: Vec<&Cv> = value[..value.len() - 1]
                .iter()
                .rev()
                .skip_while(|cv| cv.is_ws())
                .collect();
            if matches!(before.first(), Some(Cv::Tok(Tok::Delim('!'), _))) {
                important = true;
                let bang = value
                    .iter()
                    .rposition(|cv| matches!(cv, Cv::Tok(Tok::Delim('!'), _)))
                    .unwrap_or(value.len());
                value.truncate(bang);
                while value.last().is_some_and(Cv::is_ws) {
                    value.pop();
                }
            }
        }
        if important {
            if self.author == Author::Design {
                self.refuse(line, "`!important` is not allowed in a design");
                return None;
            }
            if keyframe {
                self.refuse(line, "`!important` is not allowed in keyframes");
                return None;
            }
            if let Some((_, why)) = PROTECTED_PROPERTIES.iter().find(|(protected, _)| {
                property == *protected || property.starts_with(&format!("{protected}-"))
            }) {
                self.refuse(
                    line,
                    format!("`!important` on `{name}` is not allowed: {why}"),
                );
                return None;
            }
        }
        if value.iter().all(Cv::is_ws) {
            self.refuse(line, format!("`{name}` has no value"));
            return None;
        }
        let text = self.value(&value, 0)?;
        if self.author == Author::Design
            && property == "z-index"
            && !text
                .parse::<u32>()
                .is_ok_and(|stack| stack <= DESIGN_MAX_STACK)
        {
            self.refuse(line, format!("`z-index` is at most {DESIGN_MAX_STACK}"));
            return None;
        }
        let name = if custom { name.clone() } else { property };
        Some(if important {
            format!("{name}:{text}!important")
        } else {
            format!("{name}:{text}")
        })
    }

    // ---- selectors ----

    /// A selector list at the top of a style rule: each selector scoped to the theme root.
    /// In a design's sheet nothing is scoped: each is one class of the compiler's in one state.
    fn scoped_selectors(&mut self, cvs: &[Cv]) -> Option<String> {
        if self.author == Author::Design {
            let line = cvs.first().map_or(0, Cv::line);
            let selectors = self.selector_list(cvs, false, false)?;
            if !selectors.iter().all(|selector| design_selector(selector)) {
                self.refuse(line, "a design's rule is for one class of its own");
                return None;
            }
            return Some(selectors.join(","));
        }
        let selectors = self.selector_list(cvs, false, true)?;
        Some(selectors.join(","))
    }

    /// Check and write out a selector list. `relative`: selectors may start with a
    /// combinator (`:has()`); `scope`: put each inside the theme root.
    fn selector_list(&mut self, cvs: &[Cv], relative: bool, scope: bool) -> Option<Vec<String>> {
        let line = cvs.first().map_or(0, Cv::line);
        let mut out = Vec::new();
        let mut ok = true;
        let parts: Vec<&[Cv]> = cvs
            .split(|cv| matches!(cv, Cv::Tok(Tok::Comma, _)))
            .collect();
        if parts.len() > MAX_SELECTORS {
            self.refuse(line, "a rule has too many selectors");
            return None;
        }
        for part in parts {
            match self.complex(part, relative, scope) {
                Some(text) => out.push(text),
                None => ok = false,
            }
        }
        ok.then_some(out)
    }

    fn complex(&mut self, cvs: &[Cv], relative: bool, scope: bool) -> Option<String> {
        let line = cvs.first().map_or(0, Cv::line);
        let cvs: Vec<&Cv> = {
            let mut list: Vec<&Cv> = cvs.iter().collect();
            while list.first().is_some_and(|cv| cv.is_ws()) {
                list.remove(0);
            }
            while list.last().is_some_and(|cv| cv.is_ws()) {
                list.pop();
            }
            list
        };
        if cvs.is_empty() {
            self.refuse(line, "an empty selector");
            return None;
        }
        // Split into compounds and combinators.
        let mut pieces: Vec<String> = Vec::new();
        let mut compound: Vec<&Cv> = Vec::new();
        let mut combinator: Option<char> = None;
        let mut saw_ws = false;
        let mut ok = true;
        let mut first = true;
        let mut root_first = false;
        // A first compound of option classes (`.theme-…`) and the page's kind or arrangement
        // (`[data-kind=…]`, `[data-arrangement=…]`) qualifies the theme's root, which carries
        // them: `.theme-x .a` is `.corlith-themed.theme-x .a`.
        let mut root_classes = String::new();
        let flush = |filter: &mut Self,
                     compound: &mut Vec<&Cv>,
                     pieces: &mut Vec<String>,
                     combinator: &mut Option<char>,
                     saw_ws: &mut bool,
                     first: &mut bool,
                     root_first: &mut bool,
                     root_classes: &mut String,
                     ok: &mut bool| {
            if compound.is_empty() {
                return;
            }
            let at_start = *first;
            match filter.compound(compound, scope && at_start) {
                Some(Compound::Root) => {
                    *root_first = true;
                }
                Some(Compound::Plain(text))
                    if scope && at_start && combinator.is_none() && qualifies_root(&text) =>
                {
                    *root_first = true;
                    *root_classes = text;
                }
                Some(Compound::Plain(text)) => {
                    if !pieces.is_empty() || *root_first || combinator.is_some() {
                        match combinator.take() {
                            Some(c) => pieces.push(format!(" {c} ")),
                            None if !pieces.is_empty() || *root_first => {
                                pieces.push(" ".to_owned())
                            }
                            None => {}
                        }
                    }
                    pieces.push(text);
                }
                None => *ok = false,
            }
            *first = false;
            *saw_ws = false;
            compound.clear();
        };
        for cv in cvs {
            match cv {
                Cv::Tok(Tok::Ws, _) => {
                    if !compound.is_empty() {
                        flush(
                            self,
                            &mut compound,
                            &mut pieces,
                            &mut combinator,
                            &mut saw_ws,
                            &mut first,
                            &mut root_first,
                            &mut root_classes,
                            &mut ok,
                        );
                    }
                    saw_ws = true;
                }
                Cv::Tok(Tok::Delim(c @ ('>' | '+' | '~')), at) => {
                    flush(
                        self,
                        &mut compound,
                        &mut pieces,
                        &mut combinator,
                        &mut saw_ws,
                        &mut first,
                        &mut root_first,
                        &mut root_classes,
                        &mut ok,
                    );
                    if combinator.is_some() {
                        self.refuse(*at, "two combinators in a row");
                        ok = false;
                    }
                    if first && !relative {
                        self.refuse(*at, "a selector cannot start with a combinator");
                        ok = false;
                    }
                    // The themed root's siblings are outside the theme (thirteenth review D25):
                    // after the root, only descendants.
                    if root_first && pieces.is_empty() && matches!(c, '+' | '~') {
                        self.refuse(
                            *at,
                            format!("`{c}` after the page root reaches outside the theme"),
                        );
                        ok = false;
                    }
                    combinator = Some(*c);
                    first = false;
                }
                Cv::Tok(Tok::Delim('&'), at) => {
                    self.refuse(*at, "nesting (`&`) is not allowed");
                    ok = false;
                }
                cv => compound.push(cv),
            }
        }
        flush(
            self,
            &mut compound,
            &mut pieces,
            &mut combinator,
            &mut saw_ws,
            &mut first,
            &mut root_first,
            &mut root_classes,
            &mut ok,
        );
        if combinator.is_some() {
            self.refuse(line, "a selector cannot end with a combinator");
            ok = false;
        }
        if !ok {
            return None;
        }
        let body: String = pieces.concat();
        let body = body.trim().to_owned();
        if !scope {
            return Some(body);
        }
        Some(if root_first {
            if body.is_empty() {
                format!(".{SCOPE_CLASS}{root_classes}")
            } else {
                format!(".{SCOPE_CLASS}{root_classes} {body}")
            }
        } else {
            format!(".{SCOPE_CLASS} {body}")
        })
    }

    fn compound(&mut self, cvs: &[&Cv], may_be_root: bool) -> Option<Compound> {
        let line = cvs.first().map_or(0, |cv| cv.line());
        // `html`, `body`, `:root` alone, starting the selector: the theme's root.
        if let [only] = cvs {
            let root = match only {
                Cv::Tok(Tok::Ident(name), _) => {
                    ROOT_NAMES.contains(&name.to_ascii_lowercase().as_str())
                }
                _ => false,
            };
            if root {
                if may_be_root {
                    return Some(Compound::Root);
                }
                self.refuse(line, "`html` and `body` may only start a selector");
                return None;
            }
        }
        if let [Cv::Tok(Tok::Colon, _), Cv::Tok(Tok::Ident(name), _)] = cvs
            && name.eq_ignore_ascii_case("root")
        {
            if may_be_root {
                return Some(Compound::Root);
            }
            self.refuse(line, "`:root` may only start a selector");
            return None;
        }
        let mut out = String::new();
        let mut index = 0;
        let mut ok = true;
        let mut pseudo_element = false;
        while index < cvs.len() {
            let cv = cvs[index];
            let line = cv.line();
            if pseudo_element && !matches!(cv, Cv::Tok(Tok::Colon, _)) {
                self.refuse(
                    line,
                    "nothing may follow a pseudo-element except user-action states",
                );
                return None;
            }
            match cv {
                Cv::Tok(Tok::Ident(name), _) if index == 0 => {
                    let lower = name.to_ascii_lowercase();
                    if ROOT_NAMES.contains(&lower.as_str()) {
                        self.refuse(
                            line,
                            "`html` and `body` may only start a selector on their own",
                        );
                        ok = false;
                    } else if plain_ident(name) && !name.starts_with('-') {
                        out.push_str(&lower);
                    } else {
                        self.refuse(line, format!("`{name}` is not an element name"));
                        ok = false;
                    }
                }
                Cv::Tok(Tok::Delim('*'), _) if index == 0 => out.push('*'),
                Cv::Tok(Tok::Delim('.'), _) => {
                    index += 1;
                    match cvs.get(index) {
                        Some(Cv::Tok(Tok::Ident(name), _)) if plain_ident(name) => {
                            if name.starts_with("corlith-") || name.starts_with("--") {
                                self.refuse(
                                    line,
                                    format!(
                                        "`.{name}`: classes starting `corlith-` are Corlith's own"
                                    ),
                                );
                                ok = false;
                            } else {
                                let _ = write!(out, ".{name}");
                            }
                        }
                        _ => {
                            self.refuse(line, "`.` must be followed by a plain class name");
                            ok = false;
                        }
                    }
                }
                Cv::Tok(Tok::Hash { value, id }, _) => {
                    if *id && plain_ident(value) && !value.starts_with('-') {
                        let _ = write!(out, "#{value}");
                    } else {
                        self.refuse(line, format!("`#{value}` is not a plain id"));
                        ok = false;
                    }
                }
                Cv::Block('[', inner, _) => match self.attribute(inner, line) {
                    Some(text) => out.push_str(&text),
                    None => ok = false,
                },
                Cv::Tok(Tok::Colon, _) => {
                    index += 1;
                    let double = matches!(cvs.get(index), Some(Cv::Tok(Tok::Colon, _)));
                    if double {
                        index += 1;
                    }
                    match cvs.get(index) {
                        Some(Cv::Tok(Tok::Ident(name), _)) => {
                            let lower = name.to_ascii_lowercase();
                            let legacy_element = matches!(
                                lower.as_str(),
                                "before" | "after" | "first-line" | "first-letter"
                            );
                            if pseudo_element {
                                if !double
                                    && matches!(
                                        lower.as_str(),
                                        "hover" | "focus" | "focus-visible" | "active"
                                    )
                                {
                                    let _ = write!(out, ":{lower}");
                                } else {
                                    self.refuse(line, "nothing may follow a pseudo-element except user-action states");
                                    ok = false;
                                }
                            } else if (double || legacy_element)
                                && PSEUDO_ELEMENTS.contains(&lower.as_str())
                            {
                                let _ = write!(out, "::{lower}");
                                pseudo_element = true;
                            } else if !double && PSEUDO_CLASSES.contains(&lower.as_str()) {
                                let _ = write!(out, ":{lower}");
                            } else if !double && lower == "root" {
                                self.refuse(line, "`:root` may only start a selector on its own");
                                ok = false;
                            } else {
                                self.refuse(
                                    line,
                                    format!(
                                        "`{}{name}` is not allowed",
                                        if double { "::" } else { ":" }
                                    ),
                                );
                                ok = false;
                            }
                        }
                        Some(Cv::Func(name, args, _)) if !double && !pseudo_element => {
                            match self.pseudo_function(name, args, line) {
                                Some(text) => out.push_str(&text),
                                None => ok = false,
                            }
                        }
                        _ => {
                            self.refuse(line, "a malformed pseudo-class or pseudo-element");
                            ok = false;
                        }
                    }
                }
                other => {
                    self.refuse(
                        line,
                        match other {
                            Cv::Tok(Tok::Ident(name), _) => {
                                format!("the element name `{name}` must come first")
                            }
                            Cv::Tok(tok, _) => {
                                format!("`{}` is not allowed in a selector", describe(tok))
                            }
                            Cv::Func(name, _, _) => {
                                format!("`{name}()` is not allowed in a selector")
                            }
                            Cv::Block(c, _, _) => format!("`{c}` is not allowed in a selector"),
                        },
                    );
                    ok = false;
                }
            }
            index += 1;
        }
        ok.then_some(Compound::Plain(out))
    }

    fn attribute(&mut self, inner: &[Cv], line: u32) -> Option<String> {
        let parts: Vec<&Cv> = inner.iter().filter(|cv| !cv.is_ws()).collect();
        let Some(Cv::Tok(Tok::Ident(name), _)) = parts.first() else {
            self.refuse(line, "an attribute selector must name an attribute");
            return None;
        };
        let lower = name.to_ascii_lowercase();
        if !ATTRIBUTES.contains(&lower.as_str()) {
            self.refuse(
                line,
                format!("attribute selectors may not test `{name}` (only presentational state)"),
            );
            return None;
        }
        let rest = &parts[1..];
        if rest.is_empty() {
            return Some(format!("[{lower}]"));
        }
        let (operator, rest) = match rest {
            [Cv::Tok(Tok::Delim('='), _), rest @ ..] => ("=", rest),
            [
                Cv::Tok(Tok::Delim(c @ ('~' | '|' | '^' | '$' | '*')), _),
                Cv::Tok(Tok::Delim('='), _),
                rest @ ..,
            ] => (
                match c {
                    '~' => "~=",
                    '|' => "|=",
                    '^' => "^=",
                    '$' => "$=",
                    _ => "*=",
                },
                rest,
            ),
            _ => {
                self.refuse(line, "a malformed attribute selector");
                return None;
            }
        };
        let value = match rest.first() {
            Some(Cv::Tok(Tok::Ident(value), _)) if plain_ident(value) => quote(value),
            Some(Cv::Tok(Tok::Str(value), _)) => quote(value),
            _ => {
                self.refuse(
                    line,
                    "an attribute selector's value must be a name or a string",
                );
                return None;
            }
        };
        let flag = match &rest[1..] {
            [] => "",
            [Cv::Tok(Tok::Ident(flag), _)] if flag.eq_ignore_ascii_case("i") => " i",
            [Cv::Tok(Tok::Ident(flag), _)] if flag.eq_ignore_ascii_case("s") => " s",
            _ => {
                self.refuse(line, "a malformed attribute selector");
                return None;
            }
        };
        Some(format!("[{lower}{operator}{value}{flag}]"))
    }

    fn pseudo_function(&mut self, name: &str, args: &[Cv], line: u32) -> Option<String> {
        if SELECTOR_FUNCTIONS.contains(&name) {
            let list = self.selector_list(args, name == "has", false)?;
            return Some(format!(":{name}({})", list.join(",")));
        }
        if NTH_FUNCTIONS.contains(&name) {
            let mut out = String::new();
            for cv in args {
                match cv {
                    Cv::Tok(Tok::Ws, _) => out.push(' '),
                    Cv::Tok(Tok::Ident(word), _)
                        if word.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
                            && (word.eq_ignore_ascii_case("odd")
                                || word.eq_ignore_ascii_case("even")
                                || word.trim_start_matches('-').eq_ignore_ascii_case("n")
                                || word.eq_ignore_ascii_case("-n")) =>
                    {
                        out.push_str(&word.to_ascii_lowercase());
                    }
                    Cv::Tok(Tok::Ident(word), _)
                        if word.to_ascii_lowercase().starts_with("n-")
                            && word[2..].chars().all(|c| c.is_ascii_digit())
                            && word.len() > 2 =>
                    {
                        out.push_str(&word.to_ascii_lowercase());
                    }
                    Cv::Tok(Tok::Number(repr), _) => out.push_str(repr),
                    Cv::Tok(Tok::Dimension(repr, unit), _)
                        if unit.eq_ignore_ascii_case("n")
                            || (unit.to_ascii_lowercase().starts_with("n-")
                                && unit.len() > 2
                                && unit[2..].chars().all(|c| c.is_ascii_digit())) =>
                    {
                        let _ = write!(out, "{repr}{}", unit.to_ascii_lowercase());
                    }
                    Cv::Tok(Tok::Delim(c @ ('+' | '-')), _) => out.push(*c),
                    _ => {
                        self.refuse(line, format!(":{name}() takes an An+B expression"));
                        return None;
                    }
                }
            }
            return Some(format!(":{name}({})", out.trim()));
        }
        if name == "lang" || name == "dir" {
            let parts: Vec<&Cv> = args.iter().filter(|cv| !cv.is_ws()).collect();
            if let [Cv::Tok(Tok::Ident(value), _)] = parts.as_slice()
                && plain_ident(value)
            {
                return Some(format!(":{name}({value})"));
            }
            self.refuse(line, format!(":{name}() takes one name"));
            return None;
        }
        self.refuse(line, format!("`:{name}()` is not allowed"));
        None
    }

    // ---- rules ----

    /// The prelude of `@media` / `@supports`: names, numbers, dimensions, comparisons and
    /// parenthesised groups; no functions, strings or addresses.
    fn condition(&mut self, cvs: &[Cv], supports: bool) -> Option<String> {
        let mut out = String::new();
        let mut ok = true;
        for cv in cvs {
            let line = cv.line();
            match cv {
                Cv::Tok(Tok::Ws, _) => {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                Cv::Tok(Tok::Ident(name), _) if plain_ident(name) => out.push_str(name),
                Cv::Tok(Tok::Number(repr), _) => out.push_str(repr),
                Cv::Tok(Tok::Dimension(repr, unit), _)
                    if UNITS.contains(&unit.to_ascii_lowercase().as_str()) =>
                {
                    let _ = write!(out, "{repr}{}", unit.to_ascii_lowercase());
                }
                Cv::Tok(Tok::Percentage(repr), _) => {
                    let _ = write!(out, "{repr}%");
                }
                Cv::Tok(Tok::Hash { value, .. }, _) if supports && is_hex_colour(value) => {
                    let _ = write!(out, "#{value}");
                }
                Cv::Tok(Tok::Colon, _) => out.push(':'),
                Cv::Tok(Tok::Comma, _) => out.push(','),
                Cv::Tok(Tok::Delim(c @ ('<' | '>' | '=' | '/')), _) => out.push(*c),
                Cv::Block('(', inner, _) => match self.condition(inner, supports) {
                    Some(inner) => {
                        let _ = write!(out, "({})", inner.trim());
                    }
                    None => ok = false,
                },
                Cv::Func(name, args, _) if supports && FUNCTIONS.contains(&name.as_str()) => {
                    match self.value(args, 1) {
                        Some(inner) => {
                            let _ = write!(out, "{name}({inner})");
                        }
                        None => ok = false,
                    }
                }
                other => {
                    self.refuse(
                        line,
                        match other {
                            Cv::Tok(tok, _) => {
                                format!("`{}` is not allowed in a condition", describe(tok))
                            }
                            Cv::Func(name, _, _) => {
                                format!("`{name}()` is not allowed in a condition")
                            }
                            Cv::Block(c, _, _) => format!("`{c}` is not allowed in a condition"),
                        },
                    );
                    ok = false;
                }
            }
        }
        ok.then(|| out.trim().to_owned())
    }

    fn keyframes(&mut self, prelude: &[Cv], block: &[Cv], line: u32) -> Option<String> {
        let names: Vec<&Cv> = prelude.iter().filter(|cv| !cv.is_ws()).collect();
        let name = match names.as_slice() {
            [Cv::Tok(Tok::Ident(name), _)] if plain_ident(name) && name.starts_with("theme-") => {
                name.clone()
            }
            _ => {
                self.refuse(
                    line,
                    "keyframe names are plain names starting with `theme-`",
                );
                return None;
            }
        };
        let mut out = String::new();
        let mut ok = true;
        let mut selector: Vec<&Cv> = Vec::new();
        for cv in block {
            match cv {
                Cv::Block('{', declarations, at) => {
                    let mut stops = Vec::new();
                    for stop in selector.split(|cv| matches!(cv, Cv::Tok(Tok::Comma, _))) {
                        let stop: Vec<&&Cv> = stop.iter().filter(|cv| !cv.is_ws()).collect();
                        match stop.as_slice() {
                            [Cv::Tok(Tok::Ident(word), _)]
                                if word.eq_ignore_ascii_case("from")
                                    || word.eq_ignore_ascii_case("to") =>
                            {
                                stops.push(word.to_ascii_lowercase());
                            }
                            [Cv::Tok(Tok::Percentage(repr), _)] => stops.push(format!("{repr}%")),
                            _ => {
                                self.refuse(
                                    *at,
                                    "keyframe selectors are `from`, `to` or percentages",
                                );
                                ok = false;
                            }
                        }
                    }
                    match self.declarations(declarations, true, false) {
                        Some(body) => {
                            let _ = write!(out, "{}{{{body}}}", stops.join(","));
                        }
                        None => ok = false,
                    }
                    selector.clear();
                }
                cv => selector.push(cv),
            }
        }
        if selector.iter().any(|cv| !cv.is_ws()) {
            self.refuse(line, "a keyframe selector without a block");
            ok = false;
        }
        ok.then(|| format!("@keyframes {name}{{{out}}}"))
    }

    fn rules(&mut self, cvs: &[Cv], at_depth: usize) -> String {
        let mut out = String::new();
        let mut prelude: Vec<Cv> = Vec::new();
        for cv in cvs {
            match cv {
                Cv::Tok(Tok::Semicolon, line) => {
                    // A statement at-rule (`@import x;`) or stray text.
                    let first = prelude.iter().find(|cv| !cv.is_ws()).cloned();
                    match first {
                        Some(Cv::Tok(Tok::AtKeyword(at), _)) => {
                            let lower = at.to_ascii_lowercase();
                            if lower != "charset" {
                                self.refuse(
                                    *line,
                                    if lower == "import" {
                                        "`@import` is not allowed: list every stylesheet in the manifest".to_owned()
                                    } else {
                                        format!("`@{at}` is not allowed")
                                    },
                                );
                            }
                        }
                        Some(other) => {
                            self.refuse(other.line(), "a declaration outside any rule");
                        }
                        None => {}
                    }
                    prelude.clear();
                }
                Cv::Block('{', block, line) => {
                    self.rules += 1;
                    if self.rules > self.max_rules() {
                        self.refuse(*line, "the stylesheet has too many rules");
                        return out;
                    }
                    let start = prelude.iter().position(|cv| !cv.is_ws());
                    let head: Vec<Cv> =
                        start.map_or_else(Vec::new, |start| prelude[start..].to_vec());
                    if let Some(Cv::Tok(Tok::AtKeyword(at), at_line)) = head.first() {
                        let lower = at.to_ascii_lowercase();
                        let rest = &head[1..];
                        match lower.as_str() {
                            _ if self.author == Author::Design
                                && (lower != "media" || at_depth > 0) =>
                            {
                                self.refuse(*at_line, format!("`@{at}` is not allowed here"));
                            }
                            "media" | "supports" => {
                                if at_depth >= MAX_AT_NESTING {
                                    self.refuse(*at_line, "`@media` and `@supports` are nested too deeply");
                                } else if let Some(condition) = self.condition(rest, lower == "supports") {
                                    if condition.is_empty() {
                                        self.refuse(*at_line, format!("`@{lower}` needs a condition"));
                                    } else if self.author == Author::Design
                                        && !design_condition(&condition)
                                    {
                                        self.refuse(*at_line, "a design's rules differ by width alone");
                                    } else {
                                        let inner = self.rules(block, at_depth + 1);
                                        let _ = write!(out, "@{lower} {condition}{{{inner}}}");
                                    }
                                }
                            }
                            "keyframes" => {
                                if let Some(text) = self.keyframes(rest, block, *at_line) {
                                    out.push_str(&text);
                                }
                            }
                            "font-face" => self.refuse(
                                *at_line,
                                "`@font-face` is not allowed: declare fonts in the manifest's `[[theme.fonts]]`",
                            ),
                            "import" => self.refuse(
                                *at_line,
                                "`@import` is not allowed: list every stylesheet in the manifest",
                            ),
                            _ => self.refuse(*at_line, format!("`@{at}` is not allowed")),
                        }
                    } else if head.is_empty() {
                        self.refuse(*line, "a block without a selector");
                    } else {
                        let selectors = self.scoped_selectors(&head);
                        // A rule about keyboard focus, wherever in its selectors (`:focus`,
                        // `:focus-visible`, `:focus-within`, also inside `:is()` and `:has()`).
                        let focus = selectors
                            .as_deref()
                            .is_some_and(|text| text.to_ascii_lowercase().contains(":focus"));
                        let declarations = self.declarations(block, false, focus);
                        if let (Some(selectors), Some(declarations)) = (selectors, declarations)
                            && !declarations.is_empty()
                        {
                            let _ = write!(out, "{selectors}{{{declarations}}}");
                        }
                    }
                    prelude.clear();
                }
                cv => prelude.push(cv.clone()),
            }
        }
        if let Some(cv) = prelude.iter().find(|cv| !cv.is_ws()) {
            self.refuse(cv.line(), "text after the last rule that is not a rule");
        }
        out
    }
}

/// Whether `selector` (as written out) is a class the compiler names (`.d-` and ten characters
/// of base 32, `.s-` and a shared style's name) in one of its states, or the first letter of it.
/// The title of what is open is chosen too, but only its parent says so: the one selector with a
/// parent, which names nothing but that state, and only for the class as it is.
fn design_selector(selector: &str) -> bool {
    if let Some(title) = selector.strip_prefix("[open] > ") {
        let class = title.strip_suffix("::first-letter").unwrap_or(title);
        return !class.contains([':', '[', '>']) && design_selector(class);
    }
    let end = selector.find([':', '[']).unwrap_or(selector.len());
    let (class, state) = selector.split_at(end);
    let state = state.strip_suffix("::first-letter").unwrap_or(state);
    let named = if let Some(look) = class.strip_prefix(".d-") {
        look.len() == 10 && look.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
    } else if let Some(shared) = class.strip_prefix(".s-") {
        shared.starts_with(|c: char| c.is_ascii_lowercase())
            && shared.len() <= 32
            && shared
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    } else {
        false
    };
    named && DESIGN_STATES.contains(&state)
}

/// Whether `condition` (as written out) is `all`, or limits of the window's width in pixels.
fn design_condition(condition: &str) -> bool {
    condition == "all"
        || condition.split(" and ").all(|test| {
            test.strip_prefix("(min-width:")
                .or_else(|| test.strip_prefix("(max-width:"))
                .and_then(|rest| rest.strip_suffix("px)"))
                .is_some_and(|px| !px.is_empty() && px.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Whether `compound` (as written out) is only what the theme's root carries: option classes
/// (`.theme-a`) and the page's kind and arrangement (`[data-kind="item"]`,
/// `[data-arrangement="single"]`).
fn qualifies_root(compound: &str) -> bool {
    let mut rest = compound;
    let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    while !rest.is_empty() {
        if let Some(class) = rest.strip_prefix('.') {
            let end = class.find(|c| !name(c)).unwrap_or(class.len());
            if end <= "theme-".len() || !class.starts_with("theme-") {
                return false;
            }
            rest = &class[end..];
        } else if let Some(value) = rest
            .strip_prefix("[data-kind=\"")
            .or_else(|| rest.strip_prefix("[data-arrangement=\""))
        {
            let end = value.find(|c| !name(c)).unwrap_or(value.len());
            match value[end..].strip_prefix("\"]") {
                Some(after) if end > 0 => rest = after,
                _ => return false,
            }
        } else {
            return false;
        }
    }
    !compound.is_empty()
}

enum Compound {
    /// `html`, `body` or `:root`: the theme's root itself.
    Root,
    Plain(String),
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Ws => " ".to_owned(),
        Tok::Ident(name) => name.clone(),
        Tok::Function(name) => format!("{name}("),
        Tok::AtKeyword(name) => format!("@{name}"),
        Tok::Hash { value, .. } => format!("#{value}"),
        Tok::Str(_) => "a string".to_owned(),
        Tok::Url(_) => "url(".to_owned(),
        Tok::Delim(c) => c.to_string(),
        Tok::Number(repr) => repr.clone(),
        Tok::Percentage(repr) => format!("{repr}%"),
        Tok::Dimension(repr, unit) => format!("{repr}{unit}"),
        Tok::Colon => ":".to_owned(),
        Tok::Semicolon => ";".to_owned(),
        Tok::Comma => ",".to_owned(),
        Tok::Open(c) | Tok::Close(c) => c.to_string(),
    }
}

/// Check `source` and write it out safely (see the module documentation). `resolve` turns a
/// `url()` into the address of the package file it names, or refuses it.
pub fn filter(source: &[u8], resolve: &UrlResolver<'_>) -> Result<String, Vec<Problem>> {
    read(Author::Theme, source, resolve)
}

/// Check a sheet of the Page Designer before it is served: a page's, or a site's shared styles.
/// It may hold only rules for the compiler's own classes, by width and state, with
/// [`DESIGN_PROPERTIES`] and [`DESIGN_FUNCTIONS`]: no address, no string, no custom property, no
/// `!important`.
///
/// The sheet is served as it is, not as this module writes it, so it must also *be* what this
/// module writes, byte for byte: nothing in it was read over (a comment, an escape, an empty
/// rule) that a browser might read differently. A refusal is a fault in the compiler.
pub fn check_design(sheet: &str) -> Result<(), Vec<Problem>> {
    let nothing = |_: &str| Err("a design loads nothing".to_owned());
    if read(Author::Design, sheet.as_bytes(), &nothing)? == sheet {
        Ok(())
    } else {
        Err(whole("the sheet is not as the compiler writes it"))
    }
}

/// A problem of the stylesheet as a whole.
fn whole(message: &str) -> Vec<Problem> {
    vec![Problem {
        line: 0,
        message: message.to_owned(),
    }]
}

fn read(author: Author, source: &[u8], resolve: &UrlResolver<'_>) -> Result<String, Vec<Problem>> {
    if source.len() > MAX_STYLESHEET_BYTES {
        return Err(whole(&format!(
            "the stylesheet is larger than {} KiB",
            MAX_STYLESHEET_BYTES / 1024
        )));
    }
    let Ok(text) = std::str::from_utf8(source) else {
        return Err(whole("the stylesheet is not UTF-8"));
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tokens = tokenize(text).map_err(|problem| vec![problem])?;
    let cvs = nest(tokens).map_err(|problem| vec![problem])?;
    let mut filter = Filter {
        author,
        resolve,
        problems: Vec::new(),
        rules: 0,
    };
    let out = filter.rules(&cvs, 0);
    if !filter.problems.is_empty() {
        return Err(filter.problems);
    }
    // Defence in depth: what was written can never open a comment or leave a style element.
    let lower = out.to_ascii_lowercase();
    if ["/*", "<!--", "-->", "</"]
        .iter()
        .any(|bad| lower.contains(bad))
    {
        return Err(whole("the stylesheet could not be written out safely"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(raw: &str) -> Result<String, String> {
        if raw.contains(':') || raw.starts_with('/') || raw.contains("..") {
            return Err("only files of the theme".to_owned());
        }
        Ok(format!("/theme-assets/t/abc/{raw}"))
    }

    fn ok(css: &str) -> String {
        filter(css.as_bytes(), &local).unwrap_or_else(|problems| {
            panic!("refused: {problems:?}");
        })
    }

    fn refused(css: &str) -> Vec<Problem> {
        match filter(css.as_bytes(), &local) {
            Ok(out) => panic!("accepted {css:?} as {out:?}"),
            Err(problems) => problems,
        }
    }

    #[test]
    fn ordinary_rules_are_scoped_and_canonical() {
        assert_eq!(
            ok("/* c */ h1, .title > a:hover { color: #ABC; margin: 0 auto !important }"),
            ".corlith-themed h1,.corlith-themed .title > a:hover{color:#abc;margin:0 auto!important}"
        );
        assert_eq!(
            ok("body { background: white }"),
            ".corlith-themed{background:white}"
        );
        assert_eq!(
            ok(":root{--accent:#123456}"),
            ".corlith-themed{--accent:#123456}"
        );
        assert_eq!(ok("html .x{color:red}"), ".corlith-themed .x{color:red}");
        // Option classes sit on the theme's root: a selector starting with them qualifies it.
        assert_eq!(
            ok(".theme-banded_header .site-header{color:red}"),
            ".corlith-themed.theme-banded_header .site-header{color:red}"
        );
        assert_eq!(
            ok(".theme-a.theme-density-compact{color:red}"),
            ".corlith-themed.theme-a.theme-density-compact{color:red}"
        );
        // Anything else stays inside the root.
        assert_eq!(
            ok(".x .theme-a{color:red}"),
            ".corlith-themed .x .theme-a{color:red}"
        );
        assert_eq!(
            ok(".theme-a.x .y{color:red}"),
            ".corlith-themed .theme-a.x .y{color:red}"
        );
        assert_eq!(
            ok(".theme-{color:red}"),
            ".corlith-themed .theme-{color:red}"
        );
        assert_eq!(
            ok(".theme-a > .b{color:red}"),
            ".corlith-themed.theme-a > .b{color:red}"
        );
        assert_eq!(
            ok("body > main{color:red}"),
            ".corlith-themed > main{color:red}"
        );
        // The page's kind and arrangement are the root's own, as option classes are.
        assert_eq!(
            ok("[data-kind=item] .entity__header{color:red}"),
            ".corlith-themed[data-kind=\"item\"] .entity__header{color:red}"
        );
        assert_eq!(
            ok(".theme-a[data-kind=\"home\"][data-arrangement=single] > main{color:red}"),
            ".corlith-themed.theme-a[data-kind=\"home\"][data-arrangement=\"single\"] > main{color:red}"
        );
        assert_eq!(
            ok("[data-zone=header] a{color:red}"),
            ".corlith-themed [data-zone=\"header\"] a{color:red}"
        );
        assert_eq!(
            ok("main [data-kind=item]{color:red}"),
            ".corlith-themed main [data-kind=\"item\"]{color:red}"
        );
    }

    #[test]
    fn media_supports_and_keyframes() {
        assert_eq!(
            ok(
                "@media (min-width: 40em) and (prefers-reduced-motion: no-preference) { a { transition: color 0.2s } }"
            ),
            "@media (min-width: 40em) and (prefers-reduced-motion: no-preference){.corlith-themed a{transition:color 0.2s}}"
        );
        assert_eq!(
            ok("@keyframes theme-fade { from { opacity: 0 } 50%, to { opacity: 1 } }"),
            "@keyframes theme-fade{from{opacity:0}50%,to{opacity:1}}"
        );
        assert_eq!(
            ok(
                "@supports (display: grid) { .g { display: grid; grid-template-columns: [a] 1fr [b] minmax(10rem, 2fr) } }"
            ),
            "@supports (display: grid){.corlith-themed .g{display:grid;grid-template-columns:[a] 1fr [b] minmax(10rem, 2fr)}}"
        );
    }

    #[test]
    fn urls_are_rewritten_to_package_files_only() {
        assert_eq!(
            ok(".h{background:url(img/bg.png) no-repeat}"),
            ".corlith-themed .h{background:url(\"/theme-assets/t/abc/img/bg.png\") no-repeat}"
        );
        assert_eq!(
            ok(".h{background-image:url( 'img/a.svg' )}"),
            ".corlith-themed .h{background-image:url(\"/theme-assets/t/abc/img/a.svg\")}"
        );
        for css in [
            ".h{background:url(https://evil.example/x.png)}",
            ".h{background:url('//evil.example/x.png')}",
            ".h{background:url(data:image/png;base64,AAAA)}",
            ".h{background:url(/etc/passwd)}",
            ".h{background:url(../../x.png)}",
            ".h{background:url(javascript:alert(1))}",
        ] {
            refused(css);
        }
    }

    #[test]
    fn imports_fonts_and_unknown_at_rules_are_refused() {
        refused("@import url(https://evil.example/a.css);");
        refused("@import 'local.css';");
        refused("@font-face { font-family: x; src: url(f.woff2) }");
        refused("@namespace svg url(http://www.w3.org/2000/svg);");
        refused("@page { margin: 0 }");
        refused("@layer base { a { color: red } }");
        refused("@keyframes fade { from { opacity: 0 } }");
        // @charset is harmless: dropped.
        assert_eq!(
            ok("@charset \"utf-8\"; a{color:red}"),
            ".corlith-themed a{color:red}"
        );
    }

    #[test]
    fn script_vectors_are_refused() {
        refused("a { width: expression(alert(1)) }");
        refused("a { behavior: url(x.htc) }");
        refused("a { -moz-binding: url(x.xml#b) }");
        refused("a { background: image-set('a.png' 1x) }");
        refused("a::after { content: attr(value) }");
        refused("a { background: element(#x) }");
        refused("a { background: paint(x) }");
        // Escapes are decoded and written out plainly; one that makes a name out of
        // punctuation is refused.
        assert_eq!(ok("a { color: re\\64 }"), ".corlith-themed a{color:red}");
        refused("a { color: \\3c script }");
    }

    #[test]
    fn exfiltration_selectors_are_refused() {
        refused("input[value^=a] { background: url(a.png) }");
        refused("input[name=password] { color: red }");
        refused("a[href^=http] { color: red }");
        refused("input[type=password] { color: red }");
        refused("[value] { color: red }");
        assert_eq!(
            ok("a[aria-current=page]{font-weight:700}"),
            ".corlith-themed a[aria-current=\"page\"]{font-weight:700}"
        );
    }

    #[test]
    fn scope_escapes_are_refused() {
        refused(":host { color: red }");
        refused(":scope { color: red }");
        refused(".a { & .b { color: red } }");
        refused("main html { color: red }");
        refused(".x :root { color: red }");
        refused("body.dark { color: red }");
        refused(".corlith-site { color: red }");
        refused("a { --corlith-text: #fff }");
    }

    #[test]
    fn reduced_motion_and_focus_cannot_be_overridden() {
        refused("a { animation: theme-x 1s !important }");
        refused("a { transition-duration: 2s !important }");
        refused("html { scroll-behavior: smooth !important }");
        ok("a { animation: theme-x 1s }");
        // Nor can it hide the focus outline Corlith keeps visible.
        refused("a:focus-visible { outline: none !important }");
        refused("a:focus { outline-width: 0 !important }");
        ok("a:focus-visible { outline-offset: 4px }");
    }

    #[test]
    fn malformed_and_oversized_stylesheets_are_refused() {
        refused("a { color: red");
        refused("a { color: \"red }");
        refused("/* open");
        refused("a { color: red } }");
        refused("<!-- a{color:red} -->");
        refused("a { color: red } stray");
        refused("a { color red }");
        refused("a { unknown-thing: 1 }");
        refused("a { width: 10furlongs }");
        let big = format!("a{{color:red}}{}", " ".repeat(MAX_STYLESHEET_BYTES));
        refused(&big);
        let deep = format!("a{{width:{}1px{}}}", "calc(".repeat(40), ")".repeat(40));
        refused(&deep);
        assert!(filter(&[0xff, 0xfe], &local).is_err());
    }

    #[test]
    fn strings_are_re_escaped() {
        assert_eq!(
            ok(r#"q::before{content:"</style><script>\"x"}"#),
            ".corlith-themed q::before{content:\"\\3c /style\\3e \\3c script\\3e \\22 x\"}"
        );
        assert_eq!(
            ok(".a::after{content:'\\2192'}"),
            ".corlith-themed .a::after{content:\"\u{2192}\"}"
        );
    }

    #[test]
    fn comments_never_join_tokens() {
        // `a/**/b` is two names; written out with a space, never as one.
        assert_eq!(ok("a/**/b{color:red}"), ".corlith-themed a b{color:red}");
        assert_eq!(
            ok(".x{margin:1px/**/2px}"),
            ".corlith-themed .x{margin:1px 2px}"
        );
    }

    #[test]
    fn pseudo_classes_and_functions() {
        assert_eq!(
            ok("li:nth-child(2n+1):not(.a, .b) > a::before:hover{color:red}"),
            ".corlith-themed li:nth-child(2n+1):not(.a,.b) > a::before:hover{color:red}"
        );
        assert_eq!(
            ok("a:before{color:red}"),
            ".corlith-themed a::before{color:red}"
        );
        assert_eq!(
            ok(".c:has(> img){padding:0}"),
            ".corlith-themed .c:has(> img){padding:0}"
        );
        refused("a:nth-child(expression(1)){color:red}");
        refused("a::-webkit-scrollbar{color:red}");
        refused("a:visited-not-real{color:red}");
    }
    proptest::proptest! {
        /// Whatever the input, the filter never panics, and what it accepts only ever points
        /// at the theme's files, never closes a style element or opens a comment, and keeps
        /// every rule inside the scope.
        #[test]
        fn output_invariants(input in "[a-z{}():;,.#>+~*\\[\\]=!@/'\"<\\- 0-9%\\\\\n]{0,200}") {
            if let Ok(out) = filter(input.as_bytes(), &local) {
                for (at, _) in out.match_indices("url(") {
                    proptest::prop_assert!(out[at..].starts_with("url(\"/theme-assets/"), "{out}");
                }
                for bad in ["</", "<!--", "-->", "/*", "@import", "@font-face"] {
                    proptest::prop_assert!(!out.contains(bad), "{out}");
                }
                // Every style rule starts inside the scope.
                for rule in out.split('}').filter(|rule| rule.contains('{')) {
                    let head = rule.rsplit('{').nth(1).unwrap_or_default();
                    if !head.starts_with('@') && !head.is_empty() && !head.contains("@keyframes") {
                        let selectors_ok = head.split(',').all(|selector| {
                            selector.starts_with(".corlith-themed")
                                || selector == "from"
                                || selector == "to"
                                || selector.ends_with('%')
                        });
                        proptest::prop_assert!(selectors_ok, "{head} in {out}");
                    }
                }
            }
        }
    }

    // ---- the Page Designer's sheets ----

    fn design_refuses(sheet: &str) {
        assert!(check_design(sheet).is_err(), "accepted {sheet:?}");
    }

    #[test]
    fn a_design_sheet_as_the_compiler_writes_it_passes() {
        for sheet in [
            "",
            ".d-abcdefg234{color:#112233;backdrop-filter:blur(4px);-webkit-text-stroke:1px #000000}",
            "@media (min-width:768px) and (max-width:1024px){.d-abcdefg234{display:none}}",
            "@media all{.d-abcdefg234{display:none}}",
            ".d-abcdefg234:hover,.d-abcdefg234:focus-visible{color:var(--corlith-text,var(--color-text))}",
            ".d-abcdefg234[aria-selected=\"true\"],.d-abcdefg234[aria-current=\"page\"]{z-index:50}",
            "[open] > .d-abcdefg234{color:#112233}",
            "[open] > .d-abcdefg234::first-letter{color:#112233}",
            ".d-abcdefg234::first-letter{float:inline-start}",
            ".d-abcdefg234:hover::first-letter,.d-abcdefg234:focus-visible::first-letter{color:#112233}",
            ".s-main-button:active{background:linear-gradient(90deg,#112233 0%,#445566 100%)}",
        ] {
            assert_eq!(check_design(sheet), Ok(()), "{sheet}");
        }
    }

    #[test]
    fn a_design_sheet_loads_nothing() {
        for value in [
            "url(https://example.org/a)",
            "url(\"a.png\")",
            "image-set(\"a.png\" 1x)",
            "u\\72l(a)",
            "src(\"a\")",
            "var(--x,url(a))",
        ] {
            design_refuses(&format!(".d-abcdefg234{{background:{value}}}"));
        }
        design_refuses("@import \"a.css\";");
        design_refuses("@import url(a.css);.d-abcdefg234{color:#112233}");
        design_refuses("@font-face{font-family:x;src:url(a)}");
    }

    #[test]
    fn a_design_sheet_reaches_only_its_own_classes() {
        for selector in [
            "body",
            "*",
            ":root",
            ".d-abcdefg234 a",
            ".d-abcdefg234>a",
            ".d-abcdefg234.x",
            "a.d-abcdefg234",
            ".d-abcdefg23",
            ".d-abcdefg2345",
            ".d-abcdefg231",
            ".d-ABCDEFG234",
            ".s-",
            ".s-1",
            ".s-A",
            ".site-header",
            ".corlith-focus-ring",
            ".d-abcdefg234:has(a)",
            ".d-abcdefg234:focus-within",
            ".d-abcdefg234::before",
            ".d-abcdefg234::first-line",
            ".d-abcdefg234::first-letter::first-letter",
            ".d-abcdefg234::first-letter:hover",
            ".d-abcdefg234 a::first-letter",
            "p::first-letter",
            "::first-letter",
            ".d-abcdefg234[lang=\"en\"]",
            ".d-abcdefg234:hover:active",
            ".d-abcdefg234,body",
            "[open]",
            "[open] > *",
            "[open] > body",
            "[open] .d-abcdefg234",
            "[open] + .d-abcdefg234",
            "[open=\"x\"] > .d-abcdefg234",
            "[hidden] > .d-abcdefg234",
            "details[open] > .d-abcdefg234",
            "[open] > [open] > .d-abcdefg234",
            "[open] > .d-abcdefg234 > a",
            "[open] > .d-abcdefg234:hover",
            "body > [open] > .d-abcdefg234",
        ] {
            design_refuses(&format!("{selector}{{color:#112233}}"));
        }
    }

    #[test]
    fn a_design_sheet_declares_only_what_the_table_writes() {
        for declaration in [
            "animation:x 1s",
            "content:\"x\"",
            "cursor:pointer",
            "all:unset",
            "--corlith-text:#112233",
            "--x:1",
            "color:#112233!important",
            "font-family:\"x\"",
            "width:calc(1px + 2px)",
            "z-index:51",
            "z-index:-1",
            "z-index:auto",
            "z-index:var(--x)",
            "behavior:none",
        ] {
            design_refuses(&format!(".d-abcdefg234{{{declaration}}}"));
        }
        for sheet in [
            "@supports (display:grid){.d-abcdefg234{color:#112233}}",
            "@layer x{.d-abcdefg234{color:#112233}}",
            "@keyframes theme-x{from{opacity:0}}",
            "@media print{.d-abcdefg234{color:#112233}}",
            "@media (prefers-reduced-motion:reduce){.d-abcdefg234{color:#112233}}",
            "@media all{@media all{.d-abcdefg234{color:#112233}}}",
            // What could hide the focus ring, in a rule about keyboard focus.
            ".d-abcdefg234:focus-visible{opacity:0}",
            ".d-abcdefg234:hover,.d-abcdefg234:focus-visible{transform:scale(0,0)}",
        ] {
            design_refuses(sheet);
        }
    }

    #[test]
    fn a_design_sheet_is_exactly_what_was_read() {
        // Each means the same as a sheet that passes, and is not what the compiler writes.
        for sheet in [
            ".d-abcdefg234{color:#112233}/* x */",
            ".d-abcdefg234 {color:#112233}",
            ".d-abcdefg234{color:#112233;}",
            ".d-abcdefg234{color:#AABBCC}",
            ".d-abcdefg234{COLOR:#112233}",
            ".d-abcdefg234{c\\6flor:#112233}",
            ".d-abcdefg234{}",
            "\u{feff}.d-abcdefg234{color:#112233}",
            "@charset \"utf-8\";.d-abcdefg234{color:#112233}",
            ".d-abcdefg234{color:#112233}\n",
        ] {
            design_refuses(sheet);
        }
    }

    #[test]
    fn a_design_sheet_may_have_more_rules_than_a_theme_and_no_more_bytes() {
        let rule = ".d-abcdefg234{order:1}";
        let most = MAX_STYLESHEET_BYTES / rule.len();
        assert!(most > MAX_RULES && most < DESIGN_MAX_RULES);
        assert_eq!(check_design(&rule.repeat(most)), Ok(()));
        design_refuses(&rule.repeat(most + 1));
    }

    #[test]
    fn what_designs_may_do_beyond_themes_is_still_refused_to_themes() {
        refused(".d-abcdefg234{backdrop-filter:blur(4px)}");
        refused(".d-abcdefg234{-webkit-text-stroke:1px #000000}");
        refused(&"a{order:1}".repeat(MAX_RULES + 1));
        ok(&"a{order:1}".repeat(MAX_RULES));
        // Everything else a design may write, a theme may too.
        for property in DESIGN_PROPERTIES {
            assert_eq!(
                PROPERTIES.contains(property),
                !matches!(*property, "backdrop-filter" | "-webkit-text-stroke"),
                "{property}"
            );
        }
        for function in DESIGN_FUNCTIONS {
            assert!(FUNCTIONS.contains(function), "{function}");
        }
    }
}
