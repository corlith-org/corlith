//! The allowed-markup policy of a text format.
//!
//! A [`Policy`] is configuration, but it can only ever select from a fixed, reviewed
//! universe: [`ELEMENT_UNIVERSE`] lists every element any format may allow and the
//! attributes each may carry, [`GLOBAL_ATTRIBUTE_UNIVERSE`] the attributes allowed on any
//! of them, and [`SCHEME_UNIVERSE`] the URL schemes. [`Policy::validate`] refuses anything
//! outside them, so no configuration can allow scripts, styles, event handlers, forms,
//! frames, embedded objects, SVG or MathML, `style`, `id` or `name` attributes, or a
//! `javascript:` or `data:` URL.
//!
//! Images (eighth review Y13) are shown from the site itself or from the HTTPS hosts a
//! policy lists in [`ImagePolicy::hosts`], never from anywhere else (protocol-relative
//! URLs included); every image carries `loading="lazy"` and `referrerpolicy="no-referrer"`,
//! and a `width` or `height` above [`ImagePolicy::max_dimension`] is dropped.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Message, msg};
use html5ever::Attribute;
use serde::{Deserialize, Serialize};

use crate::dom::attribute;
use crate::error::TextError;
use crate::url::{clean_srcset, clean_url};

/// Every element a policy may allow, with the attributes it may carry (beyond the
/// global ones). `class`, `id`, `rel` and `target` are not attributes here: they are
/// governed by [`Policy::classes`], [`Policy::heading_ids`] and [`LinkPolicy`].
pub const ELEMENT_UNIVERSE: &[(&str, &[&str])] = &[
    ("a", &["href"]),
    ("abbr", &[]),
    ("b", &[]),
    ("bdi", &[]),
    ("bdo", &[]),
    ("blockquote", &["cite"]),
    ("br", &[]),
    ("caption", &[]),
    ("cite", &[]),
    ("code", &[]),
    ("col", &["span"]),
    ("colgroup", &["span"]),
    ("dd", &[]),
    ("del", &["cite", "datetime"]),
    ("details", &["open"]),
    ("dfn", &[]),
    ("div", &[]),
    ("dl", &[]),
    ("dt", &[]),
    ("em", &[]),
    ("figcaption", &[]),
    ("figure", &[]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("hr", &[]),
    ("i", &[]),
    (
        "img",
        &["src", "srcset", "alt", "width", "height", "loading"],
    ),
    ("ins", &["cite", "datetime"]),
    ("kbd", &[]),
    ("li", &["value"]),
    ("mark", &[]),
    ("ol", &["start", "reversed", "type"]),
    ("p", &[]),
    ("pre", &[]),
    ("q", &["cite"]),
    ("rp", &[]),
    ("rt", &[]),
    ("ruby", &[]),
    ("s", &[]),
    ("samp", &[]),
    ("small", &[]),
    ("span", &[]),
    ("strong", &[]),
    ("sub", &[]),
    ("summary", &[]),
    ("sup", &[]),
    ("table", &[]),
    ("tbody", &[]),
    ("td", &["colspan", "rowspan"]),
    ("tfoot", &[]),
    ("th", &["colspan", "rowspan", "scope", "abbr"]),
    ("thead", &[]),
    ("time", &["datetime"]),
    ("tr", &[]),
    ("u", &[]),
    ("ul", &[]),
    ("var", &[]),
    ("wbr", &[]),
];

/// Attributes a policy may allow on every element it allows.
pub const GLOBAL_ATTRIBUTE_UNIVERSE: &[&str] = &["title", "lang", "dir"];

/// URL schemes a policy may allow. Never `javascript`, `vbscript`, `data`, `file` or
/// anything else a browser could run or read locally.
pub const SCHEME_UNIVERSE: &[&str] = &["http", "https", "mailto", "tel"];

/// Elements whose whole subtree is removed, not just the element: their content is code,
/// a different parsing context, or meaningless without them. Everything else outside the
/// policy is unwrapped (its children are kept). Elements outside the HTML namespace (SVG,
/// MathML) are always removed with their subtree.
pub const DROPPED_WITH_CONTENT: &[&str] = &[
    "applet",
    "audio",
    "base",
    "basefont",
    "button",
    "canvas",
    "datalist",
    "embed",
    "frame",
    "frameset",
    "head",
    "iframe",
    "input",
    "link",
    "math",
    "meta",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "optgroup",
    "option",
    "param",
    "picture",
    "plaintext",
    "script",
    "select",
    "source",
    "style",
    "svg",
    "template",
    "textarea",
    "title",
    "track",
    "video",
    "xmp",
];

/// Elements that may carry a generated anchor id when [`Policy::heading_ids`] is on.
pub const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Attributes whose value is a URL.
pub(crate) const URL_ATTRIBUTES: &[&str] = &["href", "src", "cite"];

/// Elements the HTML parser inserts by itself inside another; a policy that allows the
/// outer element must allow these too, or sanitised output would not parse back to itself.
const IMPLIED: &[(&str, &[&str])] = &[
    ("table", &["tbody", "tr", "td"]),
    ("thead", &["table", "tr"]),
    ("tbody", &["table", "tr"]),
    ("tfoot", &["table", "tr"]),
    ("tr", &["table", "tbody", "td"]),
    ("td", &["table", "tbody", "tr"]),
    ("th", &["table", "tbody", "tr"]),
    ("caption", &["table"]),
    ("col", &["table", "colgroup"]),
    ("colgroup", &["table", "col"]),
];

/// Largest [`ImagePolicy::max_dimension`] a configuration may set.
pub const MAX_IMAGE_DIMENSION: u32 = 10_000;

/// Where images may come from and how large they may claim to be.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImagePolicy {
    /// Hosts (`name` or `name:port`, lower case) whose `https://` images are kept. Empty:
    /// only images of the site itself (relative URLs). An absolute URL to any other host,
    /// an `http://` URL, a protocol-relative `//host/...` URL and a URL with user
    /// information are refused.
    pub hosts: BTreeSet<String>,
    /// Largest `width` or `height` kept, in CSS pixels; larger values are dropped.
    pub max_dimension: u32,
}

impl Default for ImagePolicy {
    fn default() -> Self {
        Self {
            hosts: BTreeSet::new(),
            max_dimension: 2000,
        }
    }
}

/// Whether `host` is an acceptable [`ImagePolicy::hosts`] entry: a lower-case DNS name of
/// letters, digits, `-` and `.` (no leading, trailing or doubled dot), optionally `:port`.
pub fn is_image_host(host: &str) -> bool {
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let port_ok = port.is_none_or(|port| {
        !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u32>().is_ok_and(|p| (1..=65_535).contains(&p))
    });
    port_ok
        && !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// How links are treated.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinkPolicy {
    /// Add `nofollow` to the `rel` of links that leave the site (every link carries
    /// `noopener noreferrer`). What visitors wrote has it whatever is chosen here.
    pub nofollow: bool,
    /// Keep `target="_blank"` (the only `target` ever kept).
    pub allow_target_blank: bool,
    /// Keep relative URLs (`/path`, `page.html`, `#anchor`). Off, every URL must have an
    /// allowed scheme.
    pub allow_relative: bool,
}

impl Default for LinkPolicy {
    fn default() -> Self {
        Self {
            nofollow: true,
            allow_target_blank: false,
            allow_relative: true,
        }
    }
}

impl LinkPolicy {
    /// The `rel` a link that leaves the site carries; any other has [`REL`].
    pub fn rel(&self) -> &'static str {
        if self.nofollow {
            "noopener noreferrer nofollow"
        } else {
            REL
        }
    }
}

/// The `rel` of every link.
pub const REL: &str = "noopener noreferrer";
/// The `rel` of a link that leaves the site in what a visitor wrote.
pub const VISITOR_REL: &str = "noopener noreferrer nofollow ugc";

/// Where a text is shown and whose it is, which decide the `rel` of its links and nothing else:
/// neither changes what a policy keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LinkPlace {
    /// The site's own origin, as [`origin_of`] writes it.
    pub(crate) origin: Option<String>,
    /// A visitor wrote it.
    pub(crate) by_visitor: bool,
}

impl LinkPlace {
    /// Whether a link to `href` (cleaned) leaves the site. What cannot be told does.
    fn is_left_by(&self, href: &str) -> bool {
        if is_network_path(href) {
            return true;
        }
        has_scheme(href) && (self.origin.is_none() || origin_of(href) != self.origin)
    }

    fn rel(&self, links: &LinkPolicy, href: Option<&str>) -> &'static str {
        if !href.is_some_and(|href| self.is_left_by(href)) {
            REL
        } else if self.by_visitor {
            VISITOR_REL
        } else {
            links.rel()
        }
    }
}

/// The origin of an absolute `http` or `https` URL, however its host is capitalised and with or
/// without the usual port, as browsers write it. `None` for anything else, and with user
/// information in it.
pub(crate) fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let usual = match scheme.as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let authority = authority.to_ascii_lowercase();
    let authority = authority.strip_suffix(usual).unwrap_or(&authority);
    (!authority.is_empty() && !authority.contains('@')).then(|| format!("{scheme}://{authority}"))
}

/// The markup a format keeps; everything else is removed by the sanitiser.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Allowed elements, each with the attributes it may keep (from
    /// [`ELEMENT_UNIVERSE`]).
    pub elements: BTreeMap<String, BTreeSet<String>>,
    /// Attributes kept on every allowed element (from [`GLOBAL_ATTRIBUTE_UNIVERSE`]).
    #[serde(default)]
    pub global_attributes: BTreeSet<String>,
    /// Allowed URL schemes, lower case (from [`SCHEME_UNIVERSE`]).
    pub url_schemes: BTreeSet<String>,
    /// Class names an element may keep; any other class is removed.
    #[serde(default)]
    pub classes: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    pub links: LinkPolicy,
    /// Keep `id` on headings, always starting with [`Policy::id_prefix`] (added if
    /// missing), so an anchor can never take the name of a document or window property.
    #[serde(default)]
    pub heading_ids: bool,
    /// Prefix of every kept `id`: a lower-case letter, then letters or digits, ending in
    /// `-` (so no id is ever a valid script identifier).
    #[serde(default = "default_id_prefix")]
    pub id_prefix: String,
    /// Where images may come from (only meaningful when `img` is allowed).
    #[serde(default)]
    pub images: ImagePolicy,
}

fn default_id_prefix() -> String {
    "text-".to_owned()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn elements(items: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    items
        .iter()
        .map(|(name, attrs)| ((*name).to_owned(), set(attrs)))
        .collect()
}

impl Policy {
    /// Paragraphs, line breaks and links only: what plain text becomes.
    pub fn plain() -> Self {
        Self {
            elements: elements(&[("p", &[]), ("br", &[]), ("a", &["href"])]),
            global_attributes: BTreeSet::new(),
            url_schemes: set(&["http", "https", "mailto"]),
            classes: BTreeMap::new(),
            links: LinkPolicy::default(),
            heading_ids: false,
            id_prefix: default_id_prefix(),
            images: ImagePolicy::default(),
        }
    }

    /// A small safe subset: paragraphs, emphasis, links, lists, block quotes, code and
    /// headings `h2`–`h6`.
    pub fn basic() -> Self {
        Self {
            elements: elements(&[
                ("p", &[]),
                ("br", &[]),
                ("em", &[]),
                ("strong", &[]),
                ("a", &["href"]),
                ("ul", &[]),
                ("ol", &["start", "reversed"]),
                ("li", &[]),
                ("blockquote", &["cite"]),
                ("code", &[]),
                ("pre", &[]),
                ("h2", &[]),
                ("h3", &[]),
                ("h4", &[]),
                ("h5", &[]),
                ("h6", &[]),
            ]),
            global_attributes: set(&["title"]),
            url_schemes: set(&["http", "https", "mailto"]),
            classes: BTreeMap::new(),
            links: LinkPolicy::default(),
            heading_ids: false,
            id_prefix: default_id_prefix(),
            images: ImagePolicy::default(),
        }
    }

    /// [`Policy::basic`] plus images, tables, figures, definition lists, disclosure
    /// widgets and the remaining inline phrasing elements, with heading anchors.
    pub fn rich() -> Self {
        let mut policy = Self::basic();
        policy.elements.extend(elements(&[
            (
                "img",
                &["src", "srcset", "alt", "width", "height", "loading"],
            ),
            ("figure", &[]),
            ("figcaption", &[]),
            ("table", &[]),
            ("caption", &[]),
            ("thead", &[]),
            ("tbody", &[]),
            ("tfoot", &[]),
            ("tr", &[]),
            ("th", &["colspan", "rowspan", "scope", "abbr"]),
            ("td", &["colspan", "rowspan"]),
            ("colgroup", &["span"]),
            ("col", &["span"]),
            ("ol", &["start", "reversed", "type"]),
            ("li", &["value"]),
            ("hr", &[]),
            ("b", &[]),
            ("i", &[]),
            ("u", &[]),
            ("s", &[]),
            ("del", &["cite", "datetime"]),
            ("ins", &["cite", "datetime"]),
            ("mark", &[]),
            ("small", &[]),
            ("sub", &[]),
            ("sup", &[]),
            ("kbd", &[]),
            ("samp", &[]),
            ("var", &[]),
            ("abbr", &[]),
            ("dfn", &[]),
            ("cite", &[]),
            ("q", &["cite"]),
            ("time", &["datetime"]),
            ("span", &[]),
            ("div", &[]),
            ("dl", &[]),
            ("dt", &[]),
            ("dd", &[]),
            ("details", &["open"]),
            ("summary", &[]),
            ("ruby", &[]),
            ("rt", &[]),
            ("rp", &[]),
            ("bdi", &[]),
            ("bdo", &[]),
            ("wbr", &[]),
        ]));
        policy.global_attributes = set(&["title", "lang", "dir"]);
        policy.url_schemes = set(&["http", "https", "mailto", "tel"]);
        policy.links.allow_target_blank = true;
        policy.heading_ids = true;
        policy
    }

    /// Refuses anything outside the reviewed universe, an invalid id prefix, and table
    /// parts without the parts the parser inserts around them.
    pub fn validate(&self) -> Result<(), TextError> {
        let invalid = |message: Message| Err(TextError::InvalidFormat(message));
        for (element, attrs) in &self.elements {
            let Some((_, allowed)) = ELEMENT_UNIVERSE.iter().find(|(e, _)| e == element) else {
                return invalid(msg!("text-policy-element", element = element.as_str()));
            };
            for attr in attrs {
                if !allowed.contains(&attr.as_str()) {
                    return invalid(msg!(
                        "text-policy-attribute-on",
                        attr = attr.as_str(),
                        element = element.as_str()
                    ));
                }
            }
        }
        for attr in &self.global_attributes {
            if !GLOBAL_ATTRIBUTE_UNIVERSE.contains(&attr.as_str()) {
                return invalid(msg!("text-policy-attribute-global", attr = attr.as_str()));
            }
        }
        for scheme in &self.url_schemes {
            if !SCHEME_UNIVERSE.contains(&scheme.as_str()) {
                return invalid(msg!("text-policy-scheme", scheme = scheme.as_str()));
            }
        }
        for (element, classes) in &self.classes {
            if !self.elements.contains_key(element) {
                return invalid(msg!(
                    "text-policy-classes-element",
                    element = element.as_str()
                ));
            }
            for class in classes {
                if !is_class_name(class) {
                    return invalid(msg!("text-policy-class-name", class = class.as_str()));
                }
            }
        }
        if !is_id_prefix(&self.id_prefix) {
            return invalid(msg!("text-policy-id-prefix"));
        }
        if self.images.max_dimension == 0 || self.images.max_dimension > MAX_IMAGE_DIMENSION {
            return invalid(msg!(
                "text-policy-image-dimension",
                max = MAX_IMAGE_DIMENSION
            ));
        }
        for host in &self.images.hosts {
            if !is_image_host(host) {
                return invalid(msg!("text-policy-image-host", host = host.as_str()));
            }
        }
        for (element, needs) in IMPLIED {
            if self.elements.contains_key(*element) {
                for need in *needs {
                    if !self.elements.contains_key(*need) {
                        return invalid(msg!(
                            "text-policy-implied",
                            element = *element,
                            need = *need
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// What `self` allows that `before` did not, one sentence each: elements, attributes,
    /// URL schemes, classes, image hosts and sizes, and link handling. Empty when `self`
    /// is at most as permissive as `before` (the id prefix may change either way: every
    /// prefix is safe).
    pub fn widening(&self, before: &Policy) -> Vec<String> {
        let mut wider = Vec::new();
        for (element, attrs) in &self.elements {
            match before.elements.get(element) {
                None => wider.push(format!("allows the element `{element}`")),
                Some(old) => {
                    for attr in attrs.difference(old) {
                        wider.push(format!("allows `{attr}` on `{element}`"));
                    }
                }
            }
        }
        for attr in self.global_attributes.difference(&before.global_attributes) {
            wider.push(format!("allows `{attr}` on every element"));
        }
        for scheme in self.url_schemes.difference(&before.url_schemes) {
            wider.push(format!("allows `{scheme}:` URLs"));
        }
        for (element, classes) in &self.classes {
            let old = before.classes.get(element);
            for class in classes {
                if !old.is_some_and(|old| old.contains(class)) {
                    wider.push(format!("allows the class `{class}` on `{element}`"));
                }
            }
        }
        if !self.links.nofollow && before.links.nofollow {
            wider.push("links to other sites no longer carry `nofollow`".to_owned());
        }
        if self.links.allow_target_blank && !before.links.allow_target_blank {
            wider.push("links may open a new window".to_owned());
        }
        if self.links.allow_relative && !before.links.allow_relative {
            wider.push("allows relative URLs".to_owned());
        }
        if self.heading_ids && !before.heading_ids {
            wider.push("keeps heading anchors".to_owned());
        }
        for host in self.images.hosts.difference(&before.images.hosts) {
            wider.push(format!("allows images from `{host}`"));
        }
        if self.images.max_dimension > before.images.max_dimension {
            wider.push(format!(
                "allows images up to {} pixels",
                self.images.max_dimension
            ));
        }
        wider
    }

    /// Whether this policy keeps nothing [`Policy::basic`] does not (the formats everyone
    /// who writes may be offered by default).
    pub fn within_basic(&self) -> bool {
        self.widening(&Policy::basic()).is_empty()
    }

    pub(crate) fn allows_element(&self, local: &str) -> bool {
        self.elements.contains_key(local)
    }

    /// The attributes element `local` keeps of `attrs`, cleaned, in their original order,
    /// followed by the attributes this policy forces (`rel` on links, for the `place` they are in).
    pub(crate) fn clean_attributes(
        &self,
        place: &LinkPlace,
        local: &str,
        attrs: &[Attribute],
    ) -> Vec<Attribute> {
        let mut kept = Vec::new();
        let allowed = self.elements.get(local);
        let is_link = local == "a";
        let is_image = local == "img";
        for attr in attrs {
            if attr.name.prefix.is_some() || !attr.name.ns.is_empty() {
                continue;
            }
            let name = &*attr.name.local;
            let value = &*attr.value;
            let cleaned = match name {
                "class" => self.clean_classes(local, value),
                "id" => self.clean_id(local, value),
                "target" if is_link => self.clean_target(value),
                // Forced below, whatever the author wrote.
                "loading" | "referrerpolicy" if is_image => None,
                _ if allowed.is_some_and(|a| a.contains(name))
                    || self.global_attributes.contains(name) =>
                {
                    self.clean_value(local, name, value)
                }
                _ => None,
            };
            if let Some(value) = cleaned
                && !kept.iter().any(|a: &Attribute| &*a.name.local == name)
            {
                kept.push(attribute(name, &value));
            }
        }
        if is_link {
            let href = kept.iter().find(|a| &*a.name.local == "href");
            let rel = place.rel(&self.links, href.map(|a| &*a.value));
            kept.push(attribute("rel", rel));
        }
        if is_image {
            kept.push(attribute("loading", "lazy"));
            kept.push(attribute("referrerpolicy", "no-referrer"));
        }
        kept
    }

    /// Whether a cleaned image URL may be loaded: a same-site relative URL (never a
    /// network-path reference such as `//host/x` or `\\host/x`, which browsers resolve to
    /// another host), or `https://<host>/...` with the host in [`ImagePolicy::hosts`] and
    /// no user information.
    fn image_url_allowed(&self, url: &str) -> bool {
        if has_scheme(url) {
            let Some(rest) = url.strip_prefix("https://") else {
                return false;
            };
            let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
            if authority.contains('@') {
                return false;
            }
            return self.images.hosts.contains(&authority.to_ascii_lowercase());
        }
        !is_network_path(url) && self.links.allow_relative
    }

    fn clean_classes(&self, local: &str, value: &str) -> Option<String> {
        let allowed = self.classes.get(local)?;
        let mut kept: Vec<&str> = Vec::new();
        for class in value.split_ascii_whitespace() {
            if allowed.contains(class) && !kept.contains(&class) {
                kept.push(class);
            }
        }
        (!kept.is_empty()).then(|| kept.join(" "))
    }

    fn clean_id(&self, local: &str, value: &str) -> Option<String> {
        if !self.heading_ids || !HEADINGS.contains(&local) {
            return None;
        }
        let rest = value.strip_prefix(&self.id_prefix).unwrap_or(value);
        let slug = slug(rest, MAX_ID_LEN);
        (!slug.is_empty()).then(|| format!("{}{slug}", self.id_prefix))
    }

    fn clean_target(&self, value: &str) -> Option<String> {
        (self.links.allow_target_blank && value.trim().eq_ignore_ascii_case("_blank"))
            .then(|| "_blank".to_owned())
    }

    fn clean_url(&self, value: &str) -> Option<String> {
        let url = clean_url(value, &self.url_schemes)?;
        if !self.links.allow_relative && !has_scheme(&url) {
            return None;
        }
        Some(url)
    }

    fn clean_value(&self, local: &str, name: &str, value: &str) -> Option<String> {
        let trimmed = value.trim_matches(|c: char| c.is_ascii_whitespace());
        match name {
            "src" if local == "img" => self
                .clean_url(value)
                .filter(|url| self.image_url_allowed(url)),
            _ if URL_ATTRIBUTES.contains(&name) => self.clean_url(value),
            "srcset" => {
                let srcset = clean_srcset(value, &self.url_schemes)?;
                if !self.links.allow_relative
                    && srcset.split(", ").any(|candidate| !has_scheme(candidate))
                {
                    return None;
                }
                if local == "img"
                    && !srcset.split(", ").all(|candidate| {
                        let url = candidate.split(' ').next().unwrap_or_default();
                        self.image_url_allowed(url)
                    })
                {
                    return None;
                }
                Some(srcset)
            }
            "width" | "height" if local == "img" => number(trimmed, false).filter(|size| {
                size.parse::<u32>()
                    .is_ok_and(|size| size <= self.images.max_dimension)
            }),
            "dir" => one_of(trimmed, &["ltr", "rtl", "auto"]),
            "lang" => (!trimmed.is_empty()
                && trimmed.len() <= 35
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .then(|| trimmed.to_owned()),
            "width" | "height" | "colspan" | "rowspan" | "span" => number(trimmed, false),
            "start" | "value" => number(trimmed, true),
            "reversed" | "open" => Some(String::new()),
            "type" if local == "ol" => ["1", "a", "A", "i", "I"]
                .into_iter()
                .find(|t| *t == trimmed)
                .map(str::to_owned),
            "scope" => one_of(trimmed, &["row", "col", "rowgroup", "colgroup"]),
            "loading" => one_of(trimmed, &["lazy", "eager"]),
            "datetime" => (!trimmed.is_empty()
                && trimmed.len() <= 64
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" :+-.TZ".contains(&b)))
            .then(|| trimmed.to_owned()),
            // Free text (`title`, `alt`, `abbr`): the serializer escapes it.
            _ => Some(value.to_owned()),
        }
    }
}

/// Whether a cleaned URL starts with a scheme.
/// Whether `url` names another host without a scheme: `//host/x` or `\\\\host/x`.
fn is_network_path(url: &str) -> bool {
    let mut chars = url.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('/' | '\\'), Some('/' | '\\'))
    )
}

fn has_scheme(url: &str) -> bool {
    url.find([':', '/', '?', '#'])
        .is_some_and(|at| url[at..].starts_with(':'))
}

fn one_of(value: &str, allowed: &[&str]) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    allowed.contains(&lower.as_str()).then_some(lower)
}

/// A small non-negative (or, with `signed`, possibly negative) integer, canonical.
fn number(value: &str, signed: bool) -> Option<String> {
    let digits = if signed {
        value.strip_prefix('-').unwrap_or(value)
    } else {
        value
    };
    if digits.is_empty() || digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let parsed: i64 = value.parse().ok()?;
    Some(parsed.to_string())
}

/// Longest id (after the prefix) a heading keeps.
pub(crate) const MAX_ID_LEN: usize = 80;

/// `[a-z0-9-]` text from `text`: ASCII letters lower-cased, every other run of
/// characters a single `-`, at most `max` characters, no leading or trailing `-`.
pub(crate) fn slug(text: &str, max: usize) -> String {
    slug_of(text.chars(), max)
}

/// [`slug`] of a text given character by character; reads no more of it than it needs.
pub(crate) fn slug_of(text: impl Iterator<Item = char>, max: usize) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text {
        if c.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c.to_ascii_lowercase());
            if out.len() >= max {
                break;
            }
        } else {
            dash = true;
        }
    }
    out
}

fn is_class_name(class: &str) -> bool {
    let mut chars = class.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && class.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_id_prefix(prefix: &str) -> bool {
    let Some(body) = prefix.strip_suffix('-') else {
        return false;
    };
    let mut chars = body.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && body.len() <= 16
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_policies_are_valid_and_nested() {
        for policy in [Policy::plain(), Policy::basic(), Policy::rich()] {
            assert_eq!(policy.validate(), Ok(()));
        }
        for element in Policy::basic().elements.keys() {
            assert!(Policy::rich().allows_element(element));
        }
    }

    #[test]
    fn the_universe_excludes_every_script_capable_element() {
        for (element, attrs) in ELEMENT_UNIVERSE {
            assert!(!DROPPED_WITH_CONTENT.contains(element), "{element}");
            for attr in *attrs {
                assert!(!attr.starts_with("on"), "{element} {attr}");
                assert!(
                    ![
                        "style",
                        "id",
                        "name",
                        "class",
                        "rel",
                        "target",
                        "formaction",
                        "action"
                    ]
                    .contains(attr)
                );
            }
        }
        for scheme in SCHEME_UNIVERSE {
            assert!(!["javascript", "vbscript", "data", "file"].contains(scheme));
        }
    }

    #[test]
    fn refuses_configuration_outside_the_universe() {
        type Change = Box<dyn Fn(&mut Policy)>;
        let cases: Vec<Change> = vec![
            Box::new(|p| {
                p.elements.insert("script".into(), BTreeSet::new());
            }),
            Box::new(|p| {
                p.elements.insert("svg".into(), BTreeSet::new());
            }),
            Box::new(|p| {
                p.elements.insert("a".into(), set(&["href", "onclick"]));
            }),
            Box::new(|p| {
                p.elements.insert("p".into(), set(&["style"]));
            }),
            Box::new(|p| {
                p.global_attributes.insert("id".into());
            }),
            Box::new(|p| {
                p.url_schemes.insert("javascript".into());
            }),
            Box::new(|p| {
                p.url_schemes.insert("data".into());
            }),
            Box::new(|p| {
                p.classes.insert("table".into(), set(&["x"]));
            }),
            Box::new(|p| {
                p.classes.insert("p".into(), set(&["a b"]));
            }),
            Box::new(|p| p.id_prefix = "location".into()),
            Box::new(|p| p.id_prefix = "-".into()),
            Box::new(|p| p.id_prefix = "Top-".into()),
            Box::new(|p| {
                p.elements.insert("table".into(), BTreeSet::new());
            }),
        ];
        for (i, case) in cases.iter().enumerate() {
            let mut policy = Policy::basic();
            case(&mut policy);
            assert!(
                matches!(policy.validate(), Err(TextError::InvalidFormat(_))),
                "case {i}"
            );
        }
    }

    #[test]
    fn cleans_attribute_values() {
        let policy = Policy::rich();
        let attrs = |pairs: &[(&str, &str)]| -> Vec<Attribute> {
            pairs.iter().map(|(n, v)| attribute(n, v)).collect()
        };
        let names = |cleaned: Vec<Attribute>| -> Vec<(String, String)> {
            cleaned
                .into_iter()
                .map(|a| (a.name.local.to_string(), a.value.to_string()))
                .collect()
        };
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "a",
                &attrs(&[
                    ("href", "https://x.test"),
                    ("rel", "opener"),
                    ("target", "_BLANK"),
                    ("onclick", "x")
                ])
            )),
            vec![
                ("href".into(), "https://x.test".into()),
                ("target".into(), "_blank".into()),
                ("rel".into(), "noopener noreferrer nofollow".into()),
            ]
        );
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "td",
                &attrs(&[
                    ("colspan", " 02 "),
                    ("rowspan", "x"),
                    ("dir", "RTL"),
                    ("lang", "en-GB"),
                    ("lang", "fr")
                ])
            )),
            vec![
                ("colspan".into(), "2".into()),
                ("dir".into(), "rtl".into()),
                ("lang".into(), "en-GB".into()),
            ]
        );
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "h2",
                &attrs(&[("id", "Intro Part")])
            )),
            vec![("id".into(), "text-intro-part".into())]
        );
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "h2",
                &attrs(&[("id", "text-intro")])
            )),
            vec![("id".into(), "text-intro".into())]
        );
        assert!(
            policy
                .clean_attributes(
                    &LinkPlace::default(),
                    "p",
                    &attrs(&[("id", "location"), ("name", "x"), ("style", "x")])
                )
                .is_empty()
        );
        assert!(
            policy
                .clean_attributes(&LinkPlace::default(), "h2", &attrs(&[("id", "!!!")]))
                .is_empty()
        );
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "ol",
                &attrs(&[("start", "-3"), ("reversed", "yes"), ("type", "x")])
            )),
            vec![
                ("start".into(), "-3".into()),
                ("reversed".into(), String::new())
            ]
        );
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "time",
                &attrs(&[("datetime", "2026-01-01T10:00Z"), ("title", "<b>\"")])
            )),
            vec![
                ("datetime".into(), "2026-01-01T10:00Z".into()),
                ("title".into(), "<b>\"".into()),
            ]
        );
        assert!(
            policy
                .clean_attributes(
                    &LinkPlace::default(),
                    "time",
                    &attrs(&[("datetime", "<x>")])
                )
                .is_empty()
        );
        // Only what every image is given whatever its author wrote (eighth review Y13).
        assert_eq!(
            names(policy.clean_attributes(
                &LinkPlace::default(),
                "img",
                &attrs(&[("loading", "soon"), ("width", "1e3")])
            )),
            vec![
                ("loading".into(), "lazy".into()),
                ("referrerpolicy".into(), "no-referrer".into()),
            ]
        );
    }

    #[test]
    fn classes_come_only_from_the_allow_list() {
        let mut policy = Policy::basic();
        policy
            .classes
            .insert("code".into(), set(&["language-rust", "hl"]));
        assert_eq!(policy.validate(), Ok(()));
        let cleaned = policy.clean_attributes(
            &LinkPlace::default(),
            "code",
            &[attribute("class", "evil language-rust  hl language-rust")],
        );
        assert_eq!(&*cleaned[0].value, "language-rust hl");
        assert!(
            policy
                .clean_attributes(&LinkPlace::default(), "pre", &[attribute("class", "hl")])
                .is_empty()
        );
        assert!(
            policy
                .clean_attributes(&LinkPlace::default(), "code", &[attribute("class", "evil")])
                .is_empty()
        );
    }

    #[test]
    fn links_without_relative_urls_or_target() {
        let mut policy = Policy::basic();
        policy.links = LinkPolicy {
            nofollow: false,
            allow_target_blank: false,
            allow_relative: false,
        };
        let cleaned = policy.clean_attributes(
            &LinkPlace::default(),
            "a",
            &[
                attribute("href", "/relative"),
                attribute("target", "_blank"),
            ],
        );
        assert_eq!(cleaned.len(), 1);
        assert_eq!(&*cleaned[0].value, "noopener noreferrer");
        let mut rich = Policy::rich();
        rich.links.allow_relative = false;
        rich.images.hosts.insert("a.test".into());
        let has_srcset =
            |cleaned: Vec<Attribute>| cleaned.iter().any(|a| &*a.name.local == "srcset");
        assert!(!has_srcset(rich.clean_attributes(
            &LinkPlace::default(),
            "img",
            &[attribute("srcset", "https://a.test/a 1x, b 2x")]
        )));
        assert!(has_srcset(rich.clean_attributes(
            &LinkPlace::default(),
            "img",
            &[attribute("srcset", "https://a.test/a 1x")]
        )));
    }

    #[test]
    fn only_links_that_leave_the_site_are_not_to_be_followed() {
        let place = |by_visitor| LinkPlace {
            origin: origin_of("https://site.example"),
            by_visitor,
        };
        let mut lax = Policy::rich();
        lax.links.nofollow = false;
        let rel = |policy: &Policy, place: &LinkPlace, href: &str| {
            let cleaned = policy.clean_attributes(place, "a", &[attribute("href", href)]);
            assert!(cleaned.iter().any(|a| &*a.name.local == "href"), "{href}");
            cleaned.last().map(|a| a.value.to_string())
        };
        for own in [
            "/about",
            "about.html",
            "?page=2",
            "#top",
            "https://site.example",
            "https://site.example/a?b=//other.example",
            "HTTPS://SITE.Example:443/a",
            "https://site.example\\a",
        ] {
            for by_visitor in [false, true] {
                let rel = rel(&Policy::rich(), &place(by_visitor), own);
                assert_eq!(rel.as_deref(), Some(REL), "{own}");
            }
        }
        for away in [
            "https://other.example/",
            "http://site.example/",
            "https://site.example:444/",
            "https://site.example.other.example/",
            "https://site.example@other.example/",
            "https:/other.example",
            "https:other.example",
            "//other.example/a",
            "//site.example/a",
            "/\\other.example/a",
            "\\\\other.example/a",
            " /\t/other.example",
        ] {
            let of = |policy: &Policy, by_visitor| rel(policy, &place(by_visitor), away);
            let strict = of(&Policy::rich(), false);
            assert_eq!(
                strict.as_deref(),
                Some("noopener noreferrer nofollow"),
                "{away}"
            );
            assert_eq!(of(&lax, false).as_deref(), Some(REL), "{away}");
            for policy in [&Policy::rich(), &lax] {
                assert_eq!(of(policy, true).as_deref(), Some(VISITOR_REL), "{away}");
            }
        }
        // Where the site's own address is not known, no full address is its.
        let unknown = rel(
            &Policy::rich(),
            &LinkPlace::default(),
            "https://site.example/",
        );
        assert_eq!(unknown.as_deref(), Some("noopener noreferrer nofollow"));
    }

    #[test]
    fn images_come_from_the_site_or_listed_https_hosts() {
        let mut policy = Policy::rich();
        policy.images.hosts.insert("img.example.org".into());
        policy.images.hosts.insert("cdn.example.org:8443".into());
        assert_eq!(policy.validate(), Ok(()));
        let src = |value: &str| -> Option<String> {
            policy
                .clean_attributes(&LinkPlace::default(), "img", &[attribute("src", value)])
                .into_iter()
                .find(|a| &*a.name.local == "src")
                .map(|a| a.value.to_string())
        };
        for kept in [
            "/media/a.png",
            "a.png",
            "../a.png",
            "?x=1",
            "https://img.example.org/a.png",
            "HTTPS://IMG.EXAMPLE.ORG/a.png",
            "https://cdn.example.org:8443/a.png",
        ] {
            assert!(src(kept).is_some(), "{kept}");
        }
        for refused in [
            "https://elsewhere.example/a.png",
            "http://img.example.org/a.png",
            "//img.example.org/a.png",
            "//elsewhere.example/a.png",
            "\\\\elsewhere.example/a.png",
            "/\\elsewhere.example/a.png",
            "\\/elsewhere.example/a.png",
            "https:/elsewhere.example/a.png",
            "https:\\\\elsewhere.example/a.png",
            "https:elsewhere.example/a.png",
            "https://img.example.org@elsewhere.example/a.png",
            "https://img.example.org.evil.example/a.png",
            "https://cdn.example.org/a.png",
            "mailto:a@example.org",
            "javascript:alert(1)",
        ] {
            assert_eq!(src(refused), None, "{refused}");
        }
        let srcset = |value: &str| {
            policy
                .clean_attributes(&LinkPlace::default(), "img", &[attribute("srcset", value)])
                .into_iter()
                .any(|a| &*a.name.local == "srcset")
        };
        assert!(srcset("a.png 1x, https://img.example.org/b.png 2x"));
        assert!(!srcset("a.png 1x, https://elsewhere.example/b.png 2x"));
        assert!(!srcset("//elsewhere.example/b.png 2x"));
        // Without hosts: the site's own images only.
        let rich = Policy::rich();
        assert!(
            rich.clean_attributes(
                &LinkPlace::default(),
                "img",
                &[attribute("src", "https://img.example.org/a.png")]
            )
            .iter()
            .all(|a| &*a.name.local != "src")
        );
    }

    #[test]
    fn images_are_lazy_without_referrer_and_bounded() {
        let policy = Policy::rich();
        let cleaned = policy.clean_attributes(
            &LinkPlace::default(),
            "img",
            &[
                attribute("src", "a.png"),
                attribute("loading", "eager"),
                attribute("referrerpolicy", "unsafe-url"),
                attribute("width", "999999"),
                attribute("height", "2000"),
            ],
        );
        let pairs: Vec<(String, String)> = cleaned
            .into_iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("src".into(), "a.png".into()),
                ("height".into(), "2000".into()),
                ("loading".into(), "lazy".into()),
                ("referrerpolicy".into(), "no-referrer".into()),
            ]
        );
        let mut small = Policy::rich();
        small.images.max_dimension = 100;
        assert!(
            small
                .clean_attributes(&LinkPlace::default(), "img", &[attribute("width", "101")])
                .iter()
                .all(|a| &*a.name.local != "width")
        );
    }

    #[test]
    fn image_policy_is_validated() {
        for bad in [
            "Img.example",
            "a..b",
            "-a.b",
            "a.b:0",
            "a.b:99999",
            "a b",
            "",
            "a.b:",
        ] {
            assert!(!is_image_host(bad), "{bad}");
            let mut policy = Policy::rich();
            policy.images.hosts.insert(bad.into());
            assert!(policy.validate().is_err(), "{bad}");
        }
        for good in ["img.example.org", "localhost:8080", "a-b.c"] {
            assert!(is_image_host(good), "{good}");
        }
        let mut policy = Policy::rich();
        policy.images.max_dimension = 0;
        assert!(policy.validate().is_err());
        policy.images.max_dimension = MAX_IMAGE_DIMENSION + 1;
        assert!(policy.validate().is_err());
    }

    #[test]
    fn widening_lists_what_a_change_adds() {
        let basic = Policy::basic();
        assert!(basic.widening(&basic).is_empty());
        assert!(basic.within_basic());
        assert!(Policy::plain().within_basic());
        assert!(!Policy::rich().within_basic());
        let rich = Policy::rich();
        let added = rich.widening(&basic);
        assert!(added.iter().any(|w| w.contains("`img`")), "{added:?}");
        assert!(rich.widening(&rich).is_empty());
        // Narrowing is not widening.
        assert!(basic.widening(&rich).is_empty());
        let mut wider = Policy::basic();
        wider
            .elements
            .get_mut("a")
            .expect("a")
            .insert("href".into());
        wider.global_attributes.insert("lang".into());
        wider.url_schemes.insert("tel".into());
        wider.classes.insert("code".into(), set(&["hl"]));
        wider.links = LinkPolicy {
            nofollow: false,
            allow_target_blank: true,
            allow_relative: true,
        };
        wider.heading_ids = true;
        wider.images.hosts.insert("img.example.org".into());
        wider.images.max_dimension = 4000;
        let mut strict = Policy::basic();
        strict.links.allow_relative = false;
        let found = wider.widening(&strict);
        for needle in [
            "`lang`",
            "`tel:`",
            "`hl`",
            "nofollow",
            "new window",
            "relative",
            "anchors",
            "img.example.org",
            "4000",
        ] {
            assert!(
                found.iter().any(|w| w.contains(needle)),
                "{needle}: {found:?}"
            );
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("  Hello, World! ", 64), "hello-world");
        assert_eq!(slug("Ünïcode only", 64), "n-code-only");
        assert_eq!(slug("!!!", 64), "");
        assert_eq!(slug(&"a".repeat(100), 64).len(), 64);
        assert_eq!(number("0007", false).as_deref(), Some("7"));
        assert_eq!(number("-", true), None);
    }

    #[test]
    fn round_trips_through_configuration() {
        let policy = Policy::rich();
        let yaml = serde_yaml_ng::to_string(&policy).expect("yaml");
        let back: Policy = serde_yaml_ng::from_str(&yaml).expect("parsed");
        assert_eq!(back, policy);
        let minimal: Policy =
            serde_json::from_str(r#"{"elements": {"p": []}, "url_schemes": ["https"]}"#)
                .expect("parsed");
        assert_eq!(minimal.id_prefix, "text-");
        assert!(minimal.links.nofollow);
        assert!(
            serde_json::from_str::<Policy>(r#"{"elements": {}, "url_schemes": [], "unknown": 1}"#)
                .is_err()
        );
    }
}
