//! A run: terms, entries with the files they show and the addresses they had, menus. Each thing
//! is saved on its own with the record of what it became, so a run that ends anywhere goes on
//! from there. What the site refuses is said and passed over; only a failure of the site itself
//! ends a run.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Utc};
use corlith_core::{Error, Result};
use corlith_import::{Entry, Kind, LinkTo, foreign_key, plain_line};
use corlith_paths::menu::{LinkTarget, MAX_DEPTH, MAX_POSITION, MAX_TITLE_CHARS, Menu, MenuLink};
use corlith_paths::target::{LinkUrl, Target, parse_link};
use serde_json::json;
use uuid::Uuid;

use super::super::{ItemChangeRequest, NewItemRequest, Reads, Writes};
use super::entry::{self, Known, Mapped};
use super::places::{Owner, TypePlace, shown};
use super::plan::{
    ADDRESSES, FILES, LINKS, MENUS, Plan, Tally, entries_of, files_here, item_here, ordered,
    records_of, term_title, terms_here, terms_of,
};
use crate::governance::actions;
use crate::imports::{self, Foreign, Lease, Message, NewRun, Record, State};
use crate::paths::KeptAddress;
use crate::terms::TERM;

/// How often the file is read again for entries below others that come later in it.
const MAX_PASSES: usize = 16;
/// How many messages wait to be stored.
const MESSAGES_AT_ONCE: usize = 50;

/// The first year every database holds dates of (MySQL's `DATETIME` begins with it). An entry of an
/// earlier one, as a program writes when it has none, is made with the date of the import.
const EARLIEST_YEAR: i32 = 1000;

const NOT_IMPORTED: &str = "not_imported";
const CHANGED: &str = "changed";
const NOTE: &str = "note";

/// Why the site refused something, if `error` is a refusal and no failure.
fn refusal(error: &Error) -> Option<String> {
    match error {
        Error::Validation(_) | Error::Conflict(_) | Error::AccessDenied(_) | Error::NotFound(_) => {
            Some(plain_line(&error.to_string(), 400))
        }
        _ => None,
    }
}

/// What a run came to.
pub(super) struct Done {
    pub run: Uuid,
    pub state: State,
    pub tally: Tally,
    pub messages: u64,
}

struct Engine<'a> {
    site: &'a Writes<'a>,
    reads: Reads<'a>,
    plan: &'a Plan,
    lease: Lease,
    known: Known,
    tally: Tally,
    waiting: Vec<Message>,
    /// Messages said, kept or not.
    said: u64,
    /// Entries created or updated.
    saved: u64,
    /// Files that could not be fetched: asked for once.
    unfetched: BTreeSet<String>,
}

pub(super) async fn run(site: &Writes<'_>, plan: &Plan) -> Result<Done> {
    let new = NewRun {
        source: plan.source.name().to_owned(),
        site: plan.of_site.clone(),
        file: plan
            .path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned(),
        digest: plan.survey.digest.clone(),
    };
    let summary = json!({
        "source": new.source,
        "site": new.site,
        "digest": new.digest,
        "fetch_media": plan.hosts.is_some(),
        "limit": plan.limit,
    });
    let lease = site.begin_import(&new, summary).await?;
    let mut engine = Engine {
        site,
        reads: site.reading(),
        plan,
        lease,
        known: Known::default(),
        tally: Tally::default(),
        waiting: Vec::new(),
        said: 0,
        saved: 0,
        unfetched: BTreeSet::new(),
    };
    let worked = Box::pin(engine.work()).await;
    let state = match &worked {
        Ok(state) => *state,
        Err(_) => State::Stopped,
    };
    let kept = engine.keep().await;
    let counts = json!(engine.tally.counts);
    let ended = site
        .end_import(
            actions::IMPORT_RUN,
            &engine.lease,
            state,
            Some(&counts),
            json!({ "counts": counts, "messages": engine.said }),
        )
        .await;
    // What ended the work is told before what its end met.
    worked?;
    kept?;
    ended?;
    Ok(Done {
        run: engine.lease.run(),
        state,
        tally: engine.tally,
        messages: engine.said,
    })
}

impl Engine<'_> {
    async fn work(&mut self) -> Result<State> {
        for line in &self.plan.without {
            self.waiting.push(Message {
                level: NOT_IMPORTED,
                kind: "file",
                foreign_id: String::new(),
                title: String::new(),
                text: line.clone(),
            });
        }
        self.said = self.waiting.len() as u64;
        Box::pin(self.terms()).await?;
        self.prepare().await?;
        if Box::pin(self.entries()).await? {
            return Ok(State::Limited);
        }
        Box::pin(self.menus()).await?;
        self.tally.of(FILES).rest_not_imported();
        Ok(State::Completed)
    }

    fn foreign(&self, kind: Kind, id: &str) -> Foreign {
        let (source, site) = self.plan.from();
        Foreign {
            source: source.to_owned(),
            site: site.to_owned(),
            kind,
            id: foreign_key(id),
        }
    }

    /// The log of a revision an import writes: where it came from.
    fn log(&self, kind: Kind, id: &str) -> String {
        format!(
            "Imported: {} {} of {}",
            kind.name(),
            plain_line(&foreign_key(id), 100),
            plain_line(&self.plan.of_site, 100)
        )
    }

    fn record(&self, foreign: &Foreign, target_kind: &str, target_type: String) -> Record {
        Record {
            id: Uuid::now_v7(),
            kind: foreign.kind.name().to_owned(),
            foreign_id: foreign.id.clone(),
            target_kind: target_kind.to_owned(),
            target_type,
            target: String::new(),
            digest: String::new(),
            revision: None,
            run: self.lease.run(),
            made: true,
        }
    }

    async fn recorded(&self, foreign: &Foreign) -> Result<Option<Record>> {
        Ok(self
            .reads
            .import_records(
                self.plan.from(),
                foreign.kind,
                std::slice::from_ref(&foreign.id),
            )
            .await?
            .remove(&foreign.id))
    }

    /// Store what waits to be told, and the counts so far.
    async fn keep(&mut self) -> Result<()> {
        let messages = std::mem::take(&mut self.waiting);
        let counts = json!(self.tally.counts);
        self.site.note_import(&self.lease, &counts, &messages).await
    }

    async fn say(
        &mut self,
        level: &'static str,
        (kind, id, title): (Kind, &str, &str),
        text: String,
    ) -> Result<()> {
        self.said += 1;
        if self.said > imports::MAX_MESSAGES {
            return Ok(());
        }
        self.waiting.push(Message {
            level,
            kind: kind.name(),
            foreign_id: id.to_owned(),
            title: title.to_owned(),
            text,
        });
        if self.waiting.len() >= MESSAGES_AT_ONCE {
            self.keep().await?;
        }
        Ok(())
    }

    // -- terms -----------------------------------------------------------------------------

    async fn terms(&mut self) -> Result<()> {
        let plan = self.plan;
        for term in plan.survey.terms.values() {
            let count = self.tally.of(&terms_of(&term.set));
            count.found += 1;
            if !plan.places.sets.contains_key(&term.set) {
                count.not_imported += 1;
            }
        }
        let mut here = BTreeMap::new();
        for (set, place) in &plan.places.sets {
            here.insert(set.as_str(), terms_here(&self.reads, place).await?);
        }
        for (term, parent) in ordered(&plan.survey, &plan.places) {
            let Some(place) = plan.places.sets.get(&term.set) else {
                continue;
            };
            self.lease.check().await?;
            let id = term.id();
            let title = term_title(term);
            let what = terms_of(&term.set);
            let foreign = self.foreign(Kind::Term, &id);
            let parent = parent.and_then(|id| self.known.terms.get(&foreign_key(&id)).copied());
            let mut notes = Vec::new();
            let description = match &place.description {
                Some(to) => {
                    let old = plan.old(&self.known);
                    entry::description(to, &term.description, &old, &mut notes).ok()
                }
                None => None,
            };
            let fields = entry::term_fields(parent, place.hierarchical, description);
            let digest = imports::digest(&json!([title, fields]));
            let stored = self.recorded(&foreign).await?;
            let at = (parent.filter(|_| place.hierarchical), title.to_lowercase());
            let found = here
                .get(term.set.as_str())
                .and_then(|here| here.get(&at))
                .copied();
            if stored.is_none()
                && let Some(found) = found
            {
                let mut record = self.record(
                    &foreign,
                    imports::ITEM,
                    format!("{TERM}/{}", place.subtype.name),
                );
                record.target = found.to_string();
                record.digest = digest;
                record.made = false;
                self.site.import_remember(&foreign, &record).await?;
                self.known.terms.insert(foreign.id, found);
                self.tally.of(&what).used += 1;
                continue;
            }
            let item = Item {
                entity_type: TERM,
                subtype: place.subtype.name.to_string(),
                title,
                fields,
                published: true,
                digest,
                created: None,
                owner: None,
            };
            let done =
                Box::pin(self.item((Kind::Term, &id, &term.name), &foreign, stored, item)).await?;
            done.count(self.tally.of(&what));
            if let Some(made) = done.id() {
                self.known.terms.insert(foreign.id, made);
                if let Some(here) = here.get_mut(term.set.as_str()) {
                    here.insert(at, made);
                }
            }
        }
        Ok(())
    }

    // -- entries ---------------------------------------------------------------------------

    /// What is needed at hand before entries are mapped.
    async fn prepare(&mut self) -> Result<()> {
        let plan = self.plan;
        files_here(&self.reads, plan.from(), &plan.survey, &mut self.known).await?;
        self.tally.of(FILES).files(&plan.survey, &self.known);
        for (id, file) in &plan.survey.files {
            if self.known.files_gone.contains(&foreign_key(id)) {
                let why = "it was deleted here since an import brought it: it is not fetched again";
                self.say(NOTE, (Kind::File, id, &file.title), why.to_owned())
                    .await?;
            }
        }
        let named = plan.named_entries();
        let records =
            records_of(&self.reads, plan.from(), Kind::Entry, named.iter().copied()).await?;
        for (key, record) in records {
            if let (Some(id), Some((_, of_type))) = (
                item_here(&self.reads, &record).await?,
                record.target_type.split_once('/'),
            ) {
                self.known.entries.insert(key, (of_type.to_owned(), id));
            }
        }
        Ok(())
    }

    /// Bring the entries: whether the limit ended it.
    async fn entries(&mut self) -> Result<bool> {
        let plan = self.plan;
        // What may still come, for entries below it to wait for.
        let coming: BTreeSet<String> = plan
            .survey
            .entries
            .iter()
            .filter(|entry| plan.places.types.contains_key(&entry.entry_type))
            .map(|entry| foreign_key(&entry.id))
            .collect();
        let mut finished: BTreeSet<String> = BTreeSet::new();
        let mut late: BTreeSet<String> = BTreeSet::new();
        for pass in 0..=MAX_PASSES {
            let first = pass == 0;
            let before = finished.len();
            // Nothing came in the last pass: the rest are below one another in a circle.
            let alone = pass == MAX_PASSES;
            let mut reading = self.reads.import_entries(plan.source, &plan.path)?;
            while let Some(entry) = reading.next().await {
                let key = foreign_key(&entry.id);
                if !first && !late.contains(&key) {
                    continue;
                }
                let what = entries_of(&entry.entry_type);
                if first {
                    self.tally.of(&what).found += 1;
                }
                let Some(place) = plan.places.types.get(&entry.entry_type) else {
                    self.tally.of(&what).not_imported += 1;
                    continue;
                };
                if finished.contains(&key) || (first && late.contains(&key)) {
                    if first {
                        self.tally.of(&what).not_imported += 1;
                        self.say(
                            NOT_IMPORTED,
                            (Kind::Entry, &entry.id, &entry.title),
                            "the file holds another entry with the same id before it".to_owned(),
                        )
                        .await?;
                    }
                    continue;
                }
                let waits = place.parent.is_some()
                    && !alone
                    && entry.parent.as_ref().is_some_and(|parent| {
                        let parent = foreign_key(parent);
                        coming.contains(&parent)
                            && !finished.contains(&parent)
                            && !self.known.entries.contains_key(&parent)
                    });
                if waits {
                    late.insert(key);
                    continue;
                }
                if plan.limit.is_some_and(|limit| self.saved >= limit) {
                    // The thread that reads ends when nobody takes what it reads.
                    return Ok(true);
                }
                Box::pin(self.entry(place, &entry)).await?;
                late.remove(&key);
                finished.insert(key);
            }
            reading.end(&plan.survey.digest).await?;
            if late.is_empty() {
                break;
            }
            if finished.len() == before {
                Box::pin(self.circle(&mut late, &mut finished)).await?;
                if plan.limit.is_some_and(|limit| self.saved >= limit) && !late.is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Bring one entry of those below one another in a circle, without what it is below: the
    /// others can follow it.
    async fn circle(
        &mut self,
        late: &mut BTreeSet<String>,
        finished: &mut BTreeSet<String>,
    ) -> Result<()> {
        let plan = self.plan;
        let mut reading = self.reads.import_entries(plan.source, &plan.path)?;
        while let Some(entry) = reading.next().await {
            let key = foreign_key(&entry.id);
            let Some(place) = plan.places.types.get(&entry.entry_type) else {
                continue;
            };
            if late.remove(&key) {
                if plan.limit.is_some_and(|limit| self.saved >= limit) {
                    late.insert(key);
                    return Ok(());
                }
                Box::pin(self.entry(place, &entry)).await?;
                finished.insert(key);
                return Ok(());
            }
        }
        Ok(())
    }

    fn owner(&self, entry: &Entry) -> Option<&Owner> {
        let places = &self.plan.places;
        entry
            .author
            .as_ref()
            .and_then(|author| places.owners.get(author))
            .or(places.anyone.as_ref())
    }

    async fn entry(&mut self, place: &TypePlace, entry: &Entry) -> Result<()> {
        let plan = self.plan;
        self.lease.check().await?;
        let what = entries_of(&entry.entry_type);
        let named = (Kind::Entry, entry.id.as_str(), entry.title.as_str());
        let owner = self.owner(entry).cloned();
        let read = match entry::body_of(entry) {
            Ok(read) => read,
            Err(why) => {
                self.tally.of(&what).not_imported += 1;
                return self.say(NOT_IMPORTED, named, why).await;
            }
        };
        if plan.hosts.is_some() {
            let files = entry::files_of(entry, &read, &plan.old(&self.known));
            for file in files {
                self.file(&file, owner.as_ref()).await?;
            }
        }
        let mapped = entry::mapped(place, entry, &read, &plan.old(&self.known));
        let Mapped {
            title,
            fields,
            published,
            notes,
            digest,
        } = match mapped {
            Ok(mapped) => mapped,
            Err(why) => {
                self.tally.of(&what).not_imported += 1;
                return self.say(NOT_IMPORTED, named, why).await;
            }
        };
        let foreign = self.foreign(Kind::Entry, &entry.id);
        let stored = self.recorded(&foreign).await?;
        let of_type = place.subtype.name.to_string();
        let item = Item {
            entity_type: crate::CONTENT,
            subtype: of_type.clone(),
            title,
            fields,
            published,
            digest,
            created: entry
                .created
                .filter(|at| *at <= Utc::now() && at.year() >= EARLIEST_YEAR),
            owner,
        };
        let done = Box::pin(self.item(named, &foreign, stored, item)).await?;
        done.count(self.tally.of(&what));
        if matches!(done, Outcome::New(_) | Outcome::Updated(_)) {
            self.saved += 1;
            for note in notes {
                self.tally.changed(&note);
                self.say(CHANGED, named, note).await?;
            }
        }
        if let Some(id) = done.id() {
            self.known.entries.insert(foreign.id, (of_type, id));
            if published && let Some(path) = &entry.path {
                self.address(path, id, &entry.title).await?;
            }
        }
        Ok(())
    }

    /// Bring file `id` of the old library, if it is not here and its host was named.
    async fn file(&mut self, id: &str, owner: Option<&Owner>) -> Result<()> {
        let plan = self.plan;
        let foreign = self.foreign(Kind::File, id);
        let (Some(file), Some(hosts)) = (plan.survey.files.get(id), &plan.hosts) else {
            return Ok(());
        };
        if self.known.files.contains_key(&foreign.id)
            || self.known.files_gone.contains(&foreign.id)
            || self.unfetched.contains(id)
        {
            return Ok(());
        }
        self.lease.check().await?;
        let name = file
            .address
            .split(['?', '#'])
            .next()
            .and_then(|path| path.rsplit('/').next())
            .unwrap_or_default()
            .to_owned();
        let fetched =
            Box::pin(
                self.site
                    .import_file(&file.address, hosts, name, owner.map(|(id, _)| *id)),
            )
            .await;
        match fetched {
            Ok((stored, made)) => {
                let mut record = self.record(&foreign, imports::FILE, String::new());
                record.target = stored.to_string();
                // One its owner had is not the import's to roll back (seventy-first review BL12).
                record.made = made;
                self.site.import_remember(&foreign, &record).await?;
                self.known.files.insert(foreign.id, stored);
                let count = self.tally.of(FILES);
                *(if made {
                    &mut count.new
                } else {
                    &mut count.used
                }) += 1;
                Ok(())
            }
            Err(error) => {
                // Another site that does not answer is no failure of this one.
                let why = plain_line(&error.to_string(), 400);
                self.unfetched.insert(id.to_owned());
                self.tally.of(FILES).not_imported += 1;
                self.say(
                    NOT_IMPORTED,
                    (Kind::File, id, &file.title),
                    format!("{}: {why}", plain_line(&file.address, 300)),
                )
                .await
            }
        }
    }

    /// Make the old address `path` lead to item `id`, unless a run did so before.
    async fn address(&mut self, path: &str, id: Uuid, title: &str) -> Result<()> {
        self.tally.of(ADDRESSES).found += 1;
        let foreign = self.foreign(Kind::Address, path);
        if self.recorded(&foreign).await?.is_some() {
            self.tally.of(ADDRESSES).unchanged += 1;
            return Ok(());
        }
        match self.site.import_address(path, id).await {
            Ok(KeptAddress::Leads) => {
                self.tally.of(ADDRESSES).unchanged += 1;
                Ok(())
            }
            Ok(KeptAddress::Made(redirect)) => {
                let mut record = self.record(&foreign, imports::REDIRECT, String::new());
                record.target = redirect.to_string();
                self.site.import_remember(&foreign, &record).await?;
                self.tally.of(ADDRESSES).new += 1;
                Ok(())
            }
            Err(error) => {
                let why = refusal(&error).ok_or(error)?;
                self.tally.of(ADDRESSES).not_imported += 1;
                self.tally.clash(format!("{}: {why}", shown(path)));
                self.say(NOT_IMPORTED, (Kind::Address, path, title), why)
                    .await
            }
        }
    }

    // -- one item --------------------------------------------------------------------------

    /// Create the item, bring it up to date, or leave it as it is.
    async fn item(
        &mut self,
        named: (Kind, &str, &str),
        foreign: &Foreign,
        stored: Option<Record>,
        item: Item,
    ) -> Result<Outcome> {
        let of_type = format!("{}/{}", item.entity_type, item.subtype);
        let log = self.log(named.0, named.1);
        let Some(stored) = stored else {
            let mut record = self.record(foreign, imports::ITEM, of_type);
            record.digest = item.digest;
            let request = NewItemRequest {
                entity_type: item.entity_type.to_owned(),
                subtype: item.subtype,
                title: item.title,
                fields: item
                    .fields
                    .into_iter()
                    .filter(|(_, value)| !value.is_null())
                    .collect(),
                published: item.published,
                key: None,
            };
            let owner = item.owner.as_ref().map(|(id, name)| (*id, name.as_str()));
            let made = Box::pin(self.site.import_item(
                request,
                item.created,
                owner,
                &log,
                foreign,
                record,
            ))
            .await;
            return match made {
                Ok(made) => Ok(Outcome::New(made.id)),
                Err(error) => self.refused(named, error).await,
            };
        };
        let id = Uuid::try_parse(&stored.target).map_err(Error::internal)?;
        let Some((revision, published)) = self.reads.import_stands(id).await? else {
            self.say(
                NOTE,
                named,
                "it was deleted here since an import brought it: it is not brought again"
                    .to_owned(),
            )
            .await?;
            return Ok(Outcome::Gone);
        };
        if stored.digest == item.digest {
            return Ok(if stored.made {
                Outcome::Unchanged(id)
            } else {
                Outcome::Used(id)
            });
        }
        let why = if !stored.made {
            Some("it was here before the import: it is left as it is")
        } else if stored.revision != Some(revision) {
            Some("it was changed here since the import, and in the file: it is left as it is")
        } else if stored.target_type != of_type {
            Some("it was brought as another type: it is left as it is")
        } else {
            None
        };
        if let Some(why) = why {
            self.say(NOTE, named, why.to_owned()).await?;
            return Ok(Outcome::Kept(id));
        }
        let record = Record {
            digest: item.digest,
            ..stored
        };
        let request = ItemChangeRequest {
            entity_type: item.entity_type.to_owned(),
            subtype: item.subtype,
            id,
            expected: revision,
            title: Some(item.title),
            fields: item.fields,
            set_key: None,
            replace_key: false,
        };
        let publish = item.published && !published;
        let changed = Box::pin(
            self.site
                .import_change(request, publish, &log, foreign, record),
        )
        .await;
        match changed {
            Ok(Some(_)) => Ok(Outcome::Updated(id)),
            Ok(None) => Ok(Outcome::Unchanged(id)),
            Err(error) => self.refused(named, error).await,
        }
    }

    async fn refused(&mut self, named: (Kind, &str, &str), error: Error) -> Result<Outcome> {
        let why = refusal(&error).ok_or(error)?;
        self.say(NOT_IMPORTED, named, why).await?;
        Ok(Outcome::Refused)
    }

    // -- menus -----------------------------------------------------------------------------

    async fn menus(&mut self) -> Result<()> {
        let plan = self.plan;
        for link in &plan.survey.menu_links {
            let menu = link.menu.as_ref();
            if menu.is_none_or(|menu| !plan.places.menus.contains_key(menu)) {
                let count = self.tally.of(LINKS);
                count.found += 1;
                count.not_imported += 1;
            }
        }
        for menu in plan.survey.menus.values() {
            self.lease.check().await?;
            self.tally.of(MENUS).found += 1;
            if plan.places.menus.contains_key(&menu.id) {
                Box::pin(self.menu(menu)).await?;
            } else {
                self.tally.of(MENUS).not_imported += 1;
            }
        }
        Ok(())
    }

    async fn menu(&mut self, menu: &corlith_import::Menu) -> Result<()> {
        let plan = self.plan;
        let Some(place) = plan.places.menus.get(&menu.id) else {
            return Ok(());
        };
        let named = (Kind::Menu, menu.id.as_str(), menu.name.as_str());
        let foreign = self.foreign(Kind::Menu, &menu.id);
        let stored = self.reads.menus().await?;
        let mut here = stored
            .into_iter()
            .find(|menu| menu.name.as_str() == place.name);
        let known = self.recorded(&foreign).await?;
        match (&here, &known) {
            (None, Some(_)) => {
                self.tally.of(MENUS).kept += 1;
                return self
                    .say(
                        NOTE,
                        named,
                        "the menu was deleted here since: it is not made again".to_owned(),
                    )
                    .await;
            }
            (Some(_), Some(_)) => self.tally.of(MENUS).unchanged += 1,
            (_, None) => {
                let mut record = self.record(&foreign, imports::MENU, String::new());
                record.target.clone_from(&place.name);
                record.made = here.is_none();
                if here.is_none() {
                    let label = plain_line(&place.label, MAX_TITLE_CHARS);
                    let label = if label.is_empty() {
                        &place.name
                    } else {
                        &label
                    };
                    match self.site.import_menu(&place.name, label).await {
                        Ok(menu) => here = Some(menu),
                        Err(error) => {
                            let why = refusal(&error).ok_or(error)?;
                            self.tally.of(MENUS).not_imported += 1;
                            return self.say(NOT_IMPORTED, named, why).await;
                        }
                    }
                    self.tally.of(MENUS).new += 1;
                } else {
                    self.tally.of(MENUS).used += 1;
                }
                self.site.import_remember(&foreign, &record).await?;
            }
        }
        if let Some(here) = here {
            self.links(menu, &here).await?;
        }
        Ok(())
    }

    /// The links of `menu` that no run brought, added to `here`.
    async fn links(&mut self, menu: &corlith_import::Menu, here: &Menu) -> Result<()> {
        let plan = self.plan;
        let mut depths: BTreeMap<String, usize> = here
            .flatten()
            .into_iter()
            .map(|(depth, _, link)| (link.id.clone(), depth))
            .collect();
        let ids = plan.survey.menu_links.iter().map(|link| link.id.as_str());
        let records = records_of(&self.reads, plan.from(), Kind::MenuLink, ids).await?;
        let mut left: Vec<&corlith_import::MenuLink> = plan
            .survey
            .menu_links
            .iter()
            .filter(|link| link.menu.as_ref() == Some(&menu.id))
            .collect();
        self.tally.of(LINKS).found += left.len() as u64;
        let of_menu: BTreeSet<&str> = left.iter().map(|link| link.id.as_str()).collect();
        let mut settled: BTreeSet<&str> = BTreeSet::new();
        let mut new: Vec<New> = Vec::new();
        while !left.is_empty() {
            // Those whose parent is settled; when there are none, they are below one another.
            let (mut ready, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|link| {
                link.parent
                    .as_deref()
                    .is_none_or(|parent| !of_menu.contains(parent) || settled.contains(parent))
            });
            left = rest;
            if ready.is_empty() {
                ready = std::mem::take(&mut left);
            }
            for link in ready {
                settled.insert(&link.id);
                let own = self.link_id(&link.id);
                if records.contains_key(&foreign_key(&link.id)) {
                    self.tally.of(LINKS).unchanged += 1;
                    continue;
                }
                let named = (Kind::MenuLink, link.id.as_str(), link.title.as_str());
                let target = match self.target(&link.to).await? {
                    Ok(target) => target,
                    Err(why) => {
                        self.tally.of(LINKS).not_imported += 1;
                        self.say(NOT_IMPORTED, named, why).await?;
                        continue;
                    }
                };
                let above = link.parent.as_ref().map(|parent| self.link_id(parent));
                let parent = above
                    .as_ref()
                    .filter(|id| depths.get(*id).is_some_and(|depth| *depth < MAX_DEPTH))
                    .cloned();
                if above.is_some() && parent.is_none() {
                    self.say(
                        CHANGED,
                        named,
                        "the link it was below is not here, or as deep as links go: it stands at the top"
                            .to_owned(),
                    )
                    .await?;
                }
                let depth = parent
                    .as_ref()
                    .and_then(|id| depths.get(id))
                    .map_or(1, |depth| depth + 1);
                depths.insert(own.clone(), depth);
                let mut title = plain_line(&link.title, MAX_TITLE_CHARS);
                if title.is_empty()
                    && let LinkTarget::Path { path: text } | LinkTarget::Url { url: text } = &target
                {
                    title = plain_line(text, MAX_TITLE_CHARS);
                }
                let position = link
                    .position
                    .clamp(-i64::from(MAX_POSITION), i64::from(MAX_POSITION));
                new.push(New {
                    foreign: link.id.clone(),
                    parent,
                    link: MenuLink {
                        id: own,
                        title,
                        target,
                        position: i32::try_from(position).unwrap_or_default(),
                        enabled: true,
                        children: Vec::new(),
                    },
                });
            }
        }
        self.add(here, &new).await
    }

    /// Add `new` to the menu at once; one by one when the site refuses one of them.
    async fn add(&mut self, here: &Menu, new: &[New]) -> Result<()> {
        if new.is_empty() {
            return Ok(());
        }
        let name = here.name.to_string();
        match self
            .site
            .change_menu(&name, &|menu| Ok(with(menu, new)))
            .await
        {
            Ok(menu) => return self.added(&name, &menu, new).await,
            Err(error) if refusal(&error).is_none() => return Err(error),
            Err(_) => {}
        }
        for one in new {
            let one = std::slice::from_ref(one);
            match self
                .site
                .change_menu(&name, &|menu| Ok(with(menu, one)))
                .await
            {
                Ok(menu) => self.added(&name, &menu, one).await?,
                Err(error) => {
                    let why = refusal(&error).ok_or(error)?;
                    self.tally.of(LINKS).not_imported += 1;
                    let link = &one[0];
                    self.say(
                        NOT_IMPORTED,
                        (Kind::MenuLink, &link.foreign, &link.link.title),
                        why,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    async fn added(&mut self, name: &str, menu: &Menu, new: &[New]) -> Result<()> {
        let stored: BTreeMap<&str, &MenuLink> = menu
            .flatten()
            .into_iter()
            .map(|(_, _, link)| (link.id.as_str(), link))
            .collect();
        for one in new {
            let Some(link) = stored.get(one.link.id.as_str()) else {
                continue;
            };
            let foreign = self.foreign(Kind::MenuLink, &one.foreign);
            let mut record = self.record(&foreign, imports::MENU_LINK, name.to_owned());
            record.target.clone_from(&link.id);
            record.digest = imports::link_digest(link);
            self.site.import_remember(&foreign, &record).await?;
            self.tally.of(LINKS).new += 1;
        }
        Ok(())
    }

    /// The id of a link here: the same for the same link of the same site.
    fn link_id(&self, id: &str) -> String {
        let of_site = imports::digest(&json!(self.plan.of_site));
        let of_link = imports::digest(&json!(id));
        let short = |digest: &str, len: usize| digest.chars().take(len).collect::<String>();
        format!(
            "{}{}-{}",
            imports::LINK_PREFIX,
            short(&of_site, 6),
            short(&of_link, 16)
        )
    }

    /// Where a link leads here, or why it leads nowhere.
    async fn target(&self, to: &LinkTo) -> Result<std::result::Result<LinkTarget, String>> {
        let plan = self.plan;
        Ok(match to {
            LinkTo::Entry(id) => match self.known.entries.get(&foreign_key(id)) {
                Some((_, id)) => Ok(LinkTarget::Item { id: *id }),
                None => Err("the entry it leads to was not brought".to_owned()),
            },
            LinkTo::Term(set, number) => {
                let term = plan.survey.terms.values().find(|term| {
                    term.set == *set && term.number.as_deref() == Some(number.as_str())
                });
                term.and_then(|term| self.known.terms.get(&foreign_key(&term.id())))
                    .map(|id| LinkTarget::Term { id: *id })
                    .ok_or_else(|| "the term it leads to was not brought".to_owned())
            }
            LinkTo::Address(address) => self.address_target(address),
            LinkTo::Unknown(what) => Err(format!(
                "it leads to `{}`, which nothing here is like",
                shown(what)
            )),
        })
    }

    fn address_target(&self, address: &str) -> std::result::Result<LinkTarget, String> {
        // An address of the old site itself is one of this site.
        let rest = address
            .strip_prefix("https://")
            .or_else(|| address.strip_prefix("http://"));
        let own = rest.and_then(|rest| {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let (host, path) = rest.split_at(end);
            host.eq_ignore_ascii_case(self.plan.survey.site.host())
                .then(|| {
                    if path.starts_with('/') {
                        path.to_owned()
                    } else {
                        format!("/{path}")
                    }
                })
        });
        match parse_link(own.as_deref().unwrap_or(address)) {
            Ok(LinkUrl::Target(Target::Internal(path))) => Ok(LinkTarget::Path { path }),
            Ok(checked) => Ok(LinkTarget::Url {
                url: checked.as_str().to_owned(),
            }),
            Err(_) => Err(format!(
                "`{}` is no address a link may have",
                shown(address)
            )),
        }
    }
}

/// A link to add below another.
struct New {
    foreign: String,
    parent: Option<String>,
    link: MenuLink,
}

fn find<'a>(links: &'a mut [MenuLink], id: &str) -> Option<&'a mut MenuLink> {
    for link in links {
        if link.id == id {
            return Some(link);
        }
        if let Some(found) = find(&mut link.children, id) {
            return Some(found);
        }
    }
    None
}

/// The links of `menu` with `new`, but for those it holds already.
fn with(menu: &Menu, new: &[New]) -> Vec<MenuLink> {
    let mut links = menu.links.clone();
    for one in new {
        if find(&mut links, &one.link.id).is_some() {
            continue;
        }
        let parent = one.parent.as_ref().and_then(|id| find(&mut links, id));
        match parent {
            Some(parent) => parent.children.push(one.link.clone()),
            None => links.push(one.link.clone()),
        }
    }
    links
}

/// What an entry or a term is to be here.
struct Item {
    entity_type: &'static str,
    subtype: String,
    title: String,
    fields: serde_json::Map<String, serde_json::Value>,
    published: bool,
    digest: String,
    created: Option<chrono::DateTime<Utc>>,
    owner: Option<Owner>,
}

enum Outcome {
    New(Uuid),
    Updated(Uuid),
    Unchanged(Uuid),
    Used(Uuid),
    Kept(Uuid),
    Gone,
    Refused,
}

impl Outcome {
    fn id(&self) -> Option<Uuid> {
        match self {
            Self::New(id)
            | Self::Updated(id)
            | Self::Unchanged(id)
            | Self::Used(id)
            | Self::Kept(id) => Some(*id),
            Self::Gone | Self::Refused => None,
        }
    }

    fn count(&self, count: &mut super::plan::Count) {
        let one = match self {
            Self::New(_) => &mut count.new,
            Self::Updated(_) => &mut count.updated,
            Self::Unchanged(_) => &mut count.unchanged,
            Self::Used(_) => &mut count.used,
            Self::Kept(_) | Self::Gone => &mut count.kept,
            Self::Refused => &mut count.not_imported,
        };
        *one += 1;
    }
}
