//! Catalogues: Fluent resources and the checks every one of them passes before it is used.
//!
//! A catalogue is untrusted text when a package ships it and when an administrator types an
//! override, so the checks treat it as hostile input:
//!
//! * **bounded before parsing**: its size, and how deeply its braces nest (the parser recurses
//!   into nested placeables, so depth is checked on the raw text first);
//! * **well-formed**: it parses without junk, every entry is a message or a term, ids are
//!   unique, a package's ids start with its own prefix ([`package_prefix`]);
//! * **text, never markup**: no text or string literal holds a tag-like `<…`, a character
//!   reference (`&…;`), a control character, a bidirectional embedding, override or isolate,
//!   or an invisible formatting character (the visible marks a language needs — zero-width
//!   joiners, left-to-right and right-to-left marks — are allowed);
//! * **small to expand**: only the functions `NUMBER` and `DATETIME`, at most
//!   [`Limits::max_placeables`] placeables per pattern, references that resolve, no cycle, and
//!   no message whose expansion through references exceeds [`Limits::max_expanded_chars`] or
//!   [`Limits::max_reference_depth`] (the "billion laughs" of nested references).
//!
//! What is shown is always text: the server formats to strings, the browser renders strings
//! as text nodes, so a placeable's value is escaped by construction wherever it is shown.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use fluent_bundle::FluentResource;
use fluent_syntax::ast;

use crate::message::Message;
use crate::msg;

/// Where in the site a catalogue's messages are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Formatted by the server only (flash messages, validation, mail, permissions).
    Server,
    /// Public pages and sign-in pages (the browser's public catalogue).
    Public,
    /// The admin (the browser's admin catalogue, which holds the public messages too).
    Admin,
}

impl Scope {
    pub const ALL: [Scope; 3] = [Scope::Server, Scope::Public, Scope::Admin];

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "server" => Some(Self::Server),
            "public" => Some(Self::Public),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Public => "public",
            Self::Admin => "admin",
        }
    }

    /// Whether a message of scope `self` may refer to one of scope `other` (whatever the
    /// browser formats must be in the catalogue it is sent).
    pub fn sees(self, other: Scope) -> bool {
        match self {
            Self::Server => true,
            Self::Admin => other != Self::Server,
            Self::Public => other == Self::Public,
        }
    }
}

/// One framework catalogue file (embedded at build time).
#[derive(Debug, Clone, Copy)]
pub struct Source {
    pub language: &'static str,
    pub scope: &'static str,
    pub name: &'static str,
    pub text: &'static str,
}

/// The bounds a catalogue is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest source, in bytes.
    pub max_bytes: usize,
    /// Most messages and terms.
    pub max_entries: usize,
    /// Deepest nesting of braces in the source.
    pub max_depth: usize,
    /// Most placeables in one pattern (variants included).
    pub max_placeables: usize,
    /// Longest text of one pattern, in characters.
    pub max_pattern_chars: usize,
    /// Most characters a message may expand to through its references.
    pub max_expanded_chars: usize,
    /// Longest chain of references.
    pub max_reference_depth: usize,
}

impl Limits {
    /// The framework's own catalogue files.
    pub const FRAMEWORK: Limits = Limits {
        max_bytes: 512 * 1024,
        max_entries: 4000,
        max_depth: 4,
        max_placeables: 24,
        max_pattern_chars: 2000,
        max_expanded_chars: 8 * 1024,
        max_reference_depth: 4,
    };
    /// A package's catalogue for one language.
    pub const PACKAGE: Limits = Limits {
        max_bytes: 128 * 1024,
        max_entries: 1000,
        max_depth: 4,
        max_placeables: 16,
        max_pattern_chars: 2000,
        max_expanded_chars: 4 * 1024,
        max_reference_depth: 3,
    };
    /// One site override (a single message, no references).
    pub const OVERRIDE: Limits = Limits {
        max_bytes: 4 * 1024,
        max_entries: 1,
        max_depth: 3,
        max_placeables: 16,
        max_pattern_chars: 2000,
        max_expanded_chars: 4 * 1024,
        max_reference_depth: 0,
    };
}

/// The id prefix of a package's messages: `pkg-<package id>-`. Framework ids never start with
/// `pkg-`, so a package cannot replace the framework's wording (or another package's).
pub fn package_prefix(package: &str) -> String {
    format!("pkg-{package}-")
}

/// The functions a catalogue may call, and the options each accepts.
const FUNCTIONS: [(&str, &[&str]); 2] = [
    (
        "NUMBER",
        &[
            "minimumFractionDigits",
            "maximumFractionDigits",
            "useGrouping",
            "style",
        ],
    ),
    ("DATETIME", &["dateStyle", "timeStyle"]),
];

/// Characters no message may hold: controls (other than line breaks), bidirectional
/// embeddings, overrides and isolates, and invisible formatting characters. Joiners and the
/// directional marks a right-to-left language needs are allowed.
pub fn forbidden_char(c: char) -> bool {
    (c.is_control() && c != '\n')
        || matches!(
            c,
            '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200b}'
                | '\u{2060}'..='\u{2064}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
        )
}

/// Whether `text` looks like markup: a tag-like `<` (followed by a letter, `/`, `!` or `?`)
/// or a character reference (`&name;`, `&#…;`).
pub fn looks_like_markup(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(index, &byte)| match byte {
        b'<' => bytes
            .get(index + 1)
            .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?')),
        b'&' => {
            let rest = &bytes[index + 1..];
            let name = rest
                .iter()
                .take(32)
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'#')
                .count();
            name > 0 && rest.get(name) == Some(&b';')
        }
        _ => false,
    })
}

/// How deeply braces nest in `source` (counted on the raw text, before parsing; braces inside
/// a placeable's string literals do not count).
fn brace_depth(source: &str) -> usize {
    let mut depth = 0usize;
    let mut deepest = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for byte in source.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' | b'\n' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' => depth = depth.saturating_sub(1),
            b'"' if depth > 0 => in_string = true,
            _ => {}
        }
    }
    deepest
}

/// Which ids a catalogue may define.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ids<'a> {
    /// The framework's: never a package's (`pkg-…`).
    Framework,
    /// A package's: each starting with its prefix ([`package_prefix`]).
    Package(&'a str),
    /// Any (an override names an existing message, checked by its caller).
    Any,
}

/// A reference from one entry to another (`-` starts a term's id).
type Ref = String;

/// What one entry's patterns hold, for the checks across a set.
#[derive(Debug, Clone, Default)]
struct Facts {
    /// Text characters of its longest variant path.
    chars: usize,
    /// Every reference, once per occurrence (each occurrence expands).
    refs: Vec<Ref>,
    variables: BTreeSet<String>,
}

/// One checked catalogue: the parsed resource and the scope and origin it was checked for.
#[derive(Debug, Clone)]
pub struct Checked {
    pub scope: Scope,
    pub resource: Arc<FluentResource>,
}

impl Checked {
    /// Every message and term id (`-` before a term's).
    pub fn ids(&self) -> Vec<String> {
        entry_ids(&self.resource)
    }
}

fn entry_ids(resource: &FluentResource) -> Vec<String> {
    resource
        .entries()
        .filter_map(|entry| match entry {
            ast::Entry::Message(message) => Some(message.id.name.to_owned()),
            ast::Entry::Term(term) => Some(format!("-{}", term.id.name)),
            _ => None,
        })
        .collect()
}

/// Problems found in one catalogue, each a message (`catalogue-…` in the server catalogue).
pub type Problems = Vec<Message>;

struct Walker<'a> {
    limits: &'a Limits,
    id: String,
    problems: &'a mut Problems,
    placeables: usize,
    facts: Facts,
}

impl Walker<'_> {
    fn problem(&mut self, message: Message) {
        if self.problems.len() < 50 {
            self.problems.push(message);
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(c) = text.chars().find(|c| forbidden_char(*c)) {
            let id = self.id.clone();
            self.problem(msg!(
                "catalogue-forbidden-character",
                id = id,
                code = format!("U+{:04X}", u32::from(c))
            ));
        }
        if looks_like_markup(text) {
            let id = self.id.clone();
            self.problem(msg!("catalogue-markup", id = id));
        }
    }

    /// The text length of `pattern`'s longest path.
    fn pattern(&mut self, pattern: &ast::Pattern<&str>) -> usize {
        let mut chars = 0;
        for element in &pattern.elements {
            match element {
                ast::PatternElement::TextElement { value } => {
                    self.text(value);
                    chars += value.chars().count();
                }
                ast::PatternElement::Placeable { expression } => {
                    self.placeables += 1;
                    chars += self.expression(expression);
                }
            }
        }
        chars
    }

    fn expression(&mut self, expression: &ast::Expression<&str>) -> usize {
        match expression {
            ast::Expression::Inline(inline) => self.inline(inline),
            ast::Expression::Select { selector, variants } => {
                self.inline(selector);
                variants
                    .iter()
                    .map(|variant| {
                        if let ast::VariantKey::Identifier { name } = &variant.key {
                            self.text(name);
                        }
                        self.pattern(&variant.value)
                    })
                    .max()
                    .unwrap_or(0)
            }
        }
    }

    fn arguments(&mut self, arguments: &ast::CallArguments<&str>) -> usize {
        let mut chars = 0;
        for positional in &arguments.positional {
            chars += self.inline(positional);
        }
        for named in &arguments.named {
            chars += self.inline(&named.value);
        }
        chars
    }

    fn inline(&mut self, inline: &ast::InlineExpression<&str>) -> usize {
        match inline {
            ast::InlineExpression::StringLiteral { value } => {
                let unescaped = fluent_syntax::unicode::unescape_unicode_to_string(value);
                self.text(&unescaped);
                unescaped.chars().count()
            }
            ast::InlineExpression::NumberLiteral { value } => value.len(),
            ast::InlineExpression::VariableReference { id } => {
                self.facts.variables.insert(id.name.to_owned());
                0
            }
            ast::InlineExpression::MessageReference { id, .. } => {
                self.facts.refs.push(id.name.to_owned());
                0
            }
            ast::InlineExpression::TermReference { id, arguments, .. } => {
                self.facts.refs.push(format!("-{}", id.name));
                arguments
                    .as_ref()
                    .map_or(0, |arguments| self.arguments(arguments))
            }
            ast::InlineExpression::FunctionReference { id, arguments } => {
                match FUNCTIONS.iter().find(|(name, _)| *name == id.name) {
                    None => {
                        let entry = self.id.clone();
                        self.problem(msg!(
                            "catalogue-unknown-function",
                            id = entry,
                            function = id.name
                        ));
                    }
                    Some((_, options)) => {
                        for named in &arguments.named {
                            let literal = matches!(
                                named.value,
                                ast::InlineExpression::StringLiteral { .. }
                                    | ast::InlineExpression::NumberLiteral { .. }
                            );
                            if !options.contains(&named.name.name) || !literal {
                                let entry = self.id.clone();
                                self.problem(msg!(
                                    "catalogue-unknown-option",
                                    id = entry,
                                    option = named.name.name
                                ));
                            }
                        }
                    }
                }
                self.arguments(arguments)
            }
            ast::InlineExpression::Placeable { expression } => {
                self.placeables += 1;
                self.expression(expression)
            }
        }
    }

    /// Check one pattern of the entry (its value or an attribute).
    fn check_pattern(&mut self, pattern: &ast::Pattern<&str>) {
        self.placeables = 0;
        let chars = self.pattern(pattern);
        self.facts.chars = self.facts.chars.max(chars);
        if chars > self.limits.max_pattern_chars {
            let id = self.id.clone();
            self.problem(msg!(
                "catalogue-pattern-too-long",
                id = id,
                limit = self.limits.max_pattern_chars
            ));
        }
        if self.placeables > self.limits.max_placeables {
            let id = self.id.clone();
            self.problem(msg!(
                "catalogue-too-many-placeables",
                id = id,
                limit = self.limits.max_placeables
            ));
        }
    }
}

/// Parse and check one catalogue on its own: bounds, syntax, ids (each starting with
/// `prefix` when given), text. References are checked across the set ([`check_set`]).
pub fn check_one(
    source: &str,
    scope: Scope,
    limits: &Limits,
    rule: Ids<'_>,
) -> Result<Checked, Problems> {
    let mut problems = Problems::new();
    if source.len() > limits.max_bytes {
        return Err(vec![msg!("catalogue-too-large", limit = limits.max_bytes)]);
    }
    if brace_depth(source) > limits.max_depth {
        return Err(vec![msg!("catalogue-too-deep", limit = limits.max_depth)]);
    }
    let resource = match FluentResource::try_new(source.to_owned()) {
        Ok(resource) => resource,
        Err((_, errors)) => {
            for error in errors.iter().take(10) {
                let line = source
                    .get(..error.pos.start.min(source.len()))
                    .map_or(0, |before| before.lines().count().max(1));
                problems.push(msg!("catalogue-syntax", line = line));
            }
            return Err(problems);
        }
    };
    let mut ids = BTreeSet::new();
    let mut count = 0;
    for entry in resource.entries() {
        let (id, value, attributes) = match entry {
            ast::Entry::Message(message) => (
                message.id.name.to_owned(),
                message.value.as_ref(),
                &message.attributes,
            ),
            ast::Entry::Term(term) => (
                format!("-{}", term.id.name),
                Some(&term.value),
                &term.attributes,
            ),
            ast::Entry::Junk { .. } => {
                problems.push(msg!("catalogue-syntax", line = 0));
                continue;
            }
            _ => continue,
        };
        count += 1;
        let bare = id.trim_start_matches('-');
        match rule {
            Ids::Package(prefix) if !bare.starts_with(prefix) => {
                problems.push(msg!(
                    "catalogue-id-prefix",
                    id = id.clone(),
                    prefix = prefix
                ));
            }
            Ids::Framework if bare.starts_with("pkg-") => {
                problems.push(msg!("catalogue-id-reserved", id = id.clone()));
            }
            _ => {}
        }
        if !ids.insert(id.clone()) {
            problems.push(msg!("catalogue-duplicate", id = id.clone()));
        }
        let mut walker = Walker {
            limits,
            id,
            problems: &mut problems,
            placeables: 0,
            facts: Facts::default(),
        };
        if let Some(value) = value {
            walker.check_pattern(value);
        }
        for attribute in attributes {
            walker.check_pattern(&attribute.value);
        }
    }
    if count > limits.max_entries {
        problems.push(msg!(
            "catalogue-too-many-entries",
            limit = limits.max_entries
        ));
    }
    if problems.is_empty() {
        Ok(Checked {
            scope,
            resource: Arc::new(resource),
        })
    } else {
        Err(problems)
    }
}

/// The facts of every entry of `resource`, keyed by id.
fn facts_of(resource: &FluentResource, limits: &Limits) -> BTreeMap<String, Facts> {
    let mut sink = Problems::new();
    let mut facts = BTreeMap::new();
    for entry in resource.entries() {
        let (id, value, attributes) = match entry {
            ast::Entry::Message(message) => (
                message.id.name.to_owned(),
                message.value.as_ref(),
                &message.attributes,
            ),
            ast::Entry::Term(term) => (
                format!("-{}", term.id.name),
                Some(&term.value),
                &term.attributes,
            ),
            _ => continue,
        };
        let mut walker = Walker {
            limits,
            id: id.clone(),
            problems: &mut sink,
            placeables: 0,
            facts: Facts::default(),
        };
        let mut chars = 0;
        if let Some(value) = value {
            walker.placeables = 0;
            chars = chars.max(walker.pattern(value));
        }
        for attribute in attributes {
            chars = chars.max(walker.pattern(&attribute.value));
        }
        walker.facts.chars = chars;
        facts.insert(id, walker.facts);
    }
    facts
}

/// The variables a message (or term) of `resource` uses, by id.
pub fn variables(resource: &FluentResource) -> BTreeMap<String, BTreeSet<String>> {
    facts_of(resource, &Limits::FRAMEWORK)
        .into_iter()
        .map(|(id, facts)| (id, facts.variables))
        .collect()
}

/// Check a set of catalogues of one language that are used together: ids are unique across
/// them, every reference resolves to an entry the referring scope may see (or, outside the
/// set, one `external` knows), nothing refers to itself through others, and no message
/// expands beyond the limits.
pub fn check_set(
    set: &[&Checked],
    limits: &Limits,
    external: &dyn Fn(&str) -> Option<usize>,
) -> Problems {
    let mut problems = Problems::new();
    let mut scope_of: HashMap<String, Scope> = HashMap::new();
    let mut facts: BTreeMap<String, Facts> = BTreeMap::new();
    for checked in set {
        for (id, entry) in facts_of(&checked.resource, limits) {
            if scope_of.insert(id.clone(), checked.scope).is_some() {
                problems.push(msg!("catalogue-duplicate", id = id.clone()));
            }
            facts.insert(id, entry);
        }
    }
    for (id, entry) in &facts {
        let scope = scope_of.get(id).copied().unwrap_or(Scope::Public);
        for target in &entry.refs {
            let visible = match scope_of.get(target) {
                Some(target_scope) => scope.sees(*target_scope),
                None => external(target).is_some(),
            };
            if !visible {
                problems.push(msg!(
                    "catalogue-unknown-reference",
                    id = id.clone(),
                    target = target.clone()
                ));
            }
        }
    }
    // Expansion: the characters each entry yields through its references, depth-first with a
    // memo; a cycle or an over-deep chain is a problem of the entry it starts from.
    let mut memo: HashMap<String, Option<(usize, usize)>> = HashMap::new();
    fn expand(
        id: &str,
        facts: &BTreeMap<String, Facts>,
        external: &dyn Fn(&str) -> Option<usize>,
        memo: &mut HashMap<String, Option<(usize, usize)>>,
        stack: &mut Vec<String>,
    ) -> Option<(usize, usize)> {
        if let Some(known) = memo.get(id) {
            return *known;
        }
        if stack.iter().any(|on| on == id) {
            return None;
        }
        let Some(entry) = facts.get(id) else {
            return Some((external(id).unwrap_or(0), 0));
        };
        stack.push(id.to_owned());
        let mut chars = entry.chars;
        let mut depth = 0;
        let mut result = Some(());
        for target in &entry.refs {
            match expand(target, facts, external, memo, stack) {
                Some((size, deeper)) => {
                    chars = chars.saturating_add(size);
                    depth = depth.max(deeper + 1);
                }
                None => result = None,
            }
        }
        stack.pop();
        let answer = result.map(|()| (chars, depth));
        memo.insert(id.to_owned(), answer);
        answer
    }
    for id in facts.keys() {
        match expand(id, &facts, external, &mut memo, &mut Vec::new()) {
            None => problems.push(msg!("catalogue-cycle", id = id.clone())),
            Some((chars, depth)) => {
                if chars > limits.max_expanded_chars {
                    problems.push(msg!(
                        "catalogue-expands-too-far",
                        id = id.clone(),
                        limit = limits.max_expanded_chars
                    ));
                } else if depth > limits.max_reference_depth {
                    problems.push(msg!(
                        "catalogue-references-too-deep",
                        id = id.clone(),
                        limit = limits.max_reference_depth
                    ));
                }
            }
        }
    }
    problems
}

/// The expanded size of every entry of `set` (for packages checked against the framework).
pub fn expanded_sizes(set: &[&Checked]) -> HashMap<String, usize> {
    let mut sizes = HashMap::new();
    for checked in set {
        for (id, facts) in facts_of(&checked.resource, &Limits::FRAMEWORK) {
            sizes.insert(id, facts.chars);
        }
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(problems: &Problems) -> Vec<&str> {
        problems.iter().map(|problem| problem.id.as_str()).collect()
    }

    fn one(source: &str) -> Result<Checked, Problems> {
        check_one(source, Scope::Public, &Limits::PACKAGE, Ids::Any)
    }

    #[test]
    fn scopes_parse_and_see() {
        for scope in Scope::ALL {
            assert_eq!(Scope::parse(scope.as_str()), Some(scope));
        }
        assert_eq!(Scope::parse("other"), None);
        assert!(Scope::Admin.sees(Scope::Public));
        assert!(!Scope::Public.sees(Scope::Admin));
        assert!(!Scope::Admin.sees(Scope::Server));
        assert!(Scope::Server.sees(Scope::Admin));
    }

    #[test]
    fn markup_and_hidden_characters_are_found() {
        for bad in ["<b>", "</x", "<!--", "<?php", "&amp;", "&#60;", "&#x3c;"] {
            assert!(looks_like_markup(bad), "{bad}");
        }
        for good in ["a < b", "1 <2", "Tom & Jerry", "&", "a&b c;", "<"] {
            assert!(!looks_like_markup(good), "{good}");
        }
        for bad in [
            '\u{202e}', '\u{2066}', '\u{200b}', '\u{feff}', '\u{0007}', '\u{2061}',
        ] {
            assert!(forbidden_char(bad), "{bad:?}");
        }
        for good in ['\n', '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', 'é'] {
            assert!(!forbidden_char(good), "{good:?}");
        }
    }

    #[test]
    fn a_clean_catalogue_passes() {
        let checked = one(
            "-brand = Corlith\nhello = Hello, { $name }!\n    .title = { -brand }\ncount = { $n ->\n    [one] One item\n   *[other] { NUMBER($n, minimumFractionDigits: 0) } items\n}\n",
        )
        .expect("clean");
        assert_eq!(checked.ids(), ["-brand", "hello", "count"]);
        assert!(check_set(&[&checked], &Limits::PACKAGE, &|_| None).is_empty());
        let variables = variables(&checked.resource);
        assert!(variables["hello"].contains("name"));
        assert!(variables["count"].contains("n"));
    }

    #[test]
    fn hostile_catalogues_are_refused() {
        // Oversized.
        let big = format!("a = {}\n", "x".repeat(Limits::PACKAGE.max_bytes));
        assert_eq!(
            ids(&one(&big).expect_err("refused")),
            ["catalogue-too-large"]
        );
        // Deeply nested placeables are refused before the parser sees them.
        let deep = format!("a = {}x{}\n", "{".repeat(5000), "}".repeat(5000));
        assert_eq!(
            ids(&one(&deep).expect_err("refused")),
            ["catalogue-too-deep"]
        );
        // Syntax errors and junk.
        assert!(ids(&one("a = {\n").expect_err("refused")).contains(&"catalogue-syntax"));
        // Markup, entities, bidi controls (also escaped in string literals) and controls.
        assert!(
            ids(&one("a = <script>x</script>\n").expect_err("refused"))
                .contains(&"catalogue-markup")
        );
        assert!(ids(&one("a = &lt;b&gt;\n").expect_err("refused")).contains(&"catalogue-markup"));
        assert!(
            ids(&one("a = { \"<img src=x>\" }\n").expect_err("refused"))
                .contains(&"catalogue-markup")
        );
        assert!(
            ids(&one("a = safe\u{202e}txt.exe\n").expect_err("refused"))
                .contains(&"catalogue-forbidden-character")
        );
        assert!(
            ids(&one("a = { \"\\u202E\" }\n").expect_err("refused"))
                .contains(&"catalogue-forbidden-character")
        );
        // Unknown functions and options.
        assert!(
            ids(&one("a = { EXEC($x) }\n").expect_err("refused"))
                .contains(&"catalogue-unknown-function")
        );
        assert!(
            ids(&one("a = { NUMBER($x, currency: \"EUR\") }\n").expect_err("refused"))
                .contains(&"catalogue-unknown-option")
        );
        // Duplicates.
        assert!(ids(&one("a = x\na = y\n").expect_err("refused")).contains(&"catalogue-duplicate"));
        // Too many placeables in one pattern.
        let many = format!(
            "a = {}\n",
            "{ $x }".repeat(Limits::PACKAGE.max_placeables + 1)
        );
        assert!(ids(&one(&many).expect_err("refused")).contains(&"catalogue-too-many-placeables"));
        // A package's ids carry its prefix; the framework's never take a package's.
        assert!(
            ids(&check_one(
                "a = x\n",
                Scope::Admin,
                &Limits::PACKAGE,
                Ids::Package("pkg-p-")
            )
            .expect_err("refused"))
            .contains(&"catalogue-id-prefix")
        );
        assert!(
            check_one(
                "pkg-p-a = x\n",
                Scope::Admin,
                &Limits::PACKAGE,
                Ids::Package("pkg-p-")
            )
            .is_ok()
        );
        assert!(
            ids(&check_one(
                "pkg-p-a = x\n",
                Scope::Admin,
                &Limits::FRAMEWORK,
                Ids::Framework
            )
            .expect_err("refused"))
            .contains(&"catalogue-id-reserved")
        );
        // Braces inside string literals do not count towards the depth.
        assert!(one(&format!("a = {}\n", "{ \"{\" }".repeat(10))).is_ok());
    }

    #[test]
    fn reference_bombs_cycles_and_unknown_references_are_refused() {
        // Each level doubles: 2^12 copies of a 100-character text.
        let mut source = format!("l0 = {}\n", "x".repeat(100));
        for level in 1..=12 {
            source.push_str(&format!(
                "l{level} = {{ l{} }}{{ l{} }}\n",
                level - 1,
                level - 1
            ));
        }
        let checked =
            check_one(&source, Scope::Public, &Limits::FRAMEWORK, Ids::Framework).expect("parses");
        let problems = check_set(&[&checked], &Limits::PACKAGE, &|_| None);
        assert!(
            ids(&problems).contains(&"catalogue-expands-too-far"),
            "{problems:?}"
        );
        assert!(ids(&problems).contains(&"catalogue-references-too-deep"));
        let cycle = one("a = { b }\nb = { -c }\n-c = { a }\n").expect("parses");
        assert!(
            ids(&check_set(&[&cycle], &Limits::PACKAGE, &|_| None)).contains(&"catalogue-cycle")
        );
        let selfish = one("a = { a }\n").expect("parses");
        assert!(
            ids(&check_set(&[&selfish], &Limits::PACKAGE, &|_| None)).contains(&"catalogue-cycle")
        );
        let dangling = one("a = { nowhere }\n").expect("parses");
        assert!(
            ids(&check_set(&[&dangling], &Limits::PACKAGE, &|_| None))
                .contains(&"catalogue-unknown-reference")
        );
        assert!(
            check_set(&[&dangling], &Limits::PACKAGE, &|id| (id == "nowhere")
                .then_some(3))
            .is_empty()
        );
        // A public message cannot refer to an admin one (the browser's public catalogue lacks it).
        let admin =
            check_one("b = x\n", Scope::Admin, &Limits::FRAMEWORK, Ids::Framework).expect("admin");
        let public = check_one(
            "a = { b }\n",
            Scope::Public,
            &Limits::FRAMEWORK,
            Ids::Framework,
        )
        .expect("public");
        assert!(
            ids(&check_set(&[&admin, &public], &Limits::FRAMEWORK, &|_| {
                None
            }))
            .contains(&"catalogue-unknown-reference")
        );
        assert!(
            ids(&check_set(&[&admin, &admin], &Limits::FRAMEWORK, &|_| None))
                .contains(&"catalogue-duplicate")
        );
        assert_eq!(expanded_sizes(&[&admin])["b"], 1);
    }
}
