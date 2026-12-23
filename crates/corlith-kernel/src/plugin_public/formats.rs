//! Calendars, feeds and files plugins answer with, written by the host.

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result};
use corlith_paths::sitemap::escape;
use corlith_plugin::services::{Calendar, Enclosure, Feed, FileReply, Podcast, PodcastOrder};

use crate::context::AppContext;

/// Longest line of a calendar, in bytes, without its line break (RFC 5545, 3.1).
const LINE_BYTES: usize = 75;

/// One content line, folded.
fn line(out: &mut String, name: &str, value: &str) {
    let mut room = LINE_BYTES;
    for c in name.chars().chain(":".chars()).chain(value.chars()) {
        if c.len_utf8() > room {
            out.push_str("\r\n ");
            room = LINE_BYTES - 1;
        }
        out.push(c);
        room -= c.len_utf8();
    }
    out.push_str("\r\n");
}

/// `text` as a TEXT value (RFC 5545, 3.3.11).
fn calendar_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | ';' | ',' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// `DTSTART` or `DTEND`: a moment (`…Z`) or a day.
fn moment(out: &mut String, name: &str, value: &str) {
    let plain: String = value.chars().filter(|c| !matches!(c, '-' | ':')).collect();
    if value.contains('T') {
        line(out, name, &plain);
    } else {
        line(out, &format!("{name};VALUE=DATE"), &plain);
    }
}

/// `calendar` as `text/calendar`; `origin` is the site's.
pub(super) fn calendar(
    calendar: &Calendar,
    origin: &str,
    plugin: &str,
    now: DateTime<Utc>,
) -> String {
    let host = origin.split("://").last().unwrap_or(origin);
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let mut out = String::new();
    line(&mut out, "BEGIN", "VCALENDAR");
    line(&mut out, "VERSION", "2.0");
    line(&mut out, "PRODID", "-//Corlith//Corlith//EN");
    line(&mut out, "X-WR-CALNAME", &calendar_text(&calendar.name));
    for event in &calendar.events {
        line(&mut out, "BEGIN", "VEVENT");
        let uid = format!("{}.{plugin}@{host}", event.id);
        line(&mut out, "UID", &calendar_text(&uid));
        line(&mut out, "DTSTAMP", &stamp);
        moment(&mut out, "DTSTART", &event.starts);
        if let Some(ends) = &event.ends {
            moment(&mut out, "DTEND", ends);
        }
        line(&mut out, "SUMMARY", &calendar_text(&event.title));
        for (name, value) in [
            ("DESCRIPTION", &event.description),
            ("LOCATION", &event.location),
        ] {
            if !value.is_empty() {
                line(&mut out, name, &calendar_text(value));
            }
        }
        if let Some(href) = &event.href {
            line(&mut out, "URL", &absolute(origin, href));
        }
        line(&mut out, "END", "VEVENT");
    }
    line(&mut out, "END", "VCALENDAR");
    out
}

fn absolute(origin: &str, href: &str) -> String {
    if href.starts_with('/') {
        format!("{origin}{href}")
    } else {
        href.to_owned()
    }
}

/// The file of an episode, with what podcast players show beside it.
fn enclosure(file: &Enclosure, origin: &str) -> String {
    let mut out = format!(
        "    <enclosure url=\"{}\" length=\"{}\" type=\"{}\"/>\n",
        escape(&absolute(origin, &file.src)),
        file.bytes,
        escape(&file.media_type),
    );
    for (name, number) in [
        ("duration", file.seconds),
        ("season", file.season),
        ("episode", file.episode),
    ] {
        if let Some(number) = number {
            out.push_str(&format!("    <itunes:{name}>{number}</itunes:{name}>\n"));
        }
    }
    if let Some(artwork) = &file.artwork {
        let artwork = escape(&absolute(origin, artwork));
        out.push_str(&format!("    <itunes:image href=\"{artwork}\"/>\n"));
    }
    out
}

/// What the channel of a podcast says beside the title, the link and the description.
fn show(podcast: &Podcast, origin: &str) -> String {
    let mut out = String::new();
    let mut tag = |name: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("  <{name}>{}</{name}>\n", escape(value)));
        }
    };
    tag("copyright", &podcast.copyright);
    tag("itunes:author", &podcast.author);
    if let Some(explicit) = podcast.explicit {
        tag("itunes:explicit", if explicit { "true" } else { "false" });
    }
    match podcast.order {
        Some(PodcastOrder::Episodic) => tag("itunes:type", "episodic"),
        Some(PodcastOrder::Serial) => tag("itunes:type", "serial"),
        None => {}
    }
    if let Some(image) = &podcast.image {
        let image = escape(&absolute(origin, image));
        out.push_str(&format!("  <itunes:image href=\"{image}\"/>\n"));
    }
    if let Some(owner) = &podcast.owner {
        out.push_str(&format!(
            "  <itunes:owner>\n    <itunes:name>{}</itunes:name>\n    \
             <itunes:email>{}</itunes:email>\n  </itunes:owner>\n",
            escape(&owner.name),
            escape(&owner.email),
        ));
    }
    for category in &podcast.categories {
        let name = escape(&category.name);
        match &category.sub {
            Some(sub) => out.push_str(&format!(
                "  <itunes:category text=\"{name}\">\n    <itunes:category text=\"{}\"/>\n  \
                 </itunes:category>\n",
                escape(sub)
            )),
            None => out.push_str(&format!("  <itunes:category text=\"{name}\"/>\n")),
        }
    }
    out
}

/// `feed` as `application/rss+xml`.
pub(super) fn rss(feed: &Feed, origin: &str, plugin: &str, language: &str) -> String {
    let podcast = feed.podcast.as_ref();
    let link = podcast
        .and_then(|podcast| podcast.link.as_ref())
        .map_or_else(|| origin.to_owned(), |link| absolute(origin, link));
    let language = podcast
        .map(|podcast| podcast.language.as_str())
        .filter(|own| !own.is_empty())
        .unwrap_or(language);
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\"{}>\n<channel>\n  \
         <title>{}</title>\n  <link>{}</link>\n  <description>{}</description>\n  \
         <language>{}</language>\n",
        if podcast.is_some() || feed.entries.iter().any(|entry| entry.enclosure.is_some()) {
            " xmlns:itunes=\"http://www.itunes.com/dtds/podcast-1.0.dtd\""
        } else {
            ""
        },
        escape(&feed.title),
        escape(&link),
        escape(&feed.description),
        escape(language),
    );
    if let Some(podcast) = podcast {
        out.push_str(&show(podcast, origin));
    }
    for entry in &feed.entries {
        let published = DateTime::parse_from_rfc3339(&entry.published)
            .map(|at| at.to_rfc2822())
            .unwrap_or_default();
        out.push_str(&format!(
            "  <item>\n    <title>{}</title>\n    <link>{}</link>\n    \
             <guid isPermaLink=\"false\">{}</guid>\n    <pubDate>{published}</pubDate>\n",
            escape(&entry.title),
            escape(&absolute(origin, &entry.href)),
            escape(&format!("{plugin}:{}", entry.id)),
        ));
        if !entry.summary.is_empty() {
            // Read as markup by feed readers: escaped once as text, once for the document.
            out.push_str(&format!(
                "    <description>{}</description>\n",
                escape(&escape(&entry.summary))
            ));
        }
        if let Some(file) = &entry.enclosure {
            out.push_str(&enclosure(file, origin));
        }
        out.push_str("  </item>\n");
    }
    out.push_str("</channel>\n</rss>\n");
    out
}

pub(super) fn document(content_type: &'static str, body: String) -> Response {
    (
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (CACHE_CONTROL, HeaderValue::from_static("private, no-cache")),
        ],
        body,
    )
        .into_response()
}

/// `Content-Disposition` for saving under `name`, whatever is in it (RFC 6266).
fn attachment(name: &str) -> HeaderValue {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._-()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}"
    ))
    .unwrap_or(HeaderValue::from_static("attachment"))
}

/// The library's file as a download, if `principal` may see it: a plugin names a file, it does not
/// open one to anybody.
pub(super) async fn file(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    reply: &FileReply,
) -> Result<Response> {
    let missing = || Error::not_found("file");
    let id = uuid::Uuid::parse_str(&reply.media).map_err(|_| missing())?;
    let served = ctx
        .media
        .serve(ctx, principal, id, &Method::GET, &HeaderMap::new(), None)
        .await;
    let mut response: Response<Body> = match served {
        Ok(response) => response,
        Err(Error::NotFound(_)) => {
            tracing::info!(%plugin, file = %id, "a plugin named a file the visitor may not have");
            return Err(missing());
        }
        Err(error) => return Err(error),
    };
    let name = match &reply.name {
        Some(name) => name.clone(),
        None => ctx.media.files().get(id).await?.filename,
    };
    response
        .headers_mut()
        .insert(CONTENT_DISPOSITION, attachment(&name));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use corlith_plugin::services::{CalendarEvent, FeedEntry, PodcastCategory, PodcastOwner};

    const ORIGIN: &str = "https://example.org";

    #[test]
    fn a_calendar_is_folded_and_nothing_in_it_ends_a_line() {
        let written = calendar(
            &Calendar {
                name: "Fairs; and, more".into(),
                events: vec![
                    CalendarEvent {
                        id: "1".into(),
                        title: "é".repeat(60),
                        starts: "2026-10-01T10:00:00Z".into(),
                        ends: Some("2026-10-01T11:30:00Z".into()),
                        description: "One\nEND:VEVENT\r\nX:1".into(),
                        href: Some("/fair".into()),
                        ..CalendarEvent::default()
                    },
                    CalendarEvent {
                        id: "2".into(),
                        title: "Whole day".into(),
                        starts: "2026-10-02".into(),
                        ..CalendarEvent::default()
                    },
                ],
            },
            ORIGIN,
            "events",
            DateTime::from_timestamp(1_790_000_000, 0).expect("a time"),
        );
        assert!(
            written.lines().all(|line| line.len() <= LINE_BYTES),
            "{written}"
        );
        let unfolded = written.replace("\r\n ", "");
        assert_eq!(unfolded.matches("\r\nEND:VEVENT").count(), 2, "{unfolded}");
        assert!(unfolded.contains(&format!("SUMMARY:{}\r\n", "é".repeat(60))));
        assert!(unfolded.contains("DESCRIPTION:One\\nEND:VEVENT\\nX:1\r\n"));
        assert!(unfolded.contains("X-WR-CALNAME:Fairs\\; and\\, more\r\n"));
        assert!(unfolded.contains("DTSTART:20261001T100000Z\r\nDTEND:20261001T113000Z\r\n"));
        assert!(unfolded.contains("DTSTART;VALUE=DATE:20261002\r\n"));
        assert!(unfolded.contains("URL:https://example.org/fair\r\n"));
        assert!(unfolded.contains("UID:1.events@example.org\r\n"));
    }

    #[test]
    fn a_feed_holds_text_only() {
        let written = rss(
            &Feed {
                title: "News & more".into(),
                description: String::new(),
                entries: vec![FeedEntry {
                    id: "a".into(),
                    title: "</title><script>".into(),
                    href: "/a?b=1&c=2".into(),
                    published: "2026-10-01T10:00:00Z".into(),
                    summary: "<img src=x>".into(),
                    enclosure: Some(Enclosure {
                        src: "/files/1?a=1&b=2".into(),
                        bytes: 12,
                        media_type: "audio/mpeg".into(),
                        seconds: Some(90),
                        ..Enclosure::default()
                    }),
                }],
                podcast: None,
            },
            ORIGIN,
            "news",
            "en",
        );
        assert!(written.contains("<title>News &amp; more</title>"));
        assert!(written.contains(
            "<enclosure url=\"https://example.org/files/1?a=1&amp;b=2\" length=\"12\" type=\"audio/mpeg\"/>"
        ));
        assert!(written.contains("<itunes:duration>90</itunes:duration>"));
        assert!(!written.contains("<script>") && !written.contains("<img"));
        assert!(written.contains("&amp;lt;img src=x&amp;gt;"), "{written}");
        assert!(written.contains("https://example.org/a?b=1&amp;c=2"));
        assert!(
            written.contains("Thu, 1 Oct 2026 10:00:00 +0000"),
            "{written}"
        );
    }

    fn episode(title: &str, href: &str) -> FeedEntry {
        FeedEntry {
            id: "7".into(),
            title: title.into(),
            href: href.into(),
            published: "2026-10-01T10:00:00Z".into(),
            ..FeedEntry::default()
        }
    }

    #[test]
    fn a_feed_without_a_show_is_written_as_it_always_was() {
        let feed = Feed {
            title: "News".into(),
            description: "All of it".into(),
            entries: vec![episode("One", "/one")],
            podcast: None,
        };
        assert_eq!(
            rss(&feed, ORIGIN, "news", "en"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\">\n<channel>\n  \
             <title>News</title>\n  <link>https://example.org</link>\n  \
             <description>All of it</description>\n  <language>en</language>\n  <item>\n    \
             <title>One</title>\n    <link>https://example.org/one</link>\n    \
             <guid isPermaLink=\"false\">news:7</guid>\n    \
             <pubDate>Thu, 1 Oct 2026 10:00:00 +0000</pubDate>\n  </item>\n</channel>\n</rss>\n"
        );
    }

    #[test]
    fn a_show_is_written_into_the_channel_and_a_guid_stays() {
        let feed = |title: &str, href: &str| Feed {
            title: "Bread".into(),
            entries: vec![episode(title, href)],
            podcast: Some(Podcast {
                link: Some("/shows/bread".into()),
                image: Some("/files/c.jpg?a=1&b=2".into()),
                language: "de".into(),
                author: "Mill & Co".into(),
                owner: Some(PodcastOwner {
                    name: "<Mill>".into(),
                    email: "podcast@example.org".into(),
                }),
                categories: vec![
                    PodcastCategory {
                        name: "Arts".into(),
                        sub: Some("Food".into()),
                    },
                    PodcastCategory {
                        name: "Kids & Family".into(),
                        sub: None,
                    },
                ],
                explicit: Some(false),
                order: Some(PodcastOrder::Serial),
                copyright: "2027".into(),
            }),
            ..Feed::default()
        };
        let written = rss(&feed("One", "/one"), ORIGIN, "podcasts", "en");
        for part in [
            "xmlns:itunes=",
            "<link>https://example.org/shows/bread</link>",
            "<language>de</language>",
            "<copyright>2027</copyright>",
            "<itunes:author>Mill &amp; Co</itunes:author>",
            "<itunes:explicit>false</itunes:explicit>",
            "<itunes:type>serial</itunes:type>",
            "<itunes:image href=\"https://example.org/files/c.jpg?a=1&amp;b=2\"/>",
            "<itunes:name>&lt;Mill&gt;</itunes:name>",
            "<itunes:email>podcast@example.org</itunes:email>",
            "<itunes:category text=\"Arts\">\n    <itunes:category text=\"Food\"/>",
            "<itunes:category text=\"Kids &amp; Family\"/>",
        ] {
            assert!(written.contains(part), "{part}: {written}");
        }
        let guid = "<guid isPermaLink=\"false\">podcasts:7</guid>";
        assert!(written.contains(guid));
        let renamed = rss(
            &feed("Another title", "/elsewhere"),
            ORIGIN,
            "podcasts",
            "en",
        );
        assert!(renamed.contains(guid), "{renamed}");
    }

    #[test]
    fn a_file_name_cannot_leave_its_header() {
        let header = attachment("Ticket \"é\"\r\nX: 1.pdf");
        let text = header.to_str().expect("ascii");
        assert!(text.starts_with("attachment; filename=\"Ticket "), "{text}");
        assert_eq!(text.matches('"').count(), 2, "{text}");
        assert!(text.contains("%C3%A9") && text.contains("%0D%0A"), "{text}");
    }
}
