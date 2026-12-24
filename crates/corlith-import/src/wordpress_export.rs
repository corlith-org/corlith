//! The source `wordpress-export`: the XML file WordPress writes from its export screen.
//!
//! Written from public descriptions of the format: RSS 2.0 with the elements of four more
//! namespaces, which the file always writes with the same prefixes. One `<channel>` names the
//! site, then authors, categories, tags and other terms, then one `<item>` for everything else,
//! told apart by `wp:post_type`: entries, files (`attachment`) and menu links
//! (`nav_menu_item`).
//!
//! Not read at all: e-mail addresses, passwords of entries, and what a comment says (comments
//! are counted). An entry's own values (`wp:postmeta`) are yielded as they are written, but for
//! those that only ever say how the old program works.

use std::io::BufRead;
use std::ops::ControlFlow;

use chrono::{DateTime, NaiveDateTime, Utc};

use crate::body::plain_text;
use crate::model::plain_line;
use crate::xml::{Piece, Xml};
use crate::{
    Author, Entry, EntryState, File, Item, Limits, LinkTo, Menu, MenuLink, OwnValue, Passed,
    ReadError, SiteInfo, Source, Term, TermRef,
};

/// The source itself.
#[derive(Debug, Clone, Copy)]
pub struct WordPressExport;

/// Types of item that hold the old program's own workings, not content.
const WORKINGS: &[&str] = &[
    "revision",
    "custom_css",
    "customize_changeset",
    "oembed_cache",
    "user_request",
    "wp_block",
    "wp_template",
    "wp_template_part",
    "wp_global_styles",
    "wp_navigation",
    "wp_font_family",
    "wp_font_face",
];

/// The set whose terms are the menus.
const MENUS: &str = "nav_menu";

/// The set that says in which language an entry is.
const LANGUAGE: &str = "language";
/// The set whose terms each hold together the translations of one entry.
const GROUPS: &str = "post_translations";

/// Values that say how the old program works, not what an entry holds: by their name, or by how it
/// begins.
const OWN_WORKINGS: &[&str] = &["_edit_lock", "_edit_last", "_pingme", "_encloseme"];
const OWN_WORKINGS_BEGIN: &[&str] = &["_wp_", "_oembed_", "_menu_item_"];
/// How many times the terms of an entry its own values may be.
const OWN_VALUES: usize = 20;

/// The longest title, name or address yielded, in characters.
const LINE: usize = 1_000;

/// An element that began: its name and its attributes.
type Child = (String, Vec<(String, String)>);

impl Source for WordPressExport {
    fn name(&self) -> &'static str {
        "wordpress-export"
    }

    fn describe(&self) -> &'static str {
        "a WordPress export file (XML)"
    }

    fn read(
        &self,
        input: &mut dyn BufRead,
        limits: &Limits,
        each: &mut dyn FnMut(Item) -> ControlFlow<()>,
    ) -> Result<(), ReadError> {
        let mut reading = Reading {
            xml: Xml::new(input, limits),
            limits: *limits,
            budget: limits.item,
            items: 0,
            terms: 0,
            site: None,
            head: Head::default(),
        };
        let not_one = || ReadError::Unknown("it is not a WordPress export");
        match reading.xml.next()? {
            Piece::Start { name, .. } if name == "rss" => {}
            _ => return Err(not_one()),
        }
        let mut channel = false;
        loop {
            match reading.xml.next()? {
                Piece::Start { name, .. } if name == "channel" && !channel => {
                    channel = true;
                    if reading.channel(each)?.is_break() {
                        return Ok(());
                    }
                }
                Piece::Start { .. } => reading.skip()?,
                Piece::Text(_) | Piece::End => {}
                Piece::Done => break,
            }
        }
        if reading.site.is_none() {
            return Err(not_one());
        }
        Ok(())
    }
}

/// What the channel says of itself before its items.
#[derive(Debug, Default)]
struct Head {
    title: String,
    link: String,
    version: String,
    site: String,
    blog: String,
}

struct Reading<'a> {
    xml: Xml<'a>,
    limits: Limits,
    /// What the item being read may still hold.
    budget: usize,
    items: usize,
    terms: usize,
    site: Option<SiteInfo>,
    head: Head,
}

impl Reading<'_> {
    /// The text of the element that just began, up to its end; elements inside it are passed
    /// over.
    fn text(&mut self) -> Result<String, ReadError> {
        let mut out = String::new();
        loop {
            match self.xml.next()? {
                Piece::Text(text) => {
                    self.budget = self
                        .budget
                        .checked_sub(text.len())
                        .ok_or_else(|| self.xml.over("one item holds too much text"))?;
                    if out.is_empty() {
                        out = text;
                    } else {
                        out.push_str(&text);
                    }
                }
                Piece::Start { .. } => self.skip()?,
                Piece::End => return Ok(out),
                Piece::Done => return Err(self.xml.malformed("it ends before it is complete")),
            }
        }
    }

    fn line(&mut self) -> Result<String, ReadError> {
        Ok(plain_line(&self.text()?, LINE))
    }

    /// Pass over the element that just began, with everything in it.
    fn skip(&mut self) -> Result<(), ReadError> {
        let mut inside = 1_usize;
        while inside > 0 {
            match self.xml.next()? {
                Piece::Start { .. } => inside += 1,
                Piece::End => inside -= 1,
                Piece::Text(_) => {}
                Piece::Done => return Err(self.xml.malformed("it ends before it is complete")),
            }
        }
        Ok(())
    }

    /// Each child element of the one that just began, by name, until its end.
    fn child(&mut self) -> Result<Option<Child>, ReadError> {
        loop {
            match self.xml.next()? {
                Piece::Start { name, attributes } => return Ok(Some((name, attributes))),
                Piece::Text(_) => {}
                Piece::End => return Ok(None),
                Piece::Done => return Err(self.xml.malformed("it ends before it is complete")),
            }
        }
    }

    fn channel(
        &mut self,
        each: &mut dyn FnMut(Item) -> ControlFlow<()>,
    ) -> Result<ControlFlow<()>, ReadError> {
        while let Some((name, _)) = self.child()? {
            self.budget = self.limits.item;
            let item = match name.as_str() {
                "title" => {
                    self.head.title = self.line()?;
                    continue;
                }
                "link" => {
                    self.head.link = self.line()?;
                    continue;
                }
                "wp:wxr_version" => {
                    self.head.version = self.line()?;
                    continue;
                }
                "wp:base_site_url" => {
                    self.head.site = self.line()?;
                    continue;
                }
                "wp:base_blog_url" => {
                    self.head.blog = self.line()?;
                    continue;
                }
                "wp:author" | "wp:category" | "wp:tag" | "wp:term" | "item" => {
                    if self.site.is_none() {
                        let site = self.head.site_info()?;
                        self.site = Some(site.clone());
                        if each(Item::Site(site)).is_break() {
                            return Ok(ControlFlow::Break(()));
                        }
                    }
                    if name == "item" {
                        self.items += 1;
                        if self.items > self.limits.items {
                            return Err(self.xml.over("it holds too many items"));
                        }
                        Some(self.item()?)
                    } else {
                        self.terms += 1;
                        if self.terms > self.limits.terms {
                            return Err(self.xml.over("it holds too many terms or authors"));
                        }
                        if name == "wp:author" {
                            self.author()?
                        } else {
                            self.term(&name)?
                        }
                    }
                }
                _ => {
                    self.skip()?;
                    None
                }
            };
            if let Some(item) = item
                && each(item).is_break()
            {
                return Ok(ControlFlow::Break(()));
            }
        }
        // A site without any item is still a site.
        if self.site.is_none() && !self.head.version.is_empty() {
            let site = self.head.site_info()?;
            self.site = Some(site.clone());
            return Ok(each(Item::Site(site)));
        }
        Ok(ControlFlow::Continue(()))
    }

    fn author(&mut self) -> Result<Option<Item>, ReadError> {
        let (mut id, mut name) = (String::new(), String::new());
        while let Some((child, _)) = self.child()? {
            match child.as_str() {
                "wp:author_login" => id = self.line()?,
                "wp:author_display_name" => name = self.line()?,
                _ => self.skip()?,
            }
        }
        Ok((!id.is_empty()).then_some(Item::Author(Author { id, name })))
    }

    /// A category, a tag or another term: the three elements say the same under other names.
    fn term(&mut self, element: &str) -> Result<Option<Item>, ReadError> {
        let mut term = Term {
            set: match element {
                "wp:category" => "category".to_owned(),
                "wp:tag" => "post_tag".to_owned(),
                _ => String::new(),
            },
            slug: String::new(),
            name: String::new(),
            description: String::new(),
            parent: None,
            number: None,
        };
        while let Some((child, _)) = self.child()? {
            match child.as_str() {
                "wp:term_id" => term.number = Some(self.line()?).filter(|n| !n.is_empty()),
                "wp:term_taxonomy" => term.set = self.line()?,
                "wp:category_nicename" | "wp:tag_slug" | "wp:term_slug" => {
                    term.slug = self.line()?;
                }
                "wp:category_parent" | "wp:term_parent" => {
                    term.parent = Some(self.line()?).filter(|p| !p.is_empty());
                }
                "wp:cat_name" | "wp:tag_name" | "wp:term_name" => {
                    term.name = plain_line(&plain_text(&self.text()?), LINE);
                }
                "wp:category_description" | "wp:tag_description" | "wp:term_description" => {
                    term.description = plain_text(&self.text()?);
                }
                _ => self.skip()?,
            }
        }
        if term.slug.is_empty() || term.set.is_empty() {
            return Ok(None);
        }
        match term.set.as_str() {
            // What they say is said by the entries too.
            GROUPS | "term_language" => return Ok(None),
            "term_translations" => {
                return Ok(Some(Item::Passed(Passed {
                    what: "which terms are translations of each other".to_owned(),
                })));
            }
            _ => {}
        }
        if term.name.is_empty() {
            term.name.clone_from(&term.slug);
        }
        Ok(Some(if term.set == MENUS {
            Item::Menu(Menu {
                id: term.slug,
                name: term.name,
            })
        } else {
            Item::Term(term)
        }))
    }

    fn item(&mut self) -> Result<Item, ReadError> {
        let mut post = Post::default();
        while let Some((child, attributes)) = self.child()? {
            match child.as_str() {
                "title" => post.title = plain_line(&plain_text(&self.text()?), LINE),
                "link" => post.link = self.line()?,
                "guid" => post.guid = self.line()?,
                "dc:creator" => post.author = self.line()?,
                "content:encoded" => post.body = self.text()?,
                "excerpt:encoded" => post.excerpt = self.text()?,
                "wp:post_id" => post.id = self.line()?,
                "wp:post_date" => post.date = self.line()?,
                "wp:post_date_gmt" => post.date_gmt = self.line()?,
                "wp:status" => post.status = self.line()?,
                "wp:post_parent" => post.parent = self.line()?,
                "wp:menu_order" => post.order = self.line()?,
                "wp:post_type" => post.post_type = self.line()?,
                "wp:post_password" => post.password = !self.text()?.trim().is_empty(),
                "wp:attachment_url" => post.address = self.line()?,
                "category" => {
                    let name = plain_line(&plain_text(&self.text()?), LINE);
                    if post.terms.len() >= self.limits.per_item {
                        return Err(self.xml.over("one item names too many terms"));
                    }
                    let value = |wanted: &str| {
                        attributes
                            .iter()
                            .find(|(key, _)| key == wanted)
                            .map(|(_, value)| plain_line(value, LINE))
                            .filter(|value| !value.is_empty())
                    };
                    if let (Some(set), Some(slug)) = (value("domain"), value("nicename")) {
                        post.terms.push(TermRef {
                            set,
                            name: if name.is_empty() { slug.clone() } else { name },
                            slug,
                        });
                    }
                }
                "wp:postmeta" => self.value(&mut post)?,
                "wp:comment" => {
                    post.comments += 1;
                    self.skip()?;
                }
                _ => self.skip()?,
            }
        }
        if post.id.is_empty() || post.post_type.is_empty() {
            return Err(self.xml.malformed("an item has no number or no type"));
        }
        let host = self
            .site
            .as_ref()
            .map(|site| site.host().to_owned())
            .unwrap_or_default();
        Ok(post.item(&host))
    }

    /// One value an item carries beside its text: those that say something of an entry's image,
    /// a file's text or a menu link are read for that, the others kept as they are.
    fn value(&mut self, post: &mut Post) -> Result<(), ReadError> {
        let (mut key, mut value) = (String::new(), String::new());
        while let Some((child, _)) = self.child()? {
            match child.as_str() {
                "wp:meta_key" => key = self.line()?,
                "wp:meta_value" => value = self.text()?,
                _ => self.skip()?,
            }
        }
        let line = || plain_line(&value, LINE);
        match key.as_str() {
            "" => {}
            "_thumbnail_id" => post.image = line(),
            "_wp_attachment_image_alt" => post.alt = line(),
            "_menu_item_type" => post.link_type = line(),
            "_menu_item_object" => post.link_object = line(),
            "_menu_item_object_id" => post.link_id = line(),
            "_menu_item_url" => post.link_address = line(),
            "_menu_item_menu_item_parent" => post.link_parent = line(),
            workings
                if OWN_WORKINGS.contains(&workings)
                    || OWN_WORKINGS_BEGIN
                        .iter()
                        .any(|begin| workings.starts_with(begin)) => {}
            _ => {
                if post.own.len() >= self.limits.per_item.saturating_mul(OWN_VALUES) {
                    return Err(self.xml.over("one item has too many values of its own"));
                }
                post.own.push(OwnValue { name: key, value });
            }
        }
        Ok(())
    }
}

impl Head {
    fn site_info(&self) -> Result<SiteInfo, ReadError> {
        if self.version.is_empty() {
            return Err(ReadError::Unknown("it is not a WordPress export"));
        }
        let address = [&self.blog, &self.link, &self.site]
            .into_iter()
            .find_map(|address| site_address(address))
            .ok_or(ReadError::Unknown(
                "it does not say which site it was exported from",
            ))?;
        Ok(SiteInfo {
            address,
            title: self.title.clone(),
        })
    }
}

/// `address` without its scheme, query and final `/`, its host in lower case.
fn site_address(address: &str) -> Option<String> {
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next()?.trim_end_matches('/');
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let fine = !host.is_empty()
        && rest.len() <= 200
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        && path.bytes().all(|b| b.is_ascii_graphic());
    fine.then(|| {
        let host = host.to_ascii_lowercase();
        if path.is_empty() {
            host
        } else {
            format!("{host}/{path}")
        }
    })
}

/// One `<item>`, as it is written.
#[derive(Debug, Default)]
struct Post {
    id: String,
    post_type: String,
    status: String,
    title: String,
    link: String,
    guid: String,
    author: String,
    body: String,
    excerpt: String,
    date: String,
    date_gmt: String,
    parent: String,
    order: String,
    password: bool,
    address: String,
    terms: Vec<TermRef>,
    comments: u64,
    own: Vec<OwnValue>,
    image: String,
    alt: String,
    link_type: String,
    link_object: String,
    link_id: String,
    link_address: String,
    link_parent: String,
}

/// A number that names something: `0` and the empty text name nothing.
fn named(id: String) -> Option<String> {
    (!id.is_empty() && id != "0").then_some(id)
}

/// `YYYY-MM-DD HH:MM:SS`; a date of zeros is no date.
fn date(text: &str) -> Option<DateTime<Utc>> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|at| at.and_utc())
}

impl Post {
    fn item(self, host: &str) -> Item {
        let passed = |what: &str| Item::Passed(Passed { what: what.into() });
        if WORKINGS.contains(&self.post_type.as_str()) {
            return passed(&self.post_type);
        }
        match self.post_type.as_str() {
            "attachment" => Item::File(File {
                path: old_path(&self.link, host),
                id: self.id,
                address: self.address,
                title: self.title,
                alt: self.alt,
            }),
            "nav_menu_item" if self.status == "publish" => self.menu_link(),
            "nav_menu_item" => passed("menu link not in use"),
            _ => self.entry(host),
        }
    }

    fn menu_link(self) -> Item {
        let to = match self.link_type.as_str() {
            "post_type" => LinkTo::Entry(self.link_id),
            "taxonomy" => LinkTo::Term(self.link_object, self.link_id),
            "custom" => LinkTo::Address(self.link_address),
            other => LinkTo::Unknown(other.to_owned()),
        };
        Item::MenuLink(MenuLink {
            id: self.id,
            menu: self
                .terms
                .into_iter()
                .find(|term| term.set == MENUS)
                .map(|term| term.slug),
            title: self.title,
            to,
            parent: named(self.link_parent),
            position: self.order.parse().unwrap_or(0),
        })
    }

    fn entry(mut self, host: &str) -> Item {
        let state = match self.status.as_str() {
            "publish" => EntryState::Published,
            "draft" => EntryState::Unpublished("draft"),
            "pending" => EntryState::Unpublished("waiting for review"),
            "private" => EntryState::Unpublished("private"),
            "future" => EntryState::Unpublished("scheduled"),
            "trash" | "auto-draft" | "inherit" => {
                return Item::Passed(Passed {
                    what: format!("{} thrown away or never saved", self.post_type),
                });
            }
            _ => EntryState::Unpublished("in a state of its own"),
        };
        let path = (state == EntryState::Published)
            .then(|| old_path(&self.link, host))
            .flatten();
        let by_number = [&self.link, &self.guid]
            .into_iter()
            .find_map(|address| numbered_path(address, host))
            .filter(|_| state == EntryState::Published);
        let of_set = |set: &str| {
            let term = self.terms.iter().find(|term| term.set == set);
            term.map(|term| term.slug.clone())
        };
        let group = of_set(GROUPS);
        let language = of_set(LANGUAGE).filter(|code| is_language(code));
        // `language` is a set like any other on a site that translates nothing.
        self.terms
            .retain(|term| term.set != GROUPS && (term.set != LANGUAGE || group.is_none()));
        Item::Entry(Box::new(Entry {
            id: self.id,
            entry_type: self.post_type,
            title: self.title,
            state,
            author: named(self.author),
            created: date(&self.date_gmt).or_else(|| date(&self.date)),
            day: date(&self.date)
                .or_else(|| date(&self.date_gmt))
                .map(|at| at.date_naive()),
            excerpt: self.excerpt,
            body: self.body,
            parent: named(self.parent),
            terms: self.terms,
            image: named(self.image),
            path,
            by_number,
            language,
            group,
            password: self.password,
            comments: self.comments,
            own: self.own,
        }))
    }
}

/// Whether `code` is written as a language's is: `fr`, `pt-br`.
fn is_language(code: &str) -> bool {
    (2..=12).contains(&code.len())
        && code.starts_with(|c: char| c.is_ascii_lowercase())
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// The address of `link` on the old site that names an entry by its number, in one spelling
/// (`/?p=12`, `/blog?p=12`): both `p` and `page_id` name any entry there.
fn numbered_path(link: &str, host: &str) -> Option<String> {
    let rest = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))?;
    let (place, query) = rest.split_once('?')?;
    let (found, path) = place.split_once('/').unwrap_or((place, ""));
    if !found.eq_ignore_ascii_case(host) {
        return None;
    }
    let number = query
        .split('#')
        .next()?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| matches!(*name, "p" | "page_id"))
        .map(|(_, number)| number)
        .filter(|number| {
            (1..=20).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit())
        })?;
    Some(format!("/{}?p={number}", path.trim_matches('/')))
}

/// The path of `link` on the old site: none for another host, the front page, or an address
/// that names its entry by a number in the query.
fn old_path(link: &str, host: &str) -> Option<String> {
    let rest = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))?;
    let (found, path) = rest.split_once('/')?;
    if !found.eq_ignore_ascii_case(host) || path.contains(['?', '#']) {
        return None;
    }
    let path = path.trim_matches('/');
    (!path.is_empty()).then(|| format!("/{path}"))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn read(text: &str, limits: &Limits) -> Result<Vec<Item>, ReadError> {
        let mut items = Vec::new();
        WordPressExport.read(&mut text.as_bytes(), limits, &mut |item| {
            items.push(item);
            ControlFlow::Continue(())
        })?;
        Ok(items)
    }

    fn channel(inside: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><rss version=\"2.0\"><channel><title>Old</title>\
             <link>https://Old.example</link><wp:wxr_version>1.2</wp:wxr_version>\
             <wp:base_blog_url>https://Old.example/blog/</wp:base_blog_url>{inside}</channel></rss>"
        )
    }

    fn post(inside: &str) -> String {
        format!("<item><wp:post_id>7</wp:post_id><wp:post_type>post</wp:post_type>{inside}</item>")
    }

    fn entry(inside: &str) -> Entry {
        let items = read(&channel(&post(inside)), &Limits::DEFAULT).expect("reads");
        match items.into_iter().nth(1) {
            Some(Item::Entry(entry)) => *entry,
            other => panic!("not an entry: {other:?}"),
        }
    }

    #[test]
    fn the_site_comes_first_with_its_address() {
        let items = read(&channel(""), &Limits::DEFAULT).expect("reads");
        assert_eq!(
            items,
            [Item::Site(SiteInfo {
                address: "old.example/blog".to_owned(),
                title: "Old".to_owned(),
            })]
        );
    }

    #[test]
    fn a_file_of_another_kind_is_refused() {
        for other in [
            "<html/>",
            "<rss/>",
            "<rss><channel><title>A feed</title><item><title>x</title></item></channel></rss>",
            "<rss><channel><wp:wxr_version>1.2</wp:wxr_version><link>nowhere</link></channel></rss>",
        ] {
            let error = read(other, &Limits::DEFAULT).expect_err("refused");
            assert!(matches!(error, ReadError::Unknown(_)), "{other}: {error}");
        }
    }

    #[test]
    fn an_entry_says_what_it_is_and_nothing_private() {
        let found = entry(
            "<title><![CDATA[Tom &amp; <em>Jerry</em>]]></title>\
             <link>https://old.example/blog/2024/05/tom/</link>\
             <dc:creator><![CDATA[ann]]></dc:creator>\
             <content:encoded><![CDATA[One ]]]]><![CDATA[> two]]></content:encoded>\
             <wp:post_date_gmt>2024-05-06 07:08:09</wp:post_date_gmt>\
             <wp:status>publish</wp:status><wp:post_parent>0</wp:post_parent>\
             <wp:post_password>hunter2</wp:post_password>\
             <category domain=\"category\" nicename=\"news\">News</category>\
             <wp:postmeta><wp:meta_key>_thumbnail_id</wp:meta_key><wp:meta_value>9</wp:meta_value></wp:postmeta>\
             <wp:postmeta><wp:meta_key>colour</wp:meta_key><wp:meta_value>red</wp:meta_value></wp:postmeta>\
             <wp:comment><wp:comment_author_email>a@b.example</wp:comment_author_email></wp:comment>",
        );
        assert_eq!(found.title, "Tom & Jerry");
        assert_eq!(found.body, "One ]]> two");
        assert_eq!(found.path.as_deref(), Some("/blog/2024/05/tom"));
        assert_eq!(found.parent, None);
        assert_eq!(found.terms[0].id(), "category/news");
        assert_eq!(found.image.as_deref(), Some("9"));
        assert_eq!(found.comments, 1);
        assert_eq!(
            found.own,
            [OwnValue {
                name: "colour".to_owned(),
                value: "red".to_owned(),
            }]
        );
        assert!(found.password);
        assert_eq!(
            found.created.map(|at| at.to_rfc3339()).as_deref(),
            Some("2024-05-06T07:08:09+00:00")
        );
        let all = format!("{found:?}");
        assert!(
            !all.contains("hunter2") && !all.contains("a@b.example"),
            "{all}"
        );
    }

    #[test]
    fn a_draft_has_no_address_and_no_date_of_zeros() {
        let found = entry(
            "<link>https://old.example/blog/?p=7</link><wp:status>draft</wp:status>\
             <wp:post_date_gmt>0000-00-00 00:00:00</wp:post_date_gmt>",
        );
        assert_eq!(found.state, EntryState::Unpublished("draft"));
        assert_eq!((found.path, found.created), (None, None));
        assert_eq!((found.by_number, found.day), (None, None));
    }

    #[test]
    fn an_address_with_a_number_is_kept_in_one_spelling_and_only_of_the_old_site() {
        let at = |link: &str| numbered_path(link, "old.example");
        for (link, kept) in [
            ("https://old.example/?p=12", "/?p=12"),
            ("http://OLD.example?page_id=12", "/?p=12"),
            (
                "https://old.example/blog/?post_type=event&p=12#x",
                "/blog?p=12",
            ),
        ] {
            assert_eq!(at(link).as_deref(), Some(kept), "{link}");
        }
        for other in [
            "https://else.example/?p=12",
            "https://old.example/?p=",
            "https://old.example/?p=1x",
            "https://old.example/?q=12",
            "https://old.example/12",
            "https://old.example/?p=999999999999999999999",
        ] {
            assert_eq!(at(other), None, "{other}");
        }
        let found = entry(
            "<link>https://old.example/blog/a/</link><guid>https://old.example/?p=7</guid>\
             <wp:status>publish</wp:status><wp:post_date>2024-05-06 23:00:00</wp:post_date>\
             <wp:post_date_gmt>2024-05-07 01:00:00</wp:post_date_gmt>",
        );
        assert_eq!(found.path.as_deref(), Some("/blog/a"));
        assert_eq!(found.by_number.as_deref(), Some("/?p=7"));
        assert_eq!(found.day, NaiveDate::from_ymd_opt(2024, 5, 6));
    }

    #[test]
    fn a_language_is_a_term_until_translations_are_held_together() {
        let term = |set: &str, slug: &str| {
            format!("<category domain=\"{set}\" nicename=\"{slug}\">x</category>")
        };
        let alone = entry(&term("language", "fr"));
        assert_eq!(alone.language.as_deref(), Some("fr"));
        assert_eq!((alone.group, alone.terms.len()), (None, 1));
        let joined = entry(&format!(
            "{}{}{}",
            term("language", "fr"),
            term("post_translations", "g1"),
            term("category", "news")
        ));
        assert_eq!(joined.language.as_deref(), Some("fr"));
        assert_eq!(joined.group.as_deref(), Some("g1"));
        assert_eq!(joined.terms.len(), 1);
        // A set of the site's own that has the name, and no languages in it.
        assert_eq!(entry(&term("language", "Old Norse!")).language, None);
    }

    #[test]
    fn workings_of_the_old_program_are_no_values_of_an_entry() {
        let own = |name: &str| {
            format!(
                "<wp:postmeta><wp:meta_key>{name}</wp:meta_key><wp:meta_value>1</wp:meta_value></wp:postmeta>"
            )
        };
        let all: String = [
            "_edit_lock",
            "_wp_page_template",
            "_oembed_x",
            "",
            "_price",
            "size",
        ]
        .into_iter()
        .map(own)
        .collect();
        let names: Vec<String> = entry(&all).own.into_iter().map(|own| own.name).collect();
        assert_eq!(names, ["_price", "size"]);
    }

    #[test]
    fn counts_and_sizes_are_bounded() {
        let small = Limits {
            item: 200,
            items: 2,
            terms: 2,
            per_item: 2,
            ..Limits::DEFAULT
        };
        let term = "<wp:tag><wp:tag_slug>a</wp:tag_slug></wp:tag>";
        for hostile in [
            post("").repeat(3),
            term.repeat(3),
            post(&"<category domain=\"d\" nicename=\"n\"/>".repeat(3)),
            post(&"<wp:postmeta><wp:meta_key>k</wp:meta_key></wp:postmeta>".repeat(41)),
            post(&format!(
                "<content:encoded>{}</content:encoded><excerpt:encoded>{}</excerpt:encoded>",
                "x".repeat(150),
                "x".repeat(150)
            )),
        ] {
            let error = read(&channel(&hostile), &small).expect_err("too much");
            assert!(matches!(error, ReadError::Limit { .. }), "{error}");
        }
        assert!(read(&channel(&post("").repeat(2)), &small).is_ok());
    }
}
