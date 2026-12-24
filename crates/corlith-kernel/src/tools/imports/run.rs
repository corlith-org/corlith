//! A run: terms, entries with the files they show and the addresses they had, menus. Each thing
//! is saved on its own with the record of what it became, so a run that ends anywhere goes on
//! from there. What the site refuses is said and passed over; only a failure of the site itself
//! ends a run.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Utc};
use corlith_core::{Error, Result};
use corlith_import::{Entry, Kind, foreign_key, plain_line};
use corlith_paths::menu::{MAX_TITLE_CHARS, Menu};
use serde_json::json;
use uuid::Uuid;

use super::super::{ItemChangeRequest, NewItemRequest, Reads, Writes};
use super::entry::{self, Known, Mapped};
use super::links::{self, Decision, What};
use super::places::{Lead, Owner, TypePlace, shown};
use super::plan::{
    ADDRESSES, FILES, LINKS, MENUS, OF_FILES, ORIGINAL_MISSING, Plan, Tally, addresses_of_file,
    entries_of, files_here, item_here, ordered, records_of, term_title, terms_here, terms_of,
};
use crate::governance::actions;
use crate::imports::{self, Foreign, Lease, Message, NewRun, Record, State};
use crate::paths::{KeptAddress, LeadsTo};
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
const ORIGINAL_UNPUBLISHED: &str = "it is published, and the item it is a translation of is not \
     published here: nobody sees it until that is";
const ORIGINAL_CHANGED: &str = "the item it is a translation of was changed here since the import: \
     that stays as it is, and has this language now as the file has it";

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
    /// Entries that name some that came later in the file.
    later: BTreeMap<String, Later>,
    /// The addresses kept so far, with what answered at each.
    answered: BTreeMap<String, String>,
}

/// How an entry came that is to be mapped once more.
struct Later {
    /// What was said of it.
    notes: Vec<String>,
    /// It was counted as unchanged.
    unchanged: bool,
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
        later: BTreeMap::new(),
        answered: BTreeMap::new(),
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
        Box::pin(self.once_more()).await?;
        Box::pin(self.other_addresses()).await?;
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
                translates: None,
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
        self.known.coming = plan
            .survey
            .entries
            .iter()
            .filter(|entry| plan.places.of(&entry.entry_type, &entry.id).is_some())
            .map(|entry| foreign_key(&entry.id))
            .collect();
        for (key, record) in records {
            // One that was deleted here does not come again.
            self.known.coming.remove(&key);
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
            .filter(|entry| plan.places.of(&entry.entry_type, &entry.id).is_some())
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
                let Some(place) = plan.places.of(&entry.entry_type, &entry.id) else {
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
                let awaited = |id: &String| {
                    let key = foreign_key(id);
                    coming.contains(&key)
                        && !finished.contains(&key)
                        && !self.known.entries.contains_key(&key)
                };
                let original = plan.places.joined.get(&entry.id).map(|to| &to.original);
                let waits = !alone
                    && (original.is_some_and(awaited)
                        || (place.parent.is_some() && entry.parent.as_ref().is_some_and(awaited)));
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
            let Some(place) = plan.places.of(&entry.entry_type, &entry.id) else {
                continue;
            };
            // A translation follows its original, which is one of the others.
            if !plan.places.joined.contains_key(&entry.id) && late.remove(&key) {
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
        let foreign = self.foreign(Kind::Entry, &entry.id);
        self.known.coming.remove(&foreign.id);
        let joined = plan.places.joined.get(&entry.id);
        let translates = match joined {
            None => None,
            Some(joined) => {
                let original = self.known.entries.get(&foreign_key(&joined.original));
                let Some((_, original)) = original else {
                    self.tally.of(&what).not_imported += 1;
                    return self
                        .say(NOT_IMPORTED, named, ORIGINAL_MISSING.to_owned())
                        .await;
                };
                Some((*original, joined.language.clone()))
            }
        };
        let owner = self.owner(entry).cloned();
        let read = match entry::body_of(entry) {
            Ok(read) => read,
            Err(why) => {
                self.tally.of(&what).not_imported += 1;
                return self.say(NOT_IMPORTED, named, why).await;
            }
        };
        if plan.hosts.is_some() {
            let files = entry::files_of(place, entry, &read, &plan.old(&self.known));
            for file in files {
                self.file(&file, owner.as_ref()).await?;
            }
        }
        let language = joined.map(|joined| joined.language.as_str());
        let mapped = entry::mapped(place, entry, &read, &plan.old(&self.known), language);
        let Mapped {
            title,
            fields,
            published,
            notes,
            digest,
            later,
        } = match mapped {
            Ok(mapped) => mapped,
            Err(why) => {
                self.tally.of(&what).not_imported += 1;
                return self.say(NOT_IMPORTED, named, why).await;
            }
        };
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
            translates: translates.clone(),
        };
        let done = Box::pin(self.item(named, &foreign, stored, item)).await?;
        done.count(self.tally.of(&what));
        if matches!(done, Outcome::New(_) | Outcome::Updated(_)) {
            self.saved += 1;
            for note in &notes {
                self.tally.changed(note);
                self.say(CHANGED, named, note.clone()).await?;
            }
        }
        if let (Some((original, _)), Some(joined)) = (&translates, joined)
            && matches!(done, Outcome::New(_) | Outcome::Updated(_))
        {
            let new = matches!(done, Outcome::New(_));
            let stands = self
                .of_original(named, *original, &joined.original, (new, published))
                .await?;
            // A translation brought up to date is of its original as that stands, where
            // the original is as the import left it: changed here, nobody has compared them.
            if let (Outcome::Updated(id), true) = (&done, stands) {
                self.site.import_translation_current(*id, *original).await?;
            }
        }
        if let Some(id) = done.id() {
            if later {
                let unchanged = matches!(done, Outcome::Unchanged(_));
                self.later
                    .insert(foreign.id.clone(), Later { notes, unchanged });
            }
            // Whatever names a translation finds the item it is one of.
            let (id, language) = match translates {
                Some((original, language)) => (original, Some(language)),
                None => (id, None),
            };
            self.known.entries.insert(foreign.id, (of_type, id));
            if published {
                let lead = LeadsTo::Item {
                    entity_type: crate::CONTENT.to_owned(),
                    id,
                    language,
                };
                for path in [&entry.path, &entry.by_number].into_iter().flatten() {
                    self.address(ADDRESSES, path, &lead, &entry.title).await?;
                }
            }
        }
        Ok(())
    }

    /// Say what a translation that was saved meets in its original `here`, the entry `there` of
    /// the file: it is not published here, so a `published` translation is not shown, or somebody
    /// changed it here, and a `new` language came to it all the same (seventy-sixth review BQ6).
    /// Whether the original is as the import left it.
    async fn of_original(
        &mut self,
        named: (Kind, &str, &str),
        here: Uuid,
        there: &str,
        (new, published): (bool, bool),
    ) -> Result<bool> {
        let Some(stands) = self.reads.import_stands(here).await? else {
            return Ok(false);
        };
        if published && !stands.published {
            self.say(NOTE, named, ORIGINAL_UNPUBLISHED.to_owned())
                .await?;
        }
        let record = self.recorded(&self.foreign(Kind::Entry, there)).await?;
        let changed_here = record
            .as_ref()
            .is_some_and(|record| record.revision != Some(stands.revision));
        if new && changed_here {
            self.say(NOTE, named, ORIGINAL_CHANGED.to_owned()).await?;
        }
        Ok(record.is_some() && !changed_here)
    }

    /// Map the entries once more that named some that came after them, now that those are here.
    async fn once_more(&mut self) -> Result<()> {
        let plan = self.plan;
        self.known.coming.clear();
        if self.later.is_empty() {
            return Ok(());
        }
        let mut reading = self.reads.import_entries(plan.source, &plan.path)?;
        while let Some(entry) = reading.next().await {
            let foreign = self.foreign(Kind::Entry, &entry.id);
            let Some(place) = plan.places.of(&entry.entry_type, &entry.id) else {
                continue;
            };
            let Some(first) = self.later.remove(&foreign.id) else {
                continue;
            };
            self.lease.check().await?;
            let named = (Kind::Entry, entry.id.as_str(), entry.title.as_str());
            let joined = plan.places.joined.get(&entry.id);
            let translates = joined.and_then(|joined| {
                let (_, original) = self.known.entries.get(&foreign_key(&joined.original))?;
                Some((*original, joined.language.clone()))
            });
            let language = joined.map(|joined| joined.language.as_str());
            let mapped = entry::body_of(&entry).and_then(|read| {
                entry::mapped(place, &entry, &read, &plan.old(&self.known), language)
            });
            let mapped = match mapped {
                Ok(mapped) => mapped,
                // It came, and what is told of it is that it lacks this.
                Err(why) => {
                    self.say(CHANGED, named, why).await?;
                    continue;
                }
            };
            for note in mapped.notes {
                if !first.notes.contains(&note) {
                    self.tally.changed(&note);
                    self.say(CHANGED, named, note).await?;
                }
            }
            let stored = self.recorded(&foreign).await?;
            let item = Item {
                entity_type: crate::CONTENT,
                subtype: place.subtype.name.to_string(),
                title: mapped.title,
                fields: mapped.fields,
                published: mapped.published,
                digest: mapped.digest,
                created: None,
                owner: None,
                translates,
            };
            let done = Box::pin(self.item(named, &foreign, stored, item)).await?;
            if first.unchanged && matches!(done, Outcome::Updated(_)) {
                let count = self.tally.of(&entries_of(&entry.entry_type));
                count.unchanged = count.unchanged.saturating_sub(1);
                count.updated += 1;
            }
        }
        reading.end(&plan.survey.digest).await
    }

    /// Keep the addresses that were no entry's: of terms, authors, dates and files.
    async fn other_addresses(&mut self) -> Result<()> {
        let plan = self.plan;
        for other in &plan.places.others {
            let lead = match &other.lead {
                Lead::Page(path) => LeadsTo::Page(path.clone()),
                Lead::Term(id) => match self.known.terms.get(&foreign_key(id)) {
                    Some(id) => LeadsTo::Item {
                        entity_type: TERM.to_owned(),
                        id: *id,
                        language: None,
                    },
                    None => continue,
                },
            };
            self.lease.check().await?;
            self.address(other.what, &other.path, &lead, &other.title)
                .await?;
        }
        if !plan.places.file_addresses {
            return Ok(());
        }
        for (id, file) in &plan.survey.files {
            let Some(here) = self.known.files.get(&foreign_key(id)).copied() else {
                continue;
            };
            self.lease.check().await?;
            let lead = LeadsTo::Page(format!("{}/{here}", crate::media::FILES_PATH));
            for path in addresses_of_file(plan.survey.site.host(), file) {
                self.address(OF_FILES, &path, &lead, &file.title).await?;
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

    /// Make the old address `path`, counted as `what`, lead to `lead`, unless a run did so
    /// before.
    async fn address(
        &mut self,
        what: &'static str,
        path: &str,
        lead: &LeadsTo,
        title: &str,
    ) -> Result<()> {
        self.tally.of(what).found += 1;
        if let Some(first) = self.answered.insert(path.to_owned(), title.to_owned()) {
            let why = format!(
                "both `{}` and `{}` answered at it",
                shown(&first),
                shown(title)
            );
            self.tally.of(what).not_imported += 1;
            self.tally.clash(format!("{}: {why}", shown(path)));
            return self
                .say(NOT_IMPORTED, (Kind::Address, path, title), why)
                .await;
        }
        let foreign = self.foreign(Kind::Address, path);
        if self.recorded(&foreign).await?.is_some() {
            self.tally.of(what).unchanged += 1;
            return Ok(());
        }
        match self.site.import_address(path, lead).await {
            Ok(KeptAddress::Leads) => {
                self.tally.of(what).unchanged += 1;
                Ok(())
            }
            Ok(KeptAddress::Made(redirect)) => {
                let mut record = self.record(&foreign, imports::REDIRECT, String::new());
                record.target = redirect.to_string();
                self.site.import_remember(&foreign, &record).await?;
                self.tally.of(what).new += 1;
                Ok(())
            }
            Err(error) => {
                let why = refusal(&error).ok_or(error)?;
                self.tally.of(what).not_imported += 1;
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
            let made = match &item.translates {
                Some((original, language)) => {
                    let to = (*original, language.as_str());
                    Box::pin(
                        self.site
                            .import_translation(request, to, &log, foreign, record),
                    )
                    .await
                }
                None => {
                    Box::pin(self.site.import_item(
                        request,
                        item.created,
                        owner,
                        &log,
                        foreign,
                        record,
                    ))
                    .await
                }
            };
            return match made {
                Ok(made) => Ok(Outcome::New(made.id)),
                Err(error) => self.refused(named, error).await,
            };
        };
        let id = Uuid::try_parse(&stored.target).map_err(Error::internal)?;
        let Some(stands) = self.reads.import_stands(id).await? else {
            self.say(
                NOTE,
                named,
                "it was deleted here since an import brought it: it is not brought again"
                    .to_owned(),
            )
            .await?;
            return Ok(Outcome::Gone);
        };
        if let (Some(original), Some((_, language))) = (stands.original, &item.translates) {
            // A run that was killed between the save and this.
            self.site.import_translated(id, original, language).await?;
        }
        if stored.digest == item.digest {
            return Ok(if stored.made {
                Outcome::Unchanged(id)
            } else {
                Outcome::Used(id)
            });
        }
        let why = if !stored.made {
            Some("it was here before the import: it is left as it is")
        } else if stands.original != item.translates.as_ref().map(|(id, _)| *id) {
            Some(
                "it is a translation in the file and none here, or the other way: it is left as it is",
            )
        } else if stored.revision != Some(stands.revision) {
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
            expected: stands.revision,
            title: Some(item.title),
            fields: item.fields,
            set_key: None,
            replace_key: false,
        };
        let publish = item.published && !stands.published;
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

    /// The links of `menu`: those no run brought are added to `here`, those one brought and
    /// nobody changed since follow the file.
    async fn links(&mut self, menu: &corlith_import::Menu, here: &Menu) -> Result<()> {
        let plan = self.plan;
        let ids = plan.survey.menu_links.iter().map(|link| link.id.as_str());
        let records = records_of(&self.reads, plan.from(), Kind::MenuLink, ids).await?;
        let decided = links::decide(plan, &self.known, menu, &here.links, &records);
        self.tally.of(LINKS).found += decided.len() as u64;
        let mut changes = Vec::new();
        for decision in decided {
            let named = (
                Kind::MenuLink,
                decision.of.id.as_str(),
                decision.of.title.as_str(),
            );
            if let Some(note) = decision.note {
                self.say(CHANGED, named, note.to_owned()).await?;
            }
            match &decision.what {
                What::New(_) | What::Update(..) | What::Known(..) => changes.push(decision),
                What::Unchanged => self.tally.of(LINKS).unchanged += 1,
                What::Kept(why) => {
                    self.tally.of(LINKS).kept += 1;
                    self.say(NOTE, named, (*why).to_owned()).await?;
                }
                What::Refused(why) => {
                    self.tally.of(LINKS).not_imported += 1;
                    self.say(NOT_IMPORTED, named, why.clone()).await?;
                }
            }
        }
        self.change(here, &changes).await
    }

    /// Make `changes` to the menu at once; one by one when the site refuses one of them.
    async fn change(&mut self, here: &Menu, changes: &[Decision<'_>]) -> Result<()> {
        let all: Vec<&What> = changes.iter().map(|change| &change.what).collect();
        if all.iter().all(|what| matches!(what, What::Known(..))) {
            return self.changed(here, changes).await;
        }
        let name = here.name.to_string();
        match self
            .site
            .change_menu(&name, &|menu| Ok(links::with(menu, &all)))
            .await
        {
            Ok(menu) => return self.changed(&menu, changes).await,
            Err(error) if refusal(&error).is_none() => return Err(error),
            Err(_) => {}
        }
        for change in changes {
            match self
                .site
                .change_menu(&name, &|menu| Ok(links::with(menu, &[&change.what])))
                .await
            {
                Ok(menu) => self.changed(&menu, std::slice::from_ref(change)).await?,
                Err(error) => {
                    let why = refusal(&error).ok_or(error)?;
                    self.tally.of(LINKS).not_imported += 1;
                    let named = (
                        Kind::MenuLink,
                        change.of.id.as_str(),
                        change.of.title.as_str(),
                    );
                    self.say(NOT_IMPORTED, named, why).await?;
                }
            }
        }
        Ok(())
    }

    /// Record `changes` as `menu`, just saved, has them.
    async fn changed(&mut self, menu: &Menu, changes: &[Decision<'_>]) -> Result<()> {
        for change in changes {
            let foreign = self.foreign(Kind::MenuLink, &change.of.id);
            let digest = links::digest_of(menu, &change.what);
            let (Some(digest), Some(wanted)) = (digest, change.what.wanted()) else {
                // Someone changed it between the decision and the save.
                self.tally.of(LINKS).kept += 1;
                let named = (
                    Kind::MenuLink,
                    change.of.id.as_str(),
                    change.of.title.as_str(),
                );
                self.say(NOTE, named, links::CHANGED_HERE.to_owned())
                    .await?;
                continue;
            };
            let record = match &change.what {
                What::Update(_, record) | What::Known(_, record) => Record {
                    digest,
                    ..record.clone()
                },
                _ => {
                    let mut record =
                        self.record(&foreign, imports::MENU_LINK, menu.name.to_string());
                    record.target.clone_from(&wanted.link.id);
                    record.digest = digest;
                    record
                }
            };
            self.site.import_remember(&foreign, &record).await?;
            let count = self.tally.of(LINKS);
            match &change.what {
                What::New(_) => count.new += 1,
                What::Update(..) => count.updated += 1,
                _ => count.unchanged += 1,
            }
        }
        Ok(())
    }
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
    /// The item it is a translation of, and the language.
    translates: Option<(Uuid, String)>,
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
