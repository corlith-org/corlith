//! `sitemap.xml` (the sitemaps protocol): an index of pages of at most [`MAX_URLS`] URLs.
//!
//! Every URL and date is written through [`escape`], which escapes the five XML special
//! characters and drops characters XML 1.0 cannot hold, so no title, alias or base URL can
//! add elements to the document. Locations are absolute URLs the caller builds from the
//! site's configured base URL (never from the request's `Host`).

use chrono::{DateTime, SecondsFormat, Utc};

/// Most URLs in one sitemap page (the protocol's limit).
pub const MAX_URLS: usize = 50_000;

/// One URL of a sitemap page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// An absolute `http`/`https` URL.
    pub loc: String,
    pub last_modified: Option<DateTime<Utc>>,
}

/// Whether XML 1.0 can hold `c`.
fn xml_char(c: char) -> bool {
    matches!(u32::from(c), 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

/// `text` as XML character data or attribute value.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|c| xml_char(*c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const NAMESPACE: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

fn date(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// One sitemap page (`<urlset>`); entries beyond [`MAX_URLS`] are not written.
pub fn urlset(entries: &[Entry]) -> String {
    let mut out = format!("{HEAD}<urlset xmlns=\"{NAMESPACE}\">\n");
    for entry in entries.iter().take(MAX_URLS) {
        out.push_str("  <url><loc>");
        out.push_str(&escape(&entry.loc));
        out.push_str("</loc>");
        if let Some(at) = &entry.last_modified {
            out.push_str("<lastmod>");
            out.push_str(&escape(&date(at)));
            out.push_str("</lastmod>");
        }
        out.push_str("</url>\n");
    }
    out.push_str("</urlset>\n");
    out
}

/// The sitemap index (`<sitemapindex>`) listing the page URLs `pages`.
pub fn index(pages: &[String]) -> String {
    let mut out = format!("{HEAD}<sitemapindex xmlns=\"{NAMESPACE}\">\n");
    for page in pages {
        out.push_str("  <sitemap><loc>");
        out.push_str(&escape(page));
        out.push_str("</loc></sitemap>\n");
    }
    out.push_str("</sitemapindex>\n");
    out
}

/// How many sitemap pages `total` URLs need (at least one).
pub fn pages_for(total: u64) -> u64 {
    total.div_ceil(MAX_URLS as u64).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_are_escaped() {
        let page = urlset(&[Entry {
            loc: "https://example.org/a?b=1&c=<script>\"'\u{0}\u{1b}".into(),
            last_modified: DateTime::from_timestamp(1_700_000_000, 0),
        }]);
        assert!(
            page.contains("<loc>https://example.org/a?b=1&amp;c=&lt;script&gt;&quot;&apos;</loc>")
        );
        assert!(page.contains("<lastmod>2023-11-14T22:13:20Z</lastmod>"));
        assert!(!page.contains("<script"));
        let index = index(&["https://example.org/sitemap/1.xml".into()]);
        assert!(index.contains("<sitemap><loc>https://example.org/sitemap/1.xml</loc></sitemap>"));
        assert_eq!(pages_for(0), 1);
        assert_eq!(pages_for(50_000), 1);
        assert_eq!(pages_for(50_001), 2);
    }
}
