//! The sample export, read as an import reads it; and a long one, read as a stream.

use std::cell::Cell;
use std::io::{BufReader, Read};
use std::ops::ControlFlow;
use std::path::Path;

use corlith_import::{Item, Limits, LinkTo, Source, Survey, WordPressExport};

#[test]
fn the_sample_is_what_it_says() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wordpress-export.xml");
    let mut bodies = 0;
    let survey = Survey::of_file(&WordPressExport, &path, &Limits::DEFAULT, |item| {
        if let Item::Entry(entry) = item
            && !entry.body.is_empty()
        {
            bodies += 1;
        }
    })
    .expect("reads");
    assert_eq!(survey.site.host(), "harbour.example");
    assert_eq!(survey.digest.len(), 64);
    assert_eq!(bodies, 5);
    let ids: Vec<&str> = survey.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["11", "12", "13", "20", "21"]);
    let crew = &survey.entries[3];
    assert_eq!(crew.parent.as_deref(), Some("21"));
    assert_eq!(crew.path.as_deref(), Some("/about/crew"));
    assert_eq!(survey.entries[0].comments, 1);
    let tides = &survey.terms["category/tides"];
    assert_eq!(
        (tides.name.as_str(), tides.parent.as_deref()),
        ("Tides & currents", Some("sea"))
    );
    assert_eq!(survey.files["10"].alt, "The pier at low water");
    assert_eq!(survey.menus.len(), 1);
    assert_eq!(survey.menu_links[0].to, LinkTo::Entry("21".to_owned()));
    // Nothing of whom the file names but their names.
    let kept = format!("{survey:?}");
    assert!(!kept.contains("@harbour.example") && !kept.contains("Very useful"));
}

const ENTRY: usize = 256 * 1024;
const ENTRIES: usize = 80;

/// An export of `ENTRIES` entries of `ENTRY` bytes each, made as it is read.
struct Long<'a> {
    part: usize,
    left: Vec<u8>,
    given: &'a Cell<usize>,
}

impl Long<'_> {
    fn part(number: usize) -> Option<String> {
        match number {
            0 => Some(
                r#"<?xml version="1.0"?><rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/"><channel><title>Long</title><link>https://long.example</link><wp:wxr_version>1.2</wp:wxr_version><wp:base_blog_url>https://long.example</wp:base_blog_url>"#
                    .to_owned(),
            ),
            n if n <= ENTRIES => Some(format!(
                "<item><title>{n}</title><content:encoded><![CDATA[{}]]></content:encoded><wp:post_id>{n}</wp:post_id><wp:status>publish</wp:status><wp:post_type>post</wp:post_type></item>",
                "word ".repeat(ENTRY / 5)
            )),
            n if n == ENTRIES + 1 => Some("</channel></rss>".to_owned()),
            _ => None,
        }
    }
}

impl Read for Long<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left.is_empty() {
            let Some(part) = Self::part(self.part) else {
                return Ok(0);
            };
            self.part += 1;
            self.left = part.into_bytes();
        }
        let count = buf.len().min(self.left.len());
        buf[..count].copy_from_slice(&self.left[..count]);
        self.left.drain(..count);
        self.given.set(self.given.get() + count);
        Ok(count)
    }
}

#[test]
fn a_long_file_is_read_one_entry_at_a_time() {
    let given = Cell::new(0);
    let mut input = BufReader::new(Long {
        part: 0,
        left: Vec::new(),
        given: &given,
    });
    let mut entries = 0;
    WordPressExport
        .read(&mut input, &Limits::DEFAULT, &mut |item| {
            if let Item::Entry(entry) = item {
                entries += 1;
                assert!(entry.body.len() > ENTRY / 2);
                // Each entry is handed over before the next is read.
                assert!(given.get() < (entries + 1) * (ENTRY + 1024), "{entries}");
            }
            ControlFlow::Continue(())
        })
        .expect("reads");
    assert_eq!(entries, ENTRIES);
}
