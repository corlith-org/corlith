//! Feeds of a listing's page: Atom 1.0 and RSS 2.0 documents.
//!
//! A feed carries only an entry's title, address, times and byline — never field values — and the
//! kernel builds it from what a visitor who is not signed in may view. Every text and address
//! is escaped (and characters XML cannot hold are dropped) by the one escaper the sitemap
//! uses.

use chrono::{DateTime, Utc};
use corlith_paths::sitemap::escape;

/// The most entries a feed carries.
pub const MAX_ENTRIES: usize = 50;

/// One entry: an item as a visitor who is not signed in sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub title: String,
    /// Its absolute address (also the entry's id).
    pub url: String,
    pub published: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    /// The public name of its author, where the site shows bylines.
    pub author: Option<String>,
}

/// What a feed is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub title: String,
    pub description: String,
    /// The absolute address of the listing's page.
    pub page_url: String,
    /// The absolute address of the feed itself.
    pub feed_url: String,
    /// The page's language.
    pub language: String,
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

/// The latest change among `entries` (the epoch when there is none).
fn latest(entries: &[Entry]) -> DateTime<Utc> {
    entries
        .iter()
        .map(|entry| entry.updated)
        .max()
        .unwrap_or(DateTime::UNIX_EPOCH)
}

/// An Atom 1.0 document.
pub fn atom(channel: &Channel, entries: &[Entry]) -> String {
    let mut out = format!(
        "{HEAD}<feed xmlns=\"http://www.w3.org/2005/Atom\" xml:lang=\"{}\">\n",
        escape(&channel.language)
    );
    out.push_str(&format!(
        "  <title>{}</title>\n  <id>{}</id>\n  <link rel=\"self\" href=\"{}\"/>\n  <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n  <updated>{}</updated>\n",
        escape(&channel.title),
        escape(&channel.page_url),
        escape(&channel.feed_url),
        escape(&channel.page_url),
        latest(entries).to_rfc3339(),
    ));
    if !channel.description.is_empty() {
        out.push_str(&format!(
            "  <subtitle>{}</subtitle>\n",
            escape(&channel.description)
        ));
    }
    // Atom asks for an author of every entry or one of the feed.
    for entry in entries.iter().take(MAX_ENTRIES) {
        let author = entry.author.as_ref().map_or_else(String::new, |name| {
            format!("    <author><name>{}</name></author>\n", escape(name))
        });
        out.push_str(&format!(
            "  <entry>\n    <title>{}</title>\n    <id>{}</id>\n    <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n    <published>{}</published>\n    <updated>{}</updated>\n{author}  </entry>\n",
            escape(&entry.title),
            escape(&entry.url),
            escape(&entry.url),
            entry.published.to_rfc3339(),
            entry.updated.to_rfc3339(),
        ));
    }
    out.push_str("</feed>\n");
    out
}

/// An RSS 2.0 document.
pub fn rss(channel: &Channel, entries: &[Entry]) -> String {
    let mut out = format!(
        "{HEAD}<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<channel>\n"
    );
    out.push_str(&format!(
        "  <title>{}</title>\n  <link>{}</link>\n  <description>{}</description>\n  <language>{}</language>\n  <atom:link rel=\"self\" type=\"application/rss+xml\" href=\"{}\"/>\n  <lastBuildDate>{}</lastBuildDate>\n",
        escape(&channel.title),
        escape(&channel.page_url),
        escape(&channel.description),
        escape(&channel.language),
        escape(&channel.feed_url),
        latest(entries).to_rfc2822(),
    ));
    for entry in entries.iter().take(MAX_ENTRIES) {
        let author = entry.author.as_ref().map_or_else(String::new, |name| {
            format!("    <dc:creator>{}</dc:creator>\n", escape(name))
        });
        out.push_str(&format!(
            "  <item>\n    <title>{}</title>\n    <link>{}</link>\n    <guid isPermaLink=\"true\">{}</guid>\n    <pubDate>{}</pubDate>\n{author}  </item>\n",
            escape(&entry.title),
            escape(&entry.url),
            escape(&entry.url),
            entry.published.to_rfc2822(),
        ));
    }
    out.push_str("</channel>\n</rss>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel() -> Channel {
        Channel {
            title: "News & <views>".to_owned(),
            description: "All \"the\" news".to_owned(),
            page_url: "https://example.org/news".to_owned(),
            feed_url: "https://example.org/news/feed".to_owned(),
            language: "en".to_owned(),
        }
    }

    fn entry(title: &str) -> Entry {
        let at = DateTime::from_timestamp(1_700_000_000, 0).expect("time");
        Entry {
            title: title.to_owned(),
            url: "https://example.org/a?b=1&c=2".to_owned(),
            published: at,
            updated: at,
            author: None,
        }
    }

    #[test]
    fn every_text_is_escaped() {
        let hostile = entry("</title><script>alert(1)</script>\u{0}\u{1b}");
        for document in [
            atom(&channel(), std::slice::from_ref(&hostile)),
            rss(&channel(), std::slice::from_ref(&hostile)),
        ] {
            assert!(!document.contains("<script>"), "{document}");
            assert!(!document.contains('\u{0}') && !document.contains('\u{1b}'));
            assert!(document.contains("&lt;script&gt;"), "{document}");
            assert!(document.contains("?b=1&amp;c=2"), "{document}");
            assert!(document.contains("News &amp; &lt;views&gt;"), "{document}");
        }
    }

    #[test]
    fn an_author_is_written_escaped_and_only_where_there_is_one() {
        let mut signed = entry("a");
        signed.author = Some("Ada <l>".to_owned());
        let atom = atom(&channel(), &[signed.clone(), entry("b")]);
        assert_eq!(
            atom.matches("<author><name>Ada &lt;l&gt;</name></author>")
                .count(),
            1
        );
        assert_eq!(atom.matches("<author>").count(), 1);
        let rss = rss(&channel(), &[signed]);
        assert!(
            rss.contains("<dc:creator>Ada &lt;l&gt;</dc:creator>"),
            "{rss}"
        );
    }

    #[test]
    fn feeds_are_bounded_and_dated() {
        let many: Vec<Entry> = (0..MAX_ENTRIES + 5)
            .map(|i| entry(&format!("{i}")))
            .collect();
        let document = atom(&channel(), &many);
        assert_eq!(document.matches("<entry>").count(), MAX_ENTRIES);
        assert!(document.contains("<updated>2023-11-14T22:13:20+00:00</updated>"));
        let document = rss(&channel(), &many);
        assert_eq!(document.matches("<item>").count(), MAX_ENTRIES);
        assert!(document.contains("<pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate>"));
        // An empty feed is still a feed.
        assert!(atom(&channel(), &[]).contains("<updated>1970-01-01T00:00:00+00:00</updated>"));
    }
}
