//! What a run would do: the file read twice, everything it names given a place, every entry
//! mapped as the run maps it. Nothing is written, no file is fetched.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Identifier, Result, Text};
use corlith_import::{
    Entry, Kind, LinkTo, Mapping, Source, Survey, Term, foreign_key, plain_line, source_named,
};
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use super::entry::{self, Known, Old};
use super::links::{self, What};
use super::places::{self, Lead, Places, SetPlace, TypePlace, shown};
use super::{Reads, RunInput};
use crate::imports::Record;

/// How many foreign ids are looked up at a time.
const AT_ONCE: usize = 200;
/// Said of an entry whose original did not come.
pub(super) const ORIGINAL_MISSING: &str =
    "not imported: the entry it is a translation of was not brought";
/// How many different things are told, of what a run changes and of the addresses that clash.
const MAX_TOLD: usize = 200;

/// What became of the things of one kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub(super) struct Count {
    /// How many the file holds.
    pub found: u64,
    pub new: u64,
    /// Brought before, and different in this file.
    pub updated: u64,
    pub unchanged: u64,
    /// Here already before any import, and used.
    pub used: u64,
    /// Changed or deleted here since: left as it is.
    pub kept: u64,
    pub not_imported: u64,
}

impl Count {
    /// Of the old library's files: what the file holds, and what is known of it before any comes.
    pub(super) fn files(&mut self, survey: &Survey, known: &Known) {
        self.found = survey.files.len() as u64;
        self.unchanged = known.files.len() as u64;
        self.kept = known.files_gone.len() as u64;
    }

    /// What nothing else was said of was not imported.
    pub(super) fn rest_not_imported(&mut self) {
        let told = self.new + self.updated + self.unchanged + self.used + self.kept;
        self.not_imported = self.found.saturating_sub(told);
    }
}

/// What a run counts and tells.
#[derive(Debug, Clone, Default)]
pub(super) struct Tally {
    pub counts: BTreeMap<String, Count>,
    /// What does not come as it was → in how many entries.
    pub changes: BTreeMap<String, u64>,
    pub clashes: Vec<String>,
    pub clashed: u64,
}

impl Tally {
    pub(super) fn of(&mut self, what: &str) -> &mut Count {
        self.counts.entry(what.to_owned()).or_default()
    }

    pub(super) fn changed(&mut self, note: &str) {
        if self.changes.len() < MAX_TOLD || self.changes.contains_key(note) {
            *self.changes.entry(note.to_owned()).or_default() += 1;
        }
    }

    pub(super) fn clash(&mut self, what: String) {
        self.clashed += 1;
        if self.clashes.len() < MAX_TOLD {
            self.clashes.push(what);
        }
    }
}

pub(super) fn entries_of(entry_type: &str) -> String {
    format!("entries of type {}", shown(entry_type))
}

pub(super) fn terms_of(set: &str) -> String {
    format!("terms of {}", shown(set))
}

pub(super) const FILES: &str = "files";
pub(super) const MENUS: &str = "menus";
pub(super) const LINKS: &str = "menu links";
pub(super) const ADDRESSES: &str = "old addresses";
pub(super) const OF_FILES: &str = "old addresses of files";

/// What a run carries out.
pub(super) struct Plan {
    pub source: &'static dyn Source,
    pub path: String,
    /// The old site, as records name it.
    pub of_site: String,
    pub survey: Survey,
    /// The number of a term there → its id in the survey.
    pub term_numbers: BTreeMap<String, String>,
    pub places: Places,
    /// The hosts files are fetched from; `None`: none are fetched.
    pub hosts: Option<Vec<String>>,
    pub limit: Option<u64>,
    /// What it would do, as far as reading tells.
    pub tally: Tally,
    /// What does not come, in lines.
    pub without: Vec<String>,
}

impl Plan {
    pub(super) fn from(&self) -> (&str, &str) {
        (self.source.name(), &self.of_site)
    }

    pub(super) fn old<'a>(&'a self, known: &'a Known) -> Old<'a> {
        Old {
            survey: &self.survey,
            known,
            sets: &self.places.sets,
            term_numbers: &self.term_numbers,
            coming: None,
            stood_in: Cell::new(false),
        }
    }

    /// The entries something else names: what they became is kept at hand.
    pub(super) fn named_entries(&self) -> BTreeSet<&str> {
        if self.places.any_entry_named() {
            return self.survey.entries.iter().map(|e| e.id.as_str()).collect();
        }
        let parents = self
            .survey
            .entries
            .iter()
            .filter_map(|entry| entry.parent.as_deref());
        let linked = self
            .survey
            .menu_links
            .iter()
            .filter_map(|link| match &link.to {
                LinkTo::Entry(id) => Some(id.as_str()),
                _ => None,
            });
        parents.chain(linked).collect()
    }
}

fn invalid(field: &'static str, why: impl Into<String>) -> Error {
    Error::invalid(field, Text::plain(why))
}

/// The hosts `input` names, checked.
fn hosts(input: &RunInput) -> Result<Option<Vec<String>>> {
    if !input.fetch_media {
        if !input.media_hosts.is_empty() {
            return Err(invalid(
                "media_hosts",
                "a host is named only with --fetch-media",
            ));
        }
        return Ok(None);
    }
    if input.media_hosts.is_empty() {
        return Err(invalid(
            "media_hosts",
            "say which hosts files may be fetched from: --media-host old.example.com",
        ));
    }
    let hosts = input
        .media_hosts
        .iter()
        .map(|host| {
            let host = host.trim().to_ascii_lowercase();
            let read = crate::imports::web_host(&format!("https://{host}/"));
            read.filter(|read| *read == host).ok_or_else(|| {
                invalid(
                    "media_hosts",
                    format!("`{}` is not a host (old.example.com)", shown(&host)),
                )
            })
        })
        .collect::<Result<_>>()?;
    Ok(Some(hosts))
}

/// What `ids` of `kind` became, by foreign key.
pub(super) async fn records_of<'a>(
    site: &Reads<'_>,
    from: (&str, &str),
    kind: Kind,
    ids: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<String, Record>> {
    let keys: BTreeSet<String> = ids.map(foreign_key).collect();
    let keys: Vec<String> = keys.into_iter().collect();
    let mut found = BTreeMap::new();
    for chunk in keys.chunks(AT_ONCE) {
        found.extend(site.import_records(from, kind, chunk).await?);
    }
    Ok(found)
}

/// The item a record names, if it still is here: of a translation, the item it is one of.
pub(super) async fn item_here(site: &Reads<'_>, record: &Record) -> Result<Option<Uuid>> {
    let Ok(id) = Uuid::try_parse(&record.target) else {
        return Ok(None);
    };
    Ok(site
        .import_stands(id)
        .await?
        .map(|stands| stands.original.unwrap_or(id)))
}

/// The files brought already: those that are here still, and those deleted here since.
pub(super) async fn files_here(
    site: &Reads<'_>,
    from: (&str, &str),
    survey: &Survey,
    known: &mut Known,
) -> Result<()> {
    let ids = survey.files.keys().map(String::as_str);
    for (key, record) in records_of(site, from, Kind::File, ids).await? {
        if let Ok(id) = Uuid::try_parse(&record.target)
            && site.import_file_is_here(id).await?
        {
            known.files.insert(key, id);
        } else {
            known.files_gone.insert(key);
        }
    }
    Ok(())
}

/// The terms of sets that have a place, each after the one it is below. Those below one another
/// in a circle come last, and lose what they are below.
pub(super) fn ordered<'a>(survey: &'a Survey, places: &Places) -> Vec<(&'a Term, Option<String>)> {
    let mut below: BTreeMap<Option<String>, Vec<&Term>> = BTreeMap::new();
    let mut all = 0;
    for term in survey.terms.values() {
        if !places.sets.contains_key(&term.set) {
            continue;
        }
        all += 1;
        let parent = term
            .parent
            .as_ref()
            .map(|slug| format!("{}/{slug}", term.set))
            .filter(|id| survey.terms.contains_key(id));
        below.entry(parent).or_default().push(term);
    }
    let mut out: Vec<(&Term, Option<String>)> = Vec::with_capacity(all);
    let mut next: Vec<(&Term, Option<String>)> = below
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .map(|term| (term, None))
        .collect();
    while !next.is_empty() {
        let mut after = Vec::new();
        for (term, _) in &next {
            let id = term.id();
            for child in below.remove(&Some(id.clone())).unwrap_or_default() {
                after.push((child, Some(id.clone())));
            }
        }
        out.append(&mut next);
        next = after;
    }
    out.extend(below.into_values().flatten().map(|term| (term, None)));
    out
}

/// The name of a term here.
pub(super) fn term_title(term: &Term) -> String {
    let name = plain_line(&term.name, corlith_entity::MAX_TITLE_CHARS);
    if name.is_empty() {
        plain_line(&term.slug, corlith_entity::MAX_TITLE_CHARS)
    } else {
        name
    }
}

/// The terms of a set as they are, by what they are below and their name: one that has the name
/// already is used.
pub(super) type Here = BTreeMap<(Option<Uuid>, String), Uuid>;

pub(super) async fn terms_here(site: &Reads<'_>, place: &SetPlace) -> Result<Here> {
    let mut here = Here::new();
    for term in site.import_terms(&place.subtype).await? {
        let parent = term.parent.filter(|_| place.hierarchical);
        here.entry((parent, term.title.to_lowercase()))
            .or_insert(term.id);
    }
    Ok(here)
}

/// The addresses of the file that can lead to what they led to: only those of a published entry
/// that is published here too.
pub(super) fn addresses_of<'a>(
    plan_places: &Places,
    entry: &'a corlith_import::EntryFacts,
) -> impl Iterator<Item = &'a str> {
    let kept = plan_places
        .of(&entry.entry_type, &entry.id)
        .is_some_and(|place| entry.published && !place.staged);
    [entry.path.as_deref(), entry.by_number.as_deref()]
        .into_iter()
        .flatten()
        .filter(move |_| kept)
}

/// The addresses of file `file`: its own, and that of the page it had.
pub(super) fn addresses_of_file(host: &str, file: &corlith_import::File) -> BTreeSet<String> {
    let own = file
        .address
        .strip_prefix("https://")
        .or_else(|| file.address.strip_prefix("http://"))
        .and_then(|rest| rest.split_once('/'))
        .filter(|(of, path)| of.eq_ignore_ascii_case(host) && !path.contains(['?', '#']))
        .map(|(_, path)| format!("/{path}"));
    file.path.clone().into_iter().chain(own).collect()
}

pub(super) async fn plan(site: &Reads<'_>, input: RunInput) -> Result<Plan> {
    if !site.by_operator() {
        return Err(Error::access_denied(super::ON_THE_SERVER));
    }
    site.require(crate::imports::IMPORT_ADMINISTER).await?;
    let name = input.source.as_deref().unwrap_or("wordpress-export");
    let source = source_named(name).ok_or_else(|| {
        let known: Vec<&str> = corlith_import::SOURCES.iter().map(|s| s.name()).collect();
        invalid("source", format!("one of: {}", known.join(", ")))
    })?;
    if input.limit == Some(0) {
        return Err(invalid("limit", "at least 1"));
    }
    let hosts = hosts(&input)?;
    let mapping = match &input.map {
        Some(path) => site.import_mapping(path).await?,
        None => Mapping::default(),
    };
    let survey = site.import_survey(source, &input.export_file).await?;
    let places = places::places(site, &survey, &mapping).await?;
    let term_numbers = survey
        .terms
        .values()
        .filter_map(|term| Some((term.number.clone()?, term.id())))
        .collect();
    let mut plan = Plan {
        source,
        path: input.export_file,
        of_site: foreign_key(&survey.site.address),
        without: Vec::new(),
        survey,
        places,
        hosts,
        limit: input.limit,
        tally: Tally::default(),
        term_numbers,
    };
    let mut known = Known::default();
    let mut tally = Tally::default();
    Box::pin(terms(site, &plan, &mut known, &mut tally)).await?;
    let used = Box::pin(entries(site, &plan, &mut known, &mut tally)).await?;
    Box::pin(menus(site, &plan, &known, &mut tally)).await?;
    Box::pin(addresses(site, &plan, &known, &used.files, &mut tally)).await?;
    plan.without = without(&plan, &used, &known);
    plan.tally = tally;
    Ok(plan)
}

async fn terms(site: &Reads<'_>, plan: &Plan, known: &mut Known, tally: &mut Tally) -> Result<()> {
    for term in plan.survey.terms.values() {
        let count = tally.of(&terms_of(&term.set));
        count.found += 1;
        if !plan.places.sets.contains_key(&term.set) {
            count.not_imported += 1;
        }
    }
    let ids: Vec<String> = plan.survey.terms.keys().cloned().collect();
    let records = records_of(
        site,
        plan.from(),
        Kind::Term,
        ids.iter().map(String::as_str),
    )
    .await?;
    let mut here: BTreeMap<&str, Here> = BTreeMap::new();
    for (set, place) in &plan.places.sets {
        here.insert(set, terms_here(site, place).await?);
    }
    for (term, parent) in ordered(&plan.survey, &plan.places) {
        let key = foreign_key(&term.id());
        let count = tally.of(&terms_of(&term.set));
        if let Some(record) = records.get(&key) {
            // What this file says of it otherwise is found as the run writes it.
            match item_here(site, record).await? {
                Some(id) => {
                    count.unchanged += 1;
                    known.terms.insert(key, id);
                }
                None => count.kept += 1,
            }
            continue;
        }
        let parent = parent.and_then(|id| known.terms.get(&foreign_key(&id)).copied());
        let hierarchical = plan
            .places
            .sets
            .get(&term.set)
            .is_some_and(|place| place.hierarchical);
        let at = (
            parent.filter(|_| hierarchical),
            term_title(term).to_lowercase(),
        );
        let found = here
            .get(term.set.as_str())
            .and_then(|here| here.get(&at))
            .copied();
        match found {
            Some(id) => {
                count.used += 1;
                known.terms.insert(key, id);
            }
            None => {
                count.new += 1;
                // A stand-in for the term the run makes.
                let id = Uuid::now_v7();
                known.terms.insert(key, id);
                if let Some(here) = here.get_mut(term.set.as_str()) {
                    here.insert(at, id);
                }
            }
        }
    }
    Ok(())
}

/// What entries use that is told of the file as a whole.
#[derive(Default)]
struct Used {
    /// The files of the old site that entries show.
    files: BTreeSet<String>,
    /// How many entries have a value of their own the mapping file has no line for, by type and
    /// name.
    unsaid: BTreeMap<(String, String), u64>,
    /// How many more names there are.
    more: u64,
}

impl Used {
    /// Note the names of `entry`'s own values that nothing was said of. One that begins with `_`
    /// is a program's own by the custom of the old one: `import.inspect` alone lists it.
    fn unsaid(&mut self, place: &TypePlace, entry: &Entry) {
        let names: BTreeSet<&str> = entry
            .own
            .iter()
            .map(|own| own.name.as_str())
            .filter(|name| !name.starts_with('_') && !place.said.contains(*name))
            .collect();
        for name in names {
            let at = (shown(&entry.entry_type), shown(name));
            if self.unsaid.len() < MAX_TOLD || self.unsaid.contains_key(&at) {
                *self.unsaid.entry(at).or_default() += 1;
            } else {
                self.more += 1;
            }
        }
    }
}

/// Every entry mapped as the run maps it.
async fn entries(
    site: &Reads<'_>,
    plan: &Plan,
    known: &mut Known,
    tally: &mut Tally,
) -> Result<Used> {
    files_here(site, plan.from(), &plan.survey, known).await?;
    let named = plan.named_entries();
    let records = records_of(site, plan.from(), Kind::Entry, named.iter().copied()).await?;
    for facts in &plan.survey.entries {
        if !named.contains(facts.id.as_str()) {
            continue;
        }
        let Some(place) = plan.places.of(&facts.entry_type, &facts.id) else {
            continue;
        };
        let key = foreign_key(&facts.id);
        let id = match records.get(&key) {
            Some(record) => item_here(site, record).await?,
            None => Some(Uuid::now_v7()),
        };
        if let Some(id) = id {
            known
                .entries
                .insert(key, (place.subtype.name.to_string(), id));
        }
    }
    let mut used = Used::default();
    let mut seen = BTreeSet::new();
    let mut reading = site.import_entries(plan.source, &plan.path)?;
    while let Some(entry) = reading.next().await {
        let what = entries_of(&entry.entry_type);
        tally.of(&what).found += 1;
        let key = foreign_key(&entry.id);
        let place = plan.places.of(&entry.entry_type, &entry.id);
        let Some(place) = place.filter(|_| seen.insert(key.clone())) else {
            tally.of(&what).not_imported += 1;
            continue;
        };
        used.unsaid(place, &entry);
        let joined = plan.places.joined.get(&entry.id);
        if let Some(joined) = joined
            && !known.entries.contains_key(&foreign_key(&joined.original))
        {
            tally.of(&what).not_imported += 1;
            tally.changed(ORIGINAL_MISSING);
            continue;
        }
        let (mapped, stood_in) = {
            let old = Old {
                coming: plan.hosts.as_deref(),
                ..plan.old(known)
            };
            let mapped = entry::body_of(&entry).and_then(|body| {
                used.files
                    .extend(entry::files_of(place, &entry, &body, &old));
                let language = joined.map(|joined| joined.language.as_str());
                entry::mapped(place, &entry, &body, &old, language)
            });
            (mapped, old.stood_in.get())
        };
        let mapped = match mapped {
            Ok(mapped) => mapped,
            Err(why) => {
                tally.of(&what).not_imported += 1;
                tally.changed(&format!("not imported: {why}"));
                continue;
            }
        };
        for note in &mapped.notes {
            tally.changed(note);
        }
        let record = site
            .import_records(plan.from(), Kind::Entry, std::slice::from_ref(&key))
            .await?
            .remove(&key);
        let count = tally.of(&what);
        let Some(record) = record else {
            count.new += 1;
            continue;
        };
        let stands = match Uuid::try_parse(&record.target) {
            Ok(id) => site.import_stands(id).await?,
            Err(_) => None,
        };
        match stands {
            None => count.kept += 1,
            Some(_) if !stood_in && record.digest == mapped.digest => count.unchanged += 1,
            Some(stands)
                if Some(stands.revision) != record.revision
                    || stands.original.is_some() != joined.is_some() =>
            {
                count.kept += 1;
            }
            Some(_) => count.updated += 1,
        }
    }
    reading.end(&plan.survey.digest).await?;
    let files = tally.of(FILES);
    files.files(&plan.survey, known);
    if let Some(hosts) = &plan.hosts {
        files.new = used
            .files
            .iter()
            .filter(|id| known.may_come(id))
            .filter_map(|id| crate::imports::web_host(&plan.survey.files.get(id)?.address))
            .filter(|host| hosts.contains(host))
            .count() as u64;
    }
    files.rest_not_imported();
    Ok(used)
}

async fn menus(site: &Reads<'_>, plan: &Plan, known: &Known, tally: &mut Tally) -> Result<()> {
    if plan.survey.menus.is_empty() && plan.survey.menu_links.is_empty() {
        return Ok(());
    }
    let stored = site.menus().await?;
    let count = tally.of(MENUS);
    for menu in plan.survey.menus.values() {
        count.found += 1;
        match plan.places.menus.get(&menu.id) {
            None => count.not_imported += 1,
            Some(place) => {
                let here = Identifier::new(&place.name)
                    .is_ok_and(|name| stored.iter().any(|menu| menu.name == name));
                if here {
                    count.used += 1;
                } else {
                    count.new += 1;
                }
            }
        }
    }
    let ids = plan.survey.menu_links.iter().map(|link| link.id.as_str());
    let records = records_of(site, plan.from(), Kind::MenuLink, ids).await?;
    tally.of(LINKS).found += plan.survey.menu_links.len() as u64;
    let placed = |link: &&corlith_import::MenuLink| {
        link.menu
            .as_ref()
            .is_some_and(|menu| plan.places.menus.contains_key(menu))
    };
    let nowhere = plan.survey.menu_links.iter().filter(|link| !placed(link));
    tally.of(LINKS).not_imported += nowhere.count() as u64;
    for menu in plan.survey.menus.values() {
        let Some(place) = plan.places.menus.get(&menu.id) else {
            continue;
        };
        let here = stored.iter().find(|menu| menu.name.as_str() == place.name);
        let links = here.map(|menu| menu.links.as_slice()).unwrap_or_default();
        for decision in links::decide(plan, known, menu, links, &records) {
            let count = tally.of(LINKS);
            match &decision.what {
                What::New(_) => count.new += 1,
                What::Update(..) => count.updated += 1,
                What::Known(..) | What::Unchanged => count.unchanged += 1,
                What::Kept(_) => count.kept += 1,
                What::Refused(_) => count.not_imported += 1,
            }
            if let Some(note) = decision.note {
                tally.changed(note);
            }
            match &decision.what {
                What::Refused(why) => tally.changed(&format!("not imported: {why}")),
                What::Kept(why) => tally.changed(&format!("a link: {why}")),
                _ => {}
            }
        }
    }
    Ok(())
}

/// An address the run would keep.
struct Kept<'a> {
    path: String,
    title: &'a str,
    what: &'static str,
    /// The language of the translation that answered at it.
    language: Option<&'a str>,
}

/// Every address of the file that would lead somewhere here, in the order a run keeps them.
fn kept_addresses<'a>(plan: &'a Plan, known: &Known, used: &BTreeSet<String>) -> Vec<Kept<'a>> {
    let mut all = Vec::new();
    for entry in &plan.survey.entries {
        let joined = plan.places.joined.get(&entry.id);
        for path in addresses_of(&plan.places, entry) {
            all.push(Kept {
                path: path.to_owned(),
                title: &entry.title,
                what: ADDRESSES,
                language: joined.map(|joined| joined.language.as_str()),
            });
        }
    }
    let term_comes = |id: &str| known.terms.contains_key(&foreign_key(id));
    for other in &plan.places.others {
        if !matches!(&other.lead, Lead::Term(id) if !term_comes(id)) {
            all.push(Kept {
                path: other.path.clone(),
                title: &other.title,
                what: other.what,
                language: None,
            });
        }
    }
    if plan.places.file_addresses {
        for (id, file) in &plan.survey.files {
            let comes = known.files.contains_key(&foreign_key(id))
                || (used.contains(id)
                    && known.may_come(id)
                    && plan.hosts.as_ref().is_some_and(|hosts| {
                        crate::imports::web_host(&file.address)
                            .is_some_and(|host| hosts.contains(&host))
                    }));
            if comes {
                for path in addresses_of_file(plan.survey.site.host(), file) {
                    all.push(Kept {
                        path,
                        title: &file.title,
                        what: OF_FILES,
                        language: None,
                    });
                }
            }
        }
    }
    all
}

async fn addresses(
    site: &Reads<'_>,
    plan: &Plan,
    known: &Known,
    used: &BTreeSet<String>,
    tally: &mut Tally,
) -> Result<()> {
    let all = kept_addresses(plan, known, used);
    let ids = all.iter().map(|kept| kept.path.as_str());
    let records = records_of(site, plan.from(), Kind::Address, ids).await?;
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for kept in &all {
        let path = kept.path.as_str();
        tally.of(kept.what).found += 1;
        if let Some(first) = seen.insert(path, kept.title) {
            tally.of(kept.what).not_imported += 1;
            tally.clash(format!(
                "{}: both `{}` and `{}` answered at it",
                shown(path),
                shown(first),
                shown(kept.title)
            ));
            continue;
        }
        if records.contains_key(&foreign_key(path)) {
            tally.of(kept.what).unchanged += 1;
            continue;
        }
        match site.address_clash(path, kept.language).await? {
            None => tally.of(kept.what).new += 1,
            Some(why) => {
                tally.of(kept.what).not_imported += 1;
                tally.clash(format!("{}: {why}", shown(path)));
            }
        }
    }
    Ok(())
}

/// What does not come, in lines.
fn without(plan: &Plan, used: &Used, known: &Known) -> Vec<String> {
    let mut lines = plan.places.without.clone();
    for ((entry_type, name), entries) in &used.unsaid {
        lines.push(format!(
            "the value `{name}` that {entries} entries of type `{entry_type}` have of their own: name a field for it, or `skip`, under `types.{entry_type}.custom` (corlith import inspect lists them all)"
        ));
    }
    if used.more > 0 {
        lines.push("values of other names that entries have of their own".to_owned());
    }
    let used = &used.files;
    for (what, count) in &plan.survey.passed {
        lines.push(format!(
            "{count} of `{}`: nothing here is like it",
            shown(what)
        ));
    }
    let comments: u64 = plan.survey.entries.iter().map(|e| e.comments).sum();
    if comments > 0 {
        lines.push(format!(
            "{comments} comments: Corlith has no comments to put them in"
        ));
    }
    let missing = used.iter().filter(|id| known.may_come(id)).count();
    if missing > 0 && plan.hosts.is_none() {
        lines.push(format!(
            "{missing} files that entries show: fetch them with --fetch-media --media-host {}",
            shown(plan.survey.site.host())
        ));
    }
    let unused = plan.survey.files.len().saturating_sub(used.len());
    if unused > 0 {
        lines.push(format!(
            "{unused} files of the old library that no imported entry shows: they are not fetched"
        ));
    }
    let staged: Vec<&str> = plan
        .places
        .types
        .values()
        .filter(|place| place.staged)
        .map(|place| place.subtype.name.as_str())
        .collect();
    if !staged.is_empty() {
        lines.push(format!(
            "what is published, of {}: the type goes through review, so its items come unpublished and their old addresses lead nowhere yet",
            staged.join(", ")
        ));
    }
    lines
}
