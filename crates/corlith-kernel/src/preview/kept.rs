//! The previews of a site as they are kept beside its files, and what the site itself tells its
//! administrators of them.
//!
//! `corlith preview` makes them, compares them and brings their changes over: it opens both
//! databases, as the operator. The running site does none of that. It reads the record of each
//! preview — never the address of its database, which has a password in it — and what the command
//! line found when it last compared the two: names, no value.

use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use corlith_auth::Principal;
use corlith_core::{Error, Result, Settings};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::compare::{Change, How, Side};

/// See the previews of the site and what changed in them: names of configuration and of items, also
/// of those the account may not see itself.
pub const PREVIEWS_VIEW: &str = "previews.view";

/// The directory of previews, beside the site's files.
const PLACE: &str = "previews";
/// What a preview is known by, in its directory.
pub const RECORD: &str = "preview.json";
/// What the last comparison found, in its directory.
const COMPARED: &str = "compared.json";
/// How many changes of a comparison are kept to be shown.
pub const MAX_CHANGES: usize = 500;
/// The longest file read here: a record is far shorter, and so is a comparison of
/// [`MAX_CHANGES`] changes with [`MAX_PARTS`] parts each.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// How many parts of one change are kept.
const MAX_PARTS: usize = 20;

/// Where the previews of a site with `settings` are.
pub fn place(settings: &Settings) -> io::Result<PathBuf> {
    let beside = settings.storage.files_dir.parent();
    std::path::absolute(beside.unwrap_or(Path::new("")).join(PLACE))
}

/// Every preview in `place`, as an `R`: a directory named after an id, with a record of that id in
/// it. A link is none, wherever it leads, and whatever else is there is somebody's own.
pub fn records<R: DeserializeOwned>(
    place: &Path,
    id_of: impl Fn(&R) -> Uuid,
) -> io::Result<Vec<R>> {
    let entries = match std::fs::read_dir(place) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let named = entry.file_name().to_str().and_then(|name| {
            let id = Uuid::parse_str(name).ok()?;
            (id.to_string() == name).then_some(id)
        });
        let real = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let Some(id) = named.filter(|_| real) else {
            continue;
        };
        let file = entry.path().join(RECORD);
        if !file.exists() {
            continue;
        }
        match read::<R>(&file) {
            Some(record) if id_of(&record) == id => found.push(record),
            _ => tracing::warn!("{id} in {} has no record that is its own", place.display()),
        }
    }
    Ok(found)
}

/// What `file` holds, if it is a file of its own, not too long, and holds a `T`.
fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    let there = file.symlink_metadata().ok()?;
    if !there.is_file() || there.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// A change as it is shown: of `compare::Change`, what a person chooses by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub name: String,
    pub side: Side,
    pub how: How,
    pub parts: Vec<String>,
    /// It holds something in place of personal data, so it is not brought over.
    pub stand_in: bool,
}

/// How many things changed where.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub preview: usize,
    pub live: usize,
    pub both: usize,
    pub same: usize,
}

impl Counts {
    pub fn of(changes: &[Change]) -> Self {
        let mut counts = Self::default();
        for change in changes {
            *match change.side {
                Side::Preview => &mut counts.preview,
                Side::Live => &mut counts.live,
                Side::Both => &mut counts.both,
                Side::Same => &mut counts.same,
            } += 1;
        }
        counts
    }
}

/// What a comparison found, as it is kept to be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compared {
    pub at: DateTime<Utc>,
    pub counts: Counts,
    /// The first [`MAX_CHANGES`].
    pub changes: Vec<Told>,
}

/// Keep what was found just now in the preview's directory `dir`, for its owner alone to read.
pub fn keep(dir: &Path, changes: &[Change]) -> Result<()> {
    let told = changes.iter().take(MAX_CHANGES).map(|change| Told {
        name: change.name.clone(),
        side: change.side,
        how: change.how,
        parts: change.parts.iter().take(MAX_PARTS).cloned().collect(),
        stand_in: !change.stand_ins.is_empty(),
    });
    let compared = Compared {
        at: Utc::now(),
        counts: Counts::of(changes),
        changes: told.collect(),
    };
    super::write_whole(&dir.join(COMPARED), &compared)
}

/// Forget what was found: it is no longer so.
pub fn forget(dir: &Path) -> Result<()> {
    match std::fs::remove_file(dir.join(COMPARED)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Error::storage(error)),
        _ => Ok(()),
    }
}

/// Of a record, what the running site reads. That it names a database is not even kept.
#[derive(Debug, Deserialize)]
struct Known {
    id: Uuid,
    name: String,
    ready: bool,
    whole: bool,
    #[serde(default)]
    web_api: bool,
    address: String,
    created: DateTime<Utc>,
    expires: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    /// It is being made or deleted, or was stopped half way.
    Unfinished,
    /// It is over its age: the next `corlith preview create` deletes it.
    Over,
}

/// A preview as administrators see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub state: State,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub personal_data: bool,
    pub web_api: bool,
    pub comparison: Option<Compared>,
}

/// The previews of the site with `settings`, oldest first, for whom has [`PREVIEWS_VIEW`]. `None` on
/// a preview, which has none. Reads files, so call it where that may wait.
pub fn shown(settings: &Settings, principal: &Principal) -> Result<Option<Vec<Preview>>> {
    principal.require(PREVIEWS_VIEW)?;
    if settings.preview.is_on() {
        return Ok(None);
    }
    let place = place(settings).map_err(Error::storage)?;
    let mut known = records(&place, |known: &Known| known.id).map_err(Error::storage)?;
    known.sort_by_key(|known| known.created);
    let now = Utc::now();
    let previews = known.into_iter().map(|known| Preview {
        comparison: read(&place.join(known.id.to_string()).join(COMPARED)),
        id: known.id,
        name: known.name,
        address: known.address,
        state: match known.ready {
            false => State::Unfinished,
            true if known.expires <= now => State::Over,
            true => State::Ready,
        },
        created_at: known.created,
        expires_at: known.expires,
        personal_data: known.whole,
        web_api: known.web_api,
    });
    Ok(Some(previews.collect()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::compare::What;
    use super::*;

    fn site(dir: &Path) -> Settings {
        let mut settings = Settings::default();
        settings.storage.files_dir = dir.join("files");
        settings
    }

    fn write(place: &Path, dir: &str, record: &serde_json::Value) {
        let dir = place.join(dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        std::fs::write(dir.join(RECORD), record.to_string()).expect("written");
    }

    fn record(id: Uuid, name: &str, days: i64) -> serde_json::Value {
        json!({
            "id": id, "name": name, "ready": true, "whole": false, "bind": "127.0.0.1",
            "port": 8100, "address": format!("http://{name}.localhost:8100"),
            "created": Utc::now() - chrono::TimeDelta::days(3),
            "expires": Utc::now() + chrono::TimeDelta::days(days),
            "database": "postgres://preview:hunter2@db/preview",
        })
    }

    fn change(name: &str) -> Change {
        Change {
            what: What::Document(name.to_owned()),
            name: name.to_owned(),
            side: Side::Preview,
            how: How::Changed,
            parts: vec!["label".to_owned(); 40],
            stand_ins: Vec::new(),
        }
    }

    /// Only who has the permission is told, nothing of the database is, and what is no preview's own
    /// record is none.
    #[test]
    fn the_previews_are_told_of_and_never_their_databases() {
        let dir = tempfile::tempdir().expect("a directory");
        let mut settings = site(dir.path());
        let admin = Principal::anonymous([PREVIEWS_VIEW]);
        assert_eq!(shown(&settings, &admin).expect("none"), Some(vec![]));
        let place = place(&settings).expect("a place");
        let [one, over, other] = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
        write(&place, &one.to_string(), &record(one, "spring", 5));
        write(&place, &over.to_string(), &record(over, "autumn", -1));
        write(&place, &other.to_string(), &record(one, "copied", 5));
        write(&place, "mine", &record(Uuid::now_v7(), "mine", 5));
        let all = shown(&settings, &admin)
            .expect("shown")
            .expect("no preview");
        let states: Vec<(&str, State)> = all
            .iter()
            .map(|preview| (preview.name.as_str(), preview.state))
            .collect();
        assert_eq!(states.len(), 2, "{states:?}");
        assert!(states.contains(&("spring", State::Ready)));
        assert!(states.contains(&("autumn", State::Over)));
        let told = format!("{all:?} {}", json!(all));
        assert!(
            !told.contains("hunter2") && !told.contains("postgres"),
            "{told}"
        );

        let other = Principal::anonymous(["admin.access", "structure.administer"]);
        assert!(shown(&settings, &other).is_err());
        settings.preview.name = Some("spring".to_owned());
        assert_eq!(shown(&settings, &admin).expect("a preview"), None);
    }

    #[test]
    fn a_comparison_is_kept_as_names_within_bounds_and_forgotten() {
        let dir = tempfile::tempdir().expect("a directory");
        let settings = site(dir.path());
        let admin = Principal::anonymous([PREVIEWS_VIEW]);
        let place = place(&settings).expect("a place");
        let id = Uuid::now_v7();
        write(&place, &id.to_string(), &record(id, "spring", 5));
        let own = place.join(id.to_string());
        let found = || {
            let all = shown(&settings, &admin).expect("shown").expect("previews");
            all[0].comparison.clone()
        };
        assert_eq!(found(), None);
        let changes: Vec<Change> = (0..MAX_CHANGES + 7)
            .map(|n| change(&format!("config:{n}")))
            .collect();
        keep(&own, &changes).expect("kept");
        let compared = found().expect("there");
        assert_eq!(compared.counts.preview, MAX_CHANGES + 7);
        assert_eq!(compared.changes.len(), MAX_CHANGES);
        assert_eq!(compared.changes[0].parts.len(), MAX_PARTS);
        forget(&own).expect("forgotten");
        forget(&own).expect("again");
        assert_eq!(found(), None);
        std::fs::write(own.join(COMPARED), "[]").expect("written");
        assert_eq!(found(), None, "what is no comparison is none");
    }
}
