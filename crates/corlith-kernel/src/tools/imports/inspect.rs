//! `import.inspect`: what an export file holds that a mapping file can name, and a mapping file
//! to begin from. Nothing of the site is changed; the one file it may write is a new one, where
//! the operator says.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use corlith_core::{Error, Result, Text};
use corlith_import::{Inspection, Mapping, OwnName, Shown, Survey, source_named};
use corlith_tools::{CliShape, Definition, Effect, Front, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::{Invoker, Reads, Writes};
use super::custom::CustomTo;
use super::places::{self, Places, Words, shown};
use crate::context::AppContext;
use crate::imports::IMPORT_ADMINISTER;

const INSPECT_TOOL: Definition = Definition {
    name: "import.inspect",
    summary: "Read an export file and list what a mapping file can name: the types of its entries with the values they have of their own (custom fields: how often each occurs, what its values look like, and an example with every letter as `a` and every digit as `9`; the names of the parts a value has are shown when most values have them and masked in the same way otherwise), its sets of terms, menus, authors and languages. With --write FILE, also write a mapping file to begin from: it proposes a field of the same name where one fits and `skip` elsewhere, and is to be read and edited by a person. A file that is there is never overwritten. Nothing of the site is changed. The operator's only.",
    permissions: &[IMPORT_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["export_file"],
        ..CliShape::words(&["import", "inspect"])
    },
    not_on: &[
        (Front::Api, super::ON_THE_SERVER),
        (Front::Agent, super::ON_THE_SERVER),
    ],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct InspectInput {
    /// The export file, on the machine the site runs on.
    export_file: String,
    /// Write a mapping file to begin from to this path; refused when something is there.
    #[serde(default)]
    write: Option<String>,
    /// What wrote the file (default: `wordpress-export`, the only one yet).
    #[serde(default)]
    source: Option<String>,
}

/// The values entries of a type have of their own under one name.
#[derive(Debug, Clone, Serialize, JsonSchema)]
struct OwnRow {
    name: String,
    /// How many entries have it.
    entries: u64,
    /// The most values one entry has under it.
    most: u64,
    /// What its values look like.
    shape: String,
    /// One of them, every letter as `a` and every digit as `9`; signs beyond ASCII, and those of a
    /// value that has nothing else, as `*`.
    example: String,
    /// How many of its values cannot be read (they hold objects, or are broken).
    unreadable: u64,
    /// The field the mapping file proposes, if one has the name and fits.
    field: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
struct TypeRow {
    name: String,
    entries: u64,
    /// The content type its entries go to without a mapping file, if there is one.
    goes_to: Option<String>,
    own: Vec<OwnRow>,
}

/// Something the file names and how often.
#[derive(Debug, Clone, Serialize, JsonSchema)]
struct Named {
    name: String,
    count: u64,
    /// Where it goes without a mapping file, if anywhere.
    goes_to: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Inspected {
    /// The address of the old site.
    site: String,
    types: Vec<TypeRow>,
    /// Names of values past those kept.
    more_names: u64,
    term_sets: Vec<Named>,
    menus: Vec<Named>,
    /// Login names, with how many entries each wrote.
    authors: Vec<Named>,
    languages: Vec<Named>,
    /// Where the mapping file was written.
    written: Option<String>,
}

pub(super) struct Plan {
    found: Inspected,
    mapping: String,
    write: Option<String>,
}

pub(super) struct ImportInspect;

#[async_trait]
impl Tool<AppContext, Invoker> for ImportInspect {
    type Input = InspectInput;
    type Output = Inspected;
    type Plan = Plan;

    fn definition(&self) -> &'static Definition {
        &INSPECT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: InspectInput) -> Result<Plan> {
        if !site.by_operator() {
            return Err(Error::access_denied(super::ON_THE_SERVER));
        }
        site.require(IMPORT_ADMINISTER).await?;
        let name = input.source.as_deref().unwrap_or("wordpress-export");
        let source = source_named(name)
            .ok_or_else(|| Error::invalid("source", Text::plain("no such source of imports")))?;
        let (survey, own) = site.import_inspection(source, &input.export_file).await?;
        let places = Box::pin(places::places(site, &survey, &Mapping::default())).await?;
        let found = inspected(&survey, &own, &places);
        let mapping = proposal(&survey, &found);
        if input.write.is_some() {
            // What is written is accepted as it is.
            let read = Mapping::parse(&mapping).map_err(|error| {
                Error::conflict(format!("no mapping file can be proposed: {error}"))
            })?;
            Box::pin(places::places(site, &survey, &read)).await?;
        }
        Ok(Plan {
            found,
            mapping,
            write: input.write,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: Plan) -> Result<Inspected> {
        if let Some(path) = &plan.write {
            site.write_import_mapping(path, &plan.mapping).await?;
        }
        Ok(Inspected {
            written: plan.write,
            ..plan.found
        })
    }

    fn text(&self, output: &Inspected) -> Vec<String> {
        let mut lines = vec![format!("From {}:", output.site)];
        let to = |to: &Option<String>| match to {
            Some(to) => format!(", to `{to}`"),
            None => ", nowhere yet".to_owned(),
        };
        for of_type in &output.types {
            lines.push(format!(
                "{} entries of type `{}`{}",
                of_type.entries,
                of_type.name,
                to(&of_type.goes_to)
            ));
            for own in &of_type.own {
                lines.push(format!("  `{}`: {}", own.name, described(own)));
            }
        }
        if output.more_names > 0 {
            lines.push(format!("  and {} values more", output.more_names));
        }
        for (what, all) in [
            ("terms of", &output.term_sets),
            ("links in the menu", &output.menus),
        ] {
            for named in all {
                lines.push(format!(
                    "{} {what} `{}`{}",
                    named.count,
                    named.name,
                    to(&named.goes_to)
                ));
            }
        }
        for named in &output.authors {
            lines.push(format!("{} entries by `{}`", named.count, named.name));
        }
        for named in &output.languages {
            lines.push(format!("{} entries in `{}`", named.count, named.name));
        }
        if let Some(path) = &output.written {
            lines.push(format!(
                "A mapping file to begin from is at {path}: read and edit it, then corlith import run --map {path} --dry-run"
            ));
        }
        lines
    }
}

/// `12 entries, up to 3 values each, a number, like 99.9`.
fn described(own: &OwnRow) -> String {
    let mut out = format!("{} entries", own.entries);
    if own.most > 1 {
        out.push_str(&format!(", up to {} values each", own.most));
    }
    out.push_str(&format!(", {}", own.shape));
    if !own.example.is_empty() {
        out.push_str(&format!(", like {}", own.example));
    }
    if own.unreadable > 0 {
        out.push_str(&format!(
            ", {} of its values cannot be read",
            own.unreadable
        ));
    }
    out
}

fn shape(own: &OwnName, survey: &Survey) -> String {
    if own.parted > 0 {
        let (parts, others) = (own.parts().join(", "), own.other_parts());
        return match (parts.is_empty(), others.is_empty()) {
            (false, true) => format!("a value with the parts {parts}"),
            (false, false) => {
                format!("a value with the parts {parts}, and others with names like {others}")
            }
            (true, _) => format!("a value with parts, with names like {others}"),
        };
    }
    own.names(survey).unwrap_or(own.shown.describe()).to_owned()
}

fn inspected(survey: &Survey, own: &Inspection, places: &Places) -> Inspected {
    let mut types: BTreeMap<&str, u64> = BTreeMap::new();
    let mut authors: BTreeMap<&str, u64> = BTreeMap::new();
    let mut languages: BTreeMap<&str, u64> = BTreeMap::new();
    for entry in &survey.entries {
        *types.entry(&entry.entry_type).or_default() += 1;
        if let Some(author) = &entry.author {
            *authors.entry(author).or_default() += 1;
        }
        if let Some(language) = &entry.language {
            *languages.entry(language).or_default() += 1;
        }
    }
    let types = types
        .into_iter()
        .map(|(name, entries)| {
            let place = places.types.get(name);
            let mut taken = BTreeSet::new();
            let own = own.own.get(name).into_iter().flatten();
            let own = own
                .map(|(name, own)| OwnRow {
                    name: name.clone(),
                    entries: own.entries,
                    most: own.most,
                    shape: shape(own, survey),
                    example: own.example.clone(),
                    unreadable: own.unreadable,
                    field: place.and_then(|place| {
                        let field = place.free_field(name)?;
                        let to = place.takes(field)?;
                        (fits(own, survey, &to) && taken.insert(field.name.to_string()))
                            .then(|| field.name.to_string())
                    }),
                })
                .collect();
            TypeRow {
                name: name.to_owned(),
                entries,
                goes_to: place.map(|place| place.subtype.name.to_string()),
                own,
            }
        })
        .collect();
    let mut sets: BTreeMap<&str, u64> = BTreeMap::new();
    for term in survey.terms.values() {
        *sets.entry(&term.set).or_default() += 1;
    }
    let named = |(name, count): (&str, u64), goes_to| Named {
        name: name.to_owned(),
        count,
        goes_to,
    };
    Inspected {
        site: shown(&survey.site.address),
        types,
        more_names: own.more,
        term_sets: sets
            .into_iter()
            .map(|set| {
                let place = places.sets.get(set.0);
                named(set, place.map(|place| place.subtype.name.to_string()))
            })
            .collect(),
        menus: survey
            .menus
            .values()
            .map(|menu| {
                let links = survey.menu_links.iter();
                let links = links.filter(|link| link.menu.as_ref() == Some(&menu.id));
                named(
                    (&menu.id, links.count() as u64),
                    places.menus.get(&menu.id).map(|place| place.name.clone()),
                )
            })
            .collect(),
        authors: authors.into_iter().map(|one| named(one, None)).collect(),
        languages: languages.into_iter().map(|one| named(one, None)).collect(),
        written: None,
    }
}

/// Whether what `own` looks like is what a field like `to` takes.
fn fits(own: &OwnName, survey: &Survey, to: &CustomTo) -> bool {
    let shown = own.shown;
    let names = own.names(survey);
    match to {
        CustomTo::Words(Words::Plain { max: Some(_), .. }) => {
            own.parted == 0 && !matches!(shown, Shown::Text | Shown::Markup)
        }
        CustomTo::Words(_) => own.parted == 0,
        CustomTo::Integer => matches!(shown, Shown::WholeNumber | Shown::YesNo),
        CustomTo::Decimal => matches!(shown, Shown::Number | Shown::WholeNumber | Shown::YesNo),
        CustomTo::YesNo => shown == Shown::YesNo,
        CustomTo::Date => shown == Shown::Date,
        CustomTo::Mail => shown == Shown::Mail,
        CustomTo::Link => shown == Shown::Link || own.has_part("url"),
        // Which values it allows is for a person to compare.
        CustomTo::Choice => shown <= Shown::Line && own.parted == 0,
        CustomTo::Image | CustomTo::File => {
            names == Some("the number of a file") || own.has_part("url")
        }
        CustomTo::Entry(_) => names == Some("the number of an entry"),
        CustomTo::Term(_) => names == Some("the number of a term"),
    }
}

/// `text` as a quoted word of the mapping file.
fn quoted(text: &str) -> String {
    json!(text).to_string()
}

/// A mapping file that says what would be done without one, and a line for each value entries
/// have of their own.
fn proposal(survey: &Survey, found: &Inspected) -> String {
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!("# Where the things of {} go here.", found.site));
    line("# Proposed by corlith import inspect: read every line, and change what is wrong.".into());
    line("# `skip` leaves something out. A line that begins with # says nothing.".into());
    line(String::new());
    line("# Who wrote what: a login name there, and the user name of an account here.".into());
    line("# authors:".into());
    for author in &found.authors {
        let name = survey.authors.get(&author.name);
        let name = name.map(|author| shown(&author.name)).unwrap_or_default();
        line(format!(
            "#   {}: USERNAME  # {name}, {} entries",
            quoted(&author.name),
            author.count
        ));
    }
    line("# default_author: USERNAME".into());
    if !found.types.is_empty() {
        line(String::new());
        line("types:".into());
    }
    for of_type in &found.types {
        let Some(to) = &of_type.goes_to else {
            line(format!(
                "  {}: skip  # {} entries: no content type here is like it",
                quoted(&of_type.name),
                of_type.entries
            ));
            continue;
        };
        line(format!(
            "  {}:  # {} entries",
            quoted(&of_type.name),
            of_type.entries
        ));
        line(format!("    type: {to}"));
        if of_type.own.is_empty() {
            continue;
        }
        line("    # Values its entries have of their own: the name of a field, or skip.".into());
        // One that begins with `_` is a program's own there, and often of no use.
        let (hidden, own): (Vec<&OwnRow>, Vec<&OwnRow>) = of_type
            .own
            .iter()
            .partition(|own| own.name.starts_with('_') && own.field.is_none());
        if !own.is_empty() {
            line("    custom:".into());
        }
        for own in own {
            line(format!(
                "      {}: {}  # {}",
                quoted(&own.name),
                own.field.as_deref().unwrap_or("skip"),
                described(own)
            ));
        }
        for own in hidden {
            line(format!(
                "      # {}: FIELD  # {}",
                quoted(&own.name),
                described(own)
            ));
        }
    }
    let mut lines = |head: &str, all: &[Named], what: &str| {
        if !all.is_empty() {
            out.push('\n');
            out.push_str(head);
            out.push('\n');
        }
        for named in all {
            out.push_str(&format!(
                "  {}: {}  # {} {what}\n",
                quoted(&named.name),
                named.goes_to.as_deref().unwrap_or("skip"),
                named.count
            ));
        }
    };
    lines("term_sets:", &found.term_sets, "terms");
    lines("menus:", &found.menus, "links");
    if !found.languages.is_empty() {
        out.push_str("\n# Languages: the code there, and that of a language of this site.\n");
        out.push_str("# languages:\n");
        for named in &found.languages {
            out.push_str(&format!(
                "#   {}: CODE  # {} entries\n",
                quoted(&named.name),
                named.count
            ));
        }
    }
    out.push_str(
        "\n# Old addresses of pages that were no entry.\n\
         # addresses:\n\
         #   authors: /writers  # a listing whose address takes an author\n\
         #   dates: /archive    # a page for years, months and days\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proposal_reads_whatever_the_file_calls_things() {
        for name in [
            "a: \"b\" # &c *d\n- e",
            "Q &A",
            "x *y",
            "&co",
            "*",
            "{a: &x b, c: *x}",
            "%TAG ! x",
        ] {
            reads_with(name);
        }
    }

    /// A proposal in which everything has the name `name` reads, and says what it should.
    fn reads_with(name: &str) {
        let own = OwnRow {
            name: name.to_owned(),
            entries: 2,
            most: 1,
            shape: "a line of text".to_owned(),
            example: "*aa &aa # *a".to_owned(),
            unreadable: 0,
            field: None,
        };
        let found = Inspected {
            site: "old.example".to_owned(),
            types: vec![TypeRow {
                name: name.to_owned(),
                entries: 2,
                goes_to: Some("article".to_owned()),
                own: vec![
                    own.clone(),
                    OwnRow {
                        name: "_x".to_owned(),
                        ..own.clone()
                    },
                    OwnRow {
                        name: "price".to_owned(),
                        field: Some("cost".to_owned()),
                        ..own
                    },
                ],
            }],
            more_names: 0,
            term_sets: vec![Named {
                name: name.to_owned(),
                count: 1,
                goes_to: None,
            }],
            menus: Vec::new(),
            authors: vec![Named {
                name: name.to_owned(),
                count: 1,
                goes_to: None,
            }],
            languages: Vec::new(),
            written: None,
        };
        let text = proposal(&Survey::default(), &found);
        let read = Mapping::parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
        assert!(read.authors.is_empty(), "nobody is given an account");
        assert_eq!(read.term_set(name), Some(None));
        let of_type = read.entry_type(name).expect("brought");
        assert_eq!(of_type.custom.len(), 2, "{text}");
        assert_eq!(of_type.custom[name].mapping(), None);
        let cost = of_type.custom["price"].mapping().expect("a field");
        assert_eq!(cost.field, "cost");
    }
}
