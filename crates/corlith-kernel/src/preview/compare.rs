//! What changed in a preview, on the live site, or on both, since the preview was made.
//!
//! Four states are compared: what each site held when the preview was made, and what each holds
//! now. That the two did not begin alike (the copy has other mail addresses in it) is no change.
//! A change names a thing and its parts, and quotes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::state::{AddressState, ItemState, Parts, State, WHOLE};

/// Where something changed since the preview was made.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Preview,
    Live,
    /// On both, and they do not agree.
    Both,
    /// On both, and they agree.
    Same,
}

/// What became of it there (on both: in the preview).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Created,
    Changed,
    Deleted,
}

/// A thing that changed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A configuration document.
    Document(String),
    Item(#[schemars(with = "String")] Uuid),
    /// The alias of an item, or a redirect.
    Address(String),
    File(#[schemars(with = "String")] Uuid),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Change {
    pub what: What,
    /// How `--only` and `--delete` name it: `config:<document>`, `content/<type>/<key or id>`,
    /// `term/<set>/<key or id>`. What neither takes is described.
    pub name: String,
    pub side: Side,
    pub how: How,
    /// Which parts of an item: `title`, `published`, `key`, `fields.<name>`, …
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// Parts to bring whose value the copy had already replaced when it was made.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stand_ins: Vec<String>,
}

/// How many parts of one thing a line names.
const PARTS_NAMED: usize = 12;

/// `parts` for a line of text.
pub fn parts_told(parts: &[String]) -> String {
    let named = parts.len().min(PARTS_NAMED);
    let mut text = parts[..named].join(", ");
    if parts.len() > named {
        text.push_str(&format!(" and {} more", parts.len() - named));
    }
    text
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let how = match self.how {
            How::Created => "new",
            How::Changed => "changed",
            How::Deleted => "deleted",
        };
        write!(f, "{}: {how}", self.name)?;
        if self.how == How::Changed && !self.parts.is_empty() {
            write!(f, " ({})", parts_told(&self.parts))?;
        }
        Ok(())
    }
}

/// How the parts of one thing stand: where they changed, and which of them there.
fn stand(begun: [Option<&Parts>; 2], now: [Option<&Parts>; 2]) -> Option<(Side, How, Vec<String>)> {
    let [preview_begun, live_begun] = begun;
    let [preview_now, live_now] = now;
    let at = |parts: Option<&Parts>, name: &str| parts.and_then(|parts| parts.get(name)).cloned();
    let names: BTreeSet<&String> = begun
        .iter()
        .chain(&now)
        .flatten()
        .flat_map(|parts| parts.keys())
        .collect();
    let changed = |begun, now| -> Vec<String> {
        let differs = |name: &&&String| at(begun, name) != at(now, name);
        names
            .iter()
            .filter(differs)
            .map(|name| (*name).clone())
            .collect()
    };
    let in_preview = changed(preview_begun, preview_now);
    let on_live = changed(live_begun, live_now);
    let apart = |parts: &[String]| -> Vec<String> {
        let differs = |name: &&String| at(preview_now, name) != at(live_now, name);
        parts.iter().filter(differs).cloned().collect()
    };
    let how = |begun: Option<&Parts>, now: Option<&Parts>| match (begun, now) {
        (None, Some(_)) => How::Created,
        (Some(_), None) => How::Deleted,
        _ => How::Changed,
    };
    let of_preview = how(preview_begun, preview_now);
    let of_live = how(live_begun, live_now);
    if in_preview.is_empty() {
        return (!on_live.is_empty()).then_some((Side::Live, of_live, on_live));
    }
    let open = apart(&in_preview);
    let other = apart(&on_live);
    Some(match (open.is_empty(), other.is_empty()) {
        (true, true) => (Side::Same, of_preview, in_preview),
        (true, false) => (Side::Live, of_live, other),
        (false, true) => {
            // What is there already on both sides is no new thing any more.
            let how = match of_preview {
                How::Created if live_now.is_some() => How::Changed,
                how => how,
            };
            (Side::Preview, how, open)
        }
        (false, false) => (Side::Both, of_preview, open),
    })
}

/// Every key of any of the four.
fn every<K: Ord, V>(maps: [&BTreeMap<K, V>; 4]) -> BTreeSet<&K> {
    maps.into_iter().flat_map(BTreeMap::keys).collect()
}

/// The name of an item: its key when it has one, else its id.
pub(crate) fn item_name(id: Uuid, item: &ItemState) -> String {
    let last = item.key.clone().unwrap_or_else(|| id.to_string());
    let name = format!("{}/{}/{last}", item.entity_type, item.subtype);
    match &item.translates {
        Some((_, language)) => format!("{name} (a translation, {language})"),
        None => name,
    }
}

fn address_name(address: &AddressState, items: impl Fn(Uuid) -> Option<String>) -> String {
    let kind = if address.redirect {
        "a redirect"
    } else {
        "an address"
    };
    let to = address
        .item
        .map(|id| format!(" to {}", items(id).unwrap_or_else(|| id.to_string())))
        .unwrap_or_default();
    format!("{kind}{to} ({})", address.language)
}

/// What changed since `begun`, the states of the preview and of the live site when the preview
/// was made, now that they hold `now`. In a fixed order: documents, items, addresses, files.
pub fn compare(begun: [&State; 2], now: [&State; 2]) -> Vec<Change> {
    let four = [begun[0], begun[1], now[0], now[1]];
    let mut found = Vec::new();
    let mut note = |what: What, name: String, parts: [Option<&Parts>; 4]| {
        let [preview_begun, live_begun, preview_now, live_now] = parts;
        let Some((side, how, mut parts)) =
            stand([preview_begun, live_begun], [preview_now, live_now])
        else {
            return;
        };
        // Taken out of the copy or replaced in it: what the preview has there now was made from
        // what stood in for it.
        let differs = |part: &&String| {
            let held = preview_begun.and_then(|parts| parts.get(*part));
            held.is_some() && held != live_begun.and_then(|parts| parts.get(*part))
        };
        let brought = matches!(side, Side::Preview | Side::Both) && how != How::Deleted;
        let stand_ins = if brought {
            parts.iter().filter(differs).cloned().collect()
        } else {
            Vec::new()
        };
        parts.retain(|part| part != WHOLE);
        found.push(Change {
            what,
            name,
            side,
            how,
            parts,
            stand_ins,
        });
    };
    // What is compared whole has one part.
    let whole = |digest: Option<&String>| {
        digest.map(|digest| Parts::from([(WHOLE.to_owned(), digest.clone())]))
    };

    for name in every(four.map(|state| &state.documents)) {
        let parts = four.map(|state| whole(state.documents.get(name)));
        note(
            What::Document(name.clone()),
            format!("config:{name}"),
            parts.each_ref().map(Option::as_ref),
        );
    }
    // As it is now, wherever it still is.
    let item = |id: &Uuid| {
        [now[0], now[1], begun[0], begun[1]]
            .into_iter()
            .find_map(|state| state.items.get(id))
    };
    for id in every(four.map(|state| &state.items)) {
        let Some(shown) = item(id) else { continue };
        note(
            What::Item(*id),
            item_name(*id, shown),
            four.map(|state| state.items.get(id).map(|item| &item.parts)),
        );
    }
    for key in every(four.map(|state| &state.addresses)) {
        let shown = [now[0], now[1], begun[0], begun[1]]
            .into_iter()
            .find_map(|state| state.addresses.get(key));
        let Some(shown) = shown else { continue };
        let parts = four.map(|state| whole(state.addresses.get(key).map(|one| &one.digest)));
        note(
            What::Address(key.clone()),
            address_name(shown, |id| item(&id).map(|item| item_name(id, item))),
            parts.each_ref().map(Option::as_ref),
        );
    }
    for id in every(four.map(|state| &state.files)) {
        let parts = four.map(|state| whole(state.files.get(id)));
        note(
            What::File(*id),
            format!("file {id}"),
            parts.each_ref().map(Option::as_ref),
        );
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(of: &[(&str, &str)]) -> Parts {
        of.iter()
            .map(|(name, digest)| ((*name).to_owned(), (*digest).to_owned()))
            .collect()
    }

    fn sides(
        preview_begun: &[(&str, &str)],
        live_begun: &[(&str, &str)],
        preview_now: &[(&str, &str)],
        live_now: &[(&str, &str)],
    ) -> Option<(Side, Vec<String>)> {
        let four = [preview_begun, live_begun, preview_now, live_now].map(parts);
        stand(
            [Some(&four[0]), Some(&four[1])],
            [Some(&four[2]), Some(&four[3])],
        )
        .map(|(side, _, parts)| (side, parts))
    }

    #[test]
    fn who_changed_what_is_told_apart() {
        let begun = [("a", "1"), ("b", "1")];
        let one = |parts: &[&str]| {
            parts
                .iter()
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(sides(&begun, &begun, &begun, &begun), None);
        assert_eq!(
            sides(&begun, &begun, &[("a", "2"), ("b", "1")], &begun),
            Some((Side::Preview, one(&["a"])))
        );
        assert_eq!(
            sides(&begun, &begun, &begun, &[("a", "2"), ("b", "1")]),
            Some((Side::Live, one(&["a"])))
        );
        // Another part of the same item, on the other side: a person looks at it.
        assert_eq!(
            sides(
                &begun,
                &begun,
                &[("a", "2"), ("b", "1")],
                &[("a", "1"), ("b", "2")]
            ),
            Some((Side::Both, one(&["a"])))
        );
        assert_eq!(
            sides(
                &begun,
                &begun,
                &[("a", "2"), ("b", "1")],
                &[("a", "2"), ("b", "1")]
            ),
            Some((Side::Same, one(&["a"])))
        );
        // Half of it was brought already: the other half is what is left to bring.
        assert_eq!(
            sides(
                &begun,
                &begun,
                &[("a", "2"), ("b", "2")],
                &[("a", "2"), ("b", "1")]
            ),
            Some((Side::Preview, one(&["b"])))
        );
    }

    #[test]
    fn what_the_copy_replaced_is_no_change_and_is_told_when_it_was_changed_later() {
        let (copy, live) = ([("a", "stand-in")], [("a", "address")]);
        assert_eq!(sides(&copy, &live, &copy, &live), None);

        let state = |digest: &str| State {
            documents: BTreeMap::from([("system.site".to_owned(), digest.to_owned())]),
            ..State::default()
        };
        let (copy, live, now) = (state("stand-in"), state("address"), state("new"));
        let found = compare([&copy, &live], [&now, &live]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].side, Side::Preview);
        assert_eq!(found[0].stand_ins, [WHOLE]);
        assert!(found[0].parts.is_empty());
    }
}
