//! The first pass over a file: what is in it, without the bodies.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Slot;
use std::io::{BufReader, Read};
use std::ops::ControlFlow;
use std::path::Path;

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use crate::{
    Author, Entry, EntryState, File, ImageRef, Item, Limits, LinkTo, Menu, MenuLink, ReadError,
    SiteInfo, Source, Term,
};

/// What a survey keeps of an entry.
#[derive(Debug, Clone)]
pub struct EntryFacts {
    pub id: String,
    pub entry_type: String,
    pub title: String,
    pub published: bool,
    pub author: Option<String>,
    pub parent: Option<String>,
    pub path: Option<String>,
    pub by_number: Option<String>,
    pub day: Option<NaiveDate>,
    pub language: Option<String>,
    pub group: Option<String>,
    pub comments: u64,
}

/// What a file holds.
#[derive(Debug, Clone, Default)]
pub struct Survey {
    pub site: SiteInfo,
    /// The digest of the file's bytes (SHA-256, hexadecimal).
    pub digest: String,
    pub authors: BTreeMap<String, Author>,
    /// By [`Term::id`], those only entries name among them.
    pub terms: BTreeMap<String, Term>,
    pub files: BTreeMap<String, File>,
    /// Which file has an address: the first that does.
    pub file_at: BTreeMap<String, String>,
    pub entries: Vec<EntryFacts>,
    pub menus: BTreeMap<String, Menu>,
    pub menu_links: Vec<MenuLink>,
    /// What is not brought, by what it is.
    pub passed: BTreeMap<String, u64>,
    held: usize,
}

/// About what one thing costs beside its texts.
const EACH: usize = 200;

fn some(text: Option<&String>) -> usize {
    text.map_or(0, String::len)
}

impl Survey {
    /// Note `item`; `false` when the survey would hold more than `most` bytes. Every text that is
    /// kept counts, as often as it is kept: each of them is as long as the file says.
    fn note(&mut self, item: &Item, most: usize) -> bool {
        let held = match item {
            Item::Site(site) => {
                self.site = site.clone();
                site.address.len() + site.title.len()
            }
            Item::Author(author) => {
                self.authors.insert(author.id.clone(), author.clone());
                2 * author.id.len() + author.name.len()
            }
            Item::Term(term) => {
                self.terms.insert(term.id(), term.clone());
                2 * (term.set.len() + term.slug.len())
                    + term.name.len()
                    + term.description.len()
                    + some(term.parent.as_ref())
                    + some(term.number.as_ref())
            }
            Item::Menu(menu) => {
                self.menus.insert(menu.id.clone(), menu.clone());
                2 * menu.id.len() + menu.name.len()
            }
            Item::File(file) => {
                self.file_at
                    .entry(file_key(&file.address).to_owned())
                    .or_insert_with(|| file.id.clone());
                self.files.insert(file.id.clone(), file.clone());
                3 * file.id.len()
                    + 2 * file.address.len()
                    + file.title.len()
                    + file.alt.len()
                    + some(file.path.as_ref())
            }
            Item::Entry(entry) => self.note_entry(entry),
            Item::MenuLink(link) => {
                self.menu_links.push(link.clone());
                let to = match &link.to {
                    LinkTo::Entry(text) | LinkTo::Address(text) | LinkTo::Unknown(text) => {
                        text.len()
                    }
                    LinkTo::Term(set, number) => set.len() + number.len(),
                };
                link.id.len()
                    + link.title.len()
                    + to
                    + some(link.menu.as_ref())
                    + some(link.parent.as_ref())
            }
            Item::Passed(passed) => {
                if let Some(count) = self.passed.get_mut(&passed.what) {
                    *count += 1;
                    return true;
                }
                // The names come from the file: past a hundred of them, the rest are one.
                let what = if self.passed.len() < 100 {
                    passed.what.clone()
                } else {
                    "something else".to_owned()
                };
                let held = what.len();
                *self.passed.entry(what).or_default() += 1;
                held
            }
        };
        self.held = self.held.saturating_add(held + EACH);
        self.held <= most
    }

    fn note_entry(&mut self, entry: &Entry) -> usize {
        let mut held = 0;
        for named in &entry.terms {
            let id = named.id();
            if let Slot::Vacant(slot) = self.terms.entry(id) {
                held += 2 * slot.key().len() + named.name.len() + EACH;
                slot.insert(Term {
                    set: named.set.clone(),
                    slug: named.slug.clone(),
                    name: named.name.clone(),
                    description: String::new(),
                    parent: None,
                    number: None,
                });
            }
        }
        self.entries.push(EntryFacts {
            id: entry.id.clone(),
            entry_type: entry.entry_type.clone(),
            title: entry.title.clone(),
            published: entry.state == EntryState::Published,
            author: entry.author.clone(),
            parent: entry.parent.clone(),
            path: entry.path.clone(),
            by_number: entry.by_number.clone(),
            day: entry.day,
            language: entry.language.clone(),
            group: entry.group.clone(),
            comments: entry.comments,
        });
        held + entry.id.len()
            + entry.title.len()
            + entry.entry_type.len()
            + [
                &entry.path,
                &entry.author,
                &entry.parent,
                &entry.by_number,
                &entry.language,
                &entry.group,
            ]
            .into_iter()
            .map(|text| some(text.as_ref()))
            .sum::<usize>()
    }

    /// The file of the old site's library `named` is: by its number, else by its address, which
    /// may be that of a smaller copy (`cat-300x200.jpg`).
    pub fn file(&self, named: &ImageRef) -> Option<&File> {
        let key = file_key(&named.address);
        let by_id = named.id.as_ref().and_then(|id| self.files.get(id));
        by_id.or_else(|| {
            let id = self
                .file_at
                .get(key)
                .or_else(|| self.file_at.get(&whole_name(key)?))?;
            self.files.get(id)
        })
    }

    /// Read `path` with `source` and note everything in it; `also` sees each item too.
    pub fn of_file(
        source: &dyn Source,
        path: &Path,
        limits: &Limits,
        mut also: impl FnMut(&Item),
    ) -> Result<Self, ReadError> {
        let mut survey = Self::default();
        let mut full = false;
        let digest = read_file(source, path, limits, |item| {
            if !survey.note(&item, limits.survey) {
                full = true;
                return ControlFlow::Break(());
            }
            also(&item);
            ControlFlow::Continue(())
        })?;
        if full {
            return Err(ReadError::Limit {
                at: 0,
                what: "it names more than an import keeps in memory",
            });
        }
        survey.digest = digest.unwrap_or_default();
        // Where translations are held together, the languages are no terms.
        if survey.entries.iter().any(|entry| entry.group.is_some()) {
            survey.terms.retain(|_, term| term.set != "language");
        }
        Ok(survey)
    }
}

/// `address` without its scheme and query.
fn file_key(address: &str) -> &str {
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .unwrap_or(address);
    rest.split(['?', '#']).next().unwrap_or_default()
}

/// The name of the image `key` is a smaller copy of: without `-<width>x<height>`.
fn whole_name(key: &str) -> Option<String> {
    let (stem, extension) = key.rsplit_once('.')?;
    let (name, size) = stem.rsplit_once('-')?;
    let (width, height) = size.split_once('x')?;
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    (number(width) && number(height)).then(|| format!("{name}.{extension}"))
}

/// A reader that keeps the digest of what it gave.
struct Digesting<R> {
    inner: R,
    digest: Sha256,
}

impl<R: Read> Read for Digesting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.digest.update(&buf[..read]);
        Ok(read)
    }
}

/// Read the file at `path` with `source`, giving each item to `each`: the digest of its bytes,
/// or `None` when `each` stopped before its end.
pub fn read_file(
    source: &dyn Source,
    path: &Path,
    limits: &Limits,
    mut each: impl FnMut(Item) -> ControlFlow<()>,
) -> Result<Option<String>, ReadError> {
    // Asked before it is opened: opening a pipe would wait for whoever writes to it.
    if !std::fs::metadata(path)?.is_file() {
        return Err(ReadError::Unknown("it is not a file"));
    }
    let file = std::fs::File::open(path)?;
    let mut input = BufReader::with_capacity(
        64 * 1024,
        Digesting {
            inner: file,
            digest: Sha256::new(),
        },
    );
    let mut stopped = false;
    source.read(&mut input, limits, &mut |item| {
        let flow = each(item);
        stopped = flow.is_break();
        flow
    })?;
    Ok((!stopped).then(|| hex::encode(input.into_inner().digest.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_copy_of_an_image_is_that_image() {
        let mut survey = Survey::default();
        let file = File {
            id: "9".to_owned(),
            address: "https://old.example/u/cat-1.jpg".to_owned(),
            title: String::new(),
            alt: String::new(),
            path: None,
        };
        assert!(survey.note(&Item::File(file), 1_000));
        let at = |id: Option<&str>, address: &str| {
            survey
                .file(&ImageRef {
                    id: id.map(str::to_owned),
                    address: address.to_owned(),
                })
                .is_some()
        };
        assert!(at(None, "http://old.example/u/cat-1.jpg?x=1"));
        assert!(at(None, "https://old.example/u/cat-1-300x200.jpg"));
        assert!(at(Some("9"), "https://cdn.example/else.jpg"));
        assert!(!at(None, "https://old.example/u/cat-1-large.jpg"));
        assert!(!at(Some("8"), "https://old.example/u/dog.jpg"));
    }

    /// Seventy-first review BL16: a text that is kept and not counted is one a file can make as
    /// long, and name as often, as it likes.
    #[test]
    fn every_text_that_is_kept_counts() {
        const LONG: usize = 100_000;
        let long = || "x".repeat(LONG);
        let short = String::new;
        let site = |address, title| Item::Site(SiteInfo { address, title });
        let author = |id, name| Item::Author(Author { id, name });
        let menu = |id, name| Item::Menu(Menu { id, name });
        let file = |id, address, title, alt| {
            Item::File(File {
                id,
                address,
                title,
                alt,
                path: None,
            })
        };
        let with_page = Item::File(File {
            id: short(),
            address: short(),
            title: short(),
            alt: short(),
            path: Some(long()),
        });
        let term = |field: usize| {
            let at = |own: usize| if own == field { long() } else { short() };
            Item::Term(Term {
                set: at(0),
                slug: at(1),
                name: at(2),
                description: at(3),
                parent: Some(at(4)),
                number: Some(at(5)),
            })
        };
        let entry = |field: usize| {
            let at = |own: usize| if own == field { long() } else { short() };
            Item::Entry(Box::new(Entry {
                id: at(0),
                entry_type: at(1),
                title: at(2),
                state: EntryState::Published,
                author: Some(at(3)),
                created: None,
                excerpt: short(),
                body: short(),
                parent: Some(at(4)),
                terms: vec![crate::TermRef {
                    set: at(5),
                    slug: at(6),
                    name: at(7),
                }],
                image: None,
                path: Some(at(8)),
                by_number: Some(at(9)),
                language: Some(at(10)),
                group: Some(at(11)),
                day: None,
                password: false,
                comments: 0,
                own: Vec::new(),
            }))
        };
        let link = |field: usize, to: LinkTo| {
            let at = |own: usize| if own == field { long() } else { short() };
            Item::MenuLink(MenuLink {
                id: at(0),
                menu: Some(at(1)),
                title: at(2),
                to,
                parent: Some(at(3)),
                position: 0,
            })
        };
        let nowhere = || LinkTo::Address(short());
        let mut items = vec![
            site(long(), short()),
            site(short(), long()),
            author(long(), short()),
            author(short(), long()),
            menu(long(), short()),
            menu(short(), long()),
            file(long(), short(), short(), short()),
            file(short(), long(), short(), short()),
            file(short(), short(), long(), short()),
            file(short(), short(), short(), long()),
            Item::Passed(crate::Passed { what: long() }),
            link(9, LinkTo::Entry(long())),
            link(9, LinkTo::Address(long())),
            link(9, LinkTo::Unknown(long())),
            link(9, LinkTo::Term(long(), short())),
            link(9, LinkTo::Term(short(), long())),
        ];
        items.extend((0..6).map(term));
        items.push(with_page);
        items.extend((0..12).map(entry));
        items.extend((0..4).map(|field| link(field, nowhere())));
        for (number, item) in items.iter().enumerate() {
            let mut survey = Survey::default();
            survey.note(item, usize::MAX);
            assert!(survey.held >= LONG, "{number}: {}", survey.held);
            assert!(!Survey::default().note(item, LONG), "{number}");
        }
    }

    #[test]
    fn a_survey_holds_only_so_much() {
        let mut survey = Survey::default();
        let author = |id: &str| {
            Item::Author(Author {
                id: id.to_owned(),
                name: String::new(),
            })
        };
        assert!(survey.note(&author("a"), 500));
        assert!(survey.note(&author("b"), 500));
        assert!(!survey.note(&author("c"), 500));
    }
}
