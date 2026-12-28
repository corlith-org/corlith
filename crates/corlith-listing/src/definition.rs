//! The listing definition (`listing.<name>`) and its checks.
//!
//! Every object refuses keys it does not declare. Checks come in two kinds, as for display
//! documents: those of the definition alone ([`Listing::problems`], run by the configuration
//! schema on every import), and those against the subtypes it covers
//! ([`Listing::problems_against`], run when saving, on import and at start). What needs the
//! site — the page path, the presentation names, the term sets — is checked by the kernel.

use std::collections::BTreeSet;

use corlith_core::{Identifier, Text, ValidationErrors, msg};
use corlith_entity::{Quantifier, Subtype};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::compile::{self, FieldMap};
use crate::groups::Groups;
use crate::{
    MAX_CHOICES, MAX_CRITERIA, MAX_DEPTH, MAX_DESCRIPTION_CHARS, MAX_FOLLOWED, MAX_LABEL_CHARS,
    MAX_PAGE_SIZE, MAX_PATH_CHARS, MAX_SHOWN_FIELDS, MAX_SORTS, MAX_SUBTYPES, MAX_THROUGH,
    MAX_VISITOR_FILTERS, MAX_VISITOR_SORTS, MAX_VISITOR_VALUE_CHARS, RESERVED_KEYS,
};

/// A listing: what it selects, how it orders and pages, what visitors may adjust and how its
/// results are shown, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listing {
    pub name: Identifier,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub entity_type: Identifier,
    /// The subtypes it covers (at least one).
    pub subtypes: Vec<Identifier>,
    #[serde(default)]
    pub criteria: Criteria,
    /// Earlier keys first; none: newest first. Ties always fall back to the item's id.
    #[serde(default)]
    pub sort: Vec<SortSpec>,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    #[serde(default)]
    pub paging: Paging,
    #[serde(default)]
    pub visitor_filters: Vec<VisitorFilter>,
    #[serde(default)]
    pub visitor_sorts: Vec<VisitorSort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<AddressParameter>,
    #[serde(default)]
    pub show: Show,
    /// Its page and its piece show groups of the items instead, until a visitor chooses one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Groups>,
    /// Shown when nothing matches (plain text; empty: the frontend's own words).
    #[serde(default)]
    pub empty_text: String,
    /// The public page, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageSpec>,
    /// Readable through the web API (`/api/v1/listings/<name>/items`).
    #[serde(default)]
    pub api: bool,
}

fn default_page_size() -> u32 {
    10
}

/// Whether every or any criterion of a group must hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    #[default]
    All,
    Any,
}

/// The criteria of a listing: a group at the top level.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Criteria {
    #[serde(rename = "match", default)]
    pub matching: Match,
    #[serde(default)]
    pub items: Vec<Criterion>,
}

/// What a condition is about: one of the item's own properties, or a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum On {
    Title,
    Published,
    Author,
    Created,
    Updated,
    /// The language the item was written in (its original's).
    Language,
    Field,
}

impl On {
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Published => "published",
            Self::Author => "author",
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Language => "language",
            Self::Field => "field",
        }
    }
}

/// A comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Eq,
    Ne,
    In,
    Contains,
    Gt,
    Gte,
    Lt,
    Lte,
    IsNull,
    IsNotNull,
    /// Within the last so many days (a number of days, 1 to `MAX_WITHIN_DAYS`).
    WithinDays,
    /// From now on, for a date and time field (no value): what is still to come.
    Upcoming,
}

impl Op {
    /// Whether the comparison is with the time of the request.
    pub fn counts_from_now(self) -> bool {
        matches!(self, Self::WithinDays | Self::Upcoming)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::In => "in",
            Self::Contains => "contains",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::IsNull => "is_null",
            Self::IsNotNull => "is_not_null",
            Self::WithinDays => "within_days",
            Self::Upcoming => "upcoming",
        }
    }
}

/// One criterion: a condition or a group of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Criterion {
    Condition {
        /// A reference field: the condition is on an item it names, not on the listed item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through: Option<Identifier>,
        on: On,
        /// The field, when `on` is `field`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        field: Option<Identifier>,
        op: Op,
        #[serde(default, skip_serializing_if = "Value::is_null")]
        value: Value,
        /// For a field holding several values (default: any of them).
        #[serde(default)]
        quantifier: Quantifier,
    },
    Group {
        #[serde(rename = "match", default)]
        matching: Match,
        #[serde(default)]
        items: Vec<Criterion>,
    },
}

/// What a sort key orders by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    Created,
    Updated,
    Title,
    Field,
}

/// One sort key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortSpec {
    /// A reference field: the key is the first item's it names, not the listed item's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Identifier>,
    pub by: SortBy,
    /// The field, when `by` is `field` (a sortable one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Identifier>,
    #[serde(default)]
    pub descending: bool,
}

/// Whether the results are paged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paging {
    /// One page of `page_size` results.
    None,
    /// Numbered pages (at most `MAX_PAGES`).
    #[default]
    Pages,
}

/// A value a visitor may choose for a filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// A filter a visitor may set, through the page address's query parameter `key`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisitorFilter {
    pub key: Identifier,
    pub label: String,
    /// A reference field: the filter is on an item it names, not on the listed item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Identifier>,
    pub on: On,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Identifier>,
    pub op: Op,
    /// When not empty, the only values a visitor may give.
    #[serde(default)]
    pub choices: Vec<Choice>,
}

/// A sort order a visitor may choose, through the query parameter `sort=<key>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisitorSort {
    pub key: Identifier,
    pub label: String,
    pub sort: Vec<SortSpec>,
}

/// The value a page address carries after the listing's path (`/<path>/<value>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddressParameter {
    /// A term (by id) the item references through `field`, a reference field to terms.
    Term {
        field: Identifier,
        #[serde(default)]
        required: bool,
    },
    /// An author (by account id): the items they own.
    Author {
        #[serde(default)]
        required: bool,
    },
}

impl AddressParameter {
    pub fn required(&self) -> bool {
        match self {
            Self::Term { required, .. } | Self::Author { required } => *required,
        }
    }
}

/// How a table or list of fields is laid out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Table,
    List,
}

/// How each result is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "style", rename_all = "snake_case", deny_unknown_fields)]
pub enum Show {
    /// Through a presentation of the item's subtype (its render tree); none named: `summary`.
    Presentation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        presentation: Option<Identifier>,
    },
    /// The item's title (linked) and these fields, each through its type's default presenter.
    Fields {
        fields: Vec<ShownField>,
        #[serde(default)]
        layout: Layout,
    },
}

/// One column of a table or list: a field of the item, or something of the items one of its
/// reference fields names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ShownField {
    Own(Identifier),
    Referenced(ReferencedField),
}

/// The title of the items reference field `through` names, or their field `field`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferencedField {
    pub through: Identifier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Identifier>,
}

impl ReferencedField {
    /// What the column is called in a result's tree: no field has a dot in its name.
    pub fn name(&self) -> String {
        let field = self.field.as_ref().map_or("", Identifier::as_str);
        format!("{}.{field}", self.through)
    }
}

impl ShownField {
    pub fn name(&self) -> String {
        match self {
            Self::Own(field) => field.to_string(),
            Self::Referenced(referenced) => referenced.name(),
        }
    }

    /// Why it cannot be shown, if it cannot.
    fn problem(&self, fields: &FieldMap) -> Option<Text> {
        let (through, field) = match self {
            Self::Own(field) => (None, Some(field)),
            Self::Referenced(ReferencedField { through, field }) => (Some(through), field.as_ref()),
        };
        if let Some(problem) = fields.follow_problem(through) {
            return Some(problem);
        }
        let field = field?;
        let name = field.as_str();
        match fields.definition_at(through, field) {
            None => Some(msg!("listing-not-a-field", field = name).into()),
            // Made of parts with files and items of their own, for the page of the item it
            // belongs to.
            Some(found) if through.is_some() && found.field_type.as_str() == "composition" => {
                Some(msg!("listing-cannot-show", field = name).into())
            }
            Some(_) => None,
        }
    }
}

impl Default for Show {
    fn default() -> Self {
        Self::Presentation { presentation: None }
    }
}

impl Show {
    /// The presentation results are shown in (`summary` unless one is named); `None` for a
    /// table or list of fields.
    pub fn presentation(&self) -> Option<&str> {
        match self {
            Self::Presentation { presentation } => Some(
                presentation
                    .as_ref()
                    .map_or(corlith_display::SUMMARY, Identifier::as_str),
            ),
            Self::Fields { .. } => None,
        }
    }
}

/// A feed of the listing's page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feed {
    #[default]
    None,
    Atom,
    Rss,
}

/// The public page of a listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageSpec {
    /// The page's address (an alias-like site path: cleaned, canonical, not reserved).
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub noindex: bool,
    /// Its feed (at `<path>/feed`), of what a visitor who is not signed in may view.
    #[serde(default)]
    pub feed: Feed,
    /// The breadcrumbs of an item of a content type this listing shows name this page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub breadcrumbs: bool,
}

/// Plain one-line text of at most `max` characters, required unless `optional`.
pub(crate) fn text_problem(text: &str, max: usize, optional: bool) -> Option<Text> {
    match corlith_display::text::clean(text, max) {
        Ok(cleaned) if cleaned.is_empty() && !optional => Some(msg!("listing-required").into()),
        Ok(_) => None,
        Err(problem) => Some(problem),
    }
}

impl Listing {
    /// The document name: `listing.<name>`.
    pub fn document(name: &str) -> String {
        format!("{}{name}", crate::DOCUMENT_PREFIX)
    }

    pub fn document_name(&self) -> String {
        Self::document(self.name.as_str())
    }

    /// Every field the definition itself always selects, sorts, groups or sums up on (its
    /// criteria, its sort order, the address parameter's field, its groups) — not what visitors
    /// may choose. While a viewer could be refused one of them, the listing cannot run (the
    /// kernel's field access rule).
    pub fn fixed_fields(&self) -> BTreeSet<Used> {
        let mut out = BTreeSet::new();
        each_condition(&self.criteria.items, &mut |through, field| {
            out.extend(uses(through, field));
        });
        out.extend(self.sort.iter().flat_map(SortSpec::fields));
        if let Some(AddressParameter::Term { field, .. }) = &self.parameter {
            out.insert(Used::own(field));
        }
        if let Some(groups) = &self.groups {
            out.extend(groups.fields().map(Used::own));
        }
        out
    }

    /// The reference fields the listing looks through: at an item another one names, for a
    /// condition, a sort key, a column, a visitor's filter or a group.
    pub fn followed(&self) -> BTreeSet<Identifier> {
        let mut out = BTreeSet::new();
        each_condition(&self.criteria.items, &mut |through, _| {
            out.extend(through.cloned());
        });
        let sorts = self.visitor_sorts.iter().flat_map(|choice| &choice.sort);
        out.extend(
            self.sort
                .iter()
                .chain(sorts)
                .filter_map(|sort| sort.through.clone()),
        );
        out.extend(
            self.visitor_filters
                .iter()
                .filter_map(|filter| filter.through.clone()),
        );
        if let Show::Fields { fields, .. } = &self.show {
            out.extend(fields.iter().filter_map(|field| match field {
                ShownField::Own(_) => None,
                ShownField::Referenced(referenced) => Some(referenced.through.clone()),
            }));
        }
        out
    }

    /// Whether what the listing shows can change with time alone: a criterion, or a filter a
    /// visitor may set, counts from now ([`Op::counts_from_now`]).
    pub fn relative_to_now(&self) -> bool {
        fn walk(items: &[Criterion]) -> bool {
            items.iter().any(|item| match item {
                Criterion::Condition { op, .. } => op.counts_from_now(),
                Criterion::Group { items, .. } => walk(items),
            })
        }
        walk(&self.criteria.items)
            || self
                .visitor_filters
                .iter()
                .any(|filter| filter.op.counts_from_now())
    }

    /// Problems of the definition on its own (errors keyed by path within it).
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if let Some(problem) = text_problem(&self.label, MAX_LABEL_CHARS, false) {
            errors.add("label", problem);
        }
        if let Some(problem) = text_problem(&self.description, MAX_DESCRIPTION_CHARS, true) {
            errors.add("description", problem);
        }
        if let Some(problem) = text_problem(&self.empty_text, MAX_DESCRIPTION_CHARS, true) {
            errors.add("empty_text", problem);
        }
        if self.subtypes.is_empty() || self.subtypes.len() > MAX_SUBTYPES {
            errors.add(
                "subtypes",
                msg!("listing-subtypes-count", max = MAX_SUBTYPES),
            );
        }
        if self.subtypes.iter().collect::<BTreeSet<_>>().len() != self.subtypes.len() {
            errors.add("subtypes", msg!("listing-subtypes-twice"));
        }
        self.criteria_problems(&mut errors);
        sort_problems(&mut errors, "sort", &self.sort);
        if !(1..=MAX_PAGE_SIZE).contains(&self.page_size) {
            errors.add("page_size", msg!("listing-page-size", max = MAX_PAGE_SIZE));
        }
        self.visitor_problems(&mut errors);
        if let Show::Fields { fields, .. } = &self.show {
            if fields.is_empty() || fields.len() > MAX_SHOWN_FIELDS {
                errors.add(
                    "show.fields",
                    msg!("listing-show-count", max = MAX_SHOWN_FIELDS),
                );
            }
            if fields.iter().collect::<BTreeSet<_>>().len() != fields.len() {
                errors.add("show.fields", msg!("listing-show-twice"));
            }
        }
        if let Some(groups) = &self.groups {
            groups.problems(&mut errors);
        }
        if self.followed().len() > MAX_FOLLOWED {
            errors.add(
                "criteria",
                msg!("listing-followed-count", max = MAX_FOLLOWED),
            );
        }
        let mut through = self
            .visitor_filters
            .iter()
            .filter(|filter| filter.through.is_some())
            .count();
        each_condition(&self.criteria.items, &mut |field, _| {
            through += usize::from(field.is_some());
        });
        if through > MAX_THROUGH {
            errors.add("criteria", msg!("listing-through-count", max = MAX_THROUGH));
        }
        if let Some(page) = &self.page {
            if !page.path.starts_with('/') || page.path.chars().count() > MAX_PATH_CHARS {
                errors.add("page.path", msg!("listing-path-form", max = MAX_PATH_CHARS));
            }
            if let Some(problem) = text_problem(&page.title, MAX_LABEL_CHARS, false) {
                errors.add("page.title", problem);
            }
            if let Some(problem) = text_problem(&page.description, MAX_DESCRIPTION_CHARS, true) {
                errors.add("page.description", problem);
            }
        }
        if self.parameter.is_some() && self.page.is_none() {
            errors.add("parameter", msg!("listing-parameter-needs-page"));
        }
        if self
            .page
            .as_ref()
            .is_some_and(|page| page.feed != Feed::None)
            && self
                .parameter
                .as_ref()
                .is_some_and(AddressParameter::required)
        {
            errors.add("page.feed", msg!("listing-feed-parameter"));
        }
        errors
    }

    fn criteria_problems(&self, errors: &mut ValidationErrors) {
        let mut count = 0;
        criteria_walk(
            errors,
            "criteria.items",
            &self.criteria.items,
            1,
            &mut count,
        );
        if count > MAX_CRITERIA {
            errors.add(
                "criteria",
                msg!("listing-criteria-count", max = MAX_CRITERIA),
            );
        }
    }

    fn visitor_problems(&self, errors: &mut ValidationErrors) {
        if self.visitor_filters.len() > MAX_VISITOR_FILTERS {
            errors.add(
                "visitor_filters",
                msg!("listing-filters-count", max = MAX_VISITOR_FILTERS),
            );
        }
        let mut keys = BTreeSet::new();
        for filter in &self.visitor_filters {
            let at = format!("visitor_filters.{}", filter.key);
            if RESERVED_KEYS.contains(&filter.key.as_str()) {
                errors.add(
                    &at,
                    msg!("listing-filter-reserved", key = filter.key.as_str()),
                );
            }
            if !keys.insert(filter.key.as_str()) {
                errors.add(&at, msg!("listing-used-twice"));
            }
            if let Some(problem) = text_problem(&filter.label, MAX_LABEL_CHARS, false) {
                errors.add(format!("{at}.label"), problem);
            }
            if (filter.on == On::Field) != filter.field.is_some() {
                errors.add(format!("{at}.field"), msg!("listing-filter-field-exactly"));
            }
            if filter.on != On::Field
                && let Some(problem) = compile::visitor_property_problem(filter.on, filter.op)
            {
                errors.add(format!("{at}.op"), problem);
            }
            if filter.choices.len() > MAX_CHOICES {
                errors.add(
                    format!("{at}.choices"),
                    msg!("listing-choices-count", max = MAX_CHOICES),
                );
            }
            for choice in &filter.choices {
                if let Some(problem) = text_problem(&choice.label, MAX_LABEL_CHARS, false) {
                    errors.add(format!("{at}.choices"), problem);
                }
                if let Some(problem) = text_problem(&choice.value, MAX_VISITOR_VALUE_CHARS, false) {
                    errors.add(format!("{at}.choices"), problem);
                }
            }
        }
        if self.visitor_sorts.len() > MAX_VISITOR_SORTS {
            errors.add(
                "visitor_sorts",
                msg!("listing-sorts-count", max = MAX_VISITOR_SORTS),
            );
        }
        let mut sort_keys = BTreeSet::new();
        for choice in &self.visitor_sorts {
            let at = format!("visitor_sorts.{}", choice.key);
            if !sort_keys.insert(choice.key.as_str()) {
                errors.add(&at, msg!("listing-used-twice"));
            }
            if let Some(problem) = text_problem(&choice.label, MAX_LABEL_CHARS, false) {
                errors.add(format!("{at}.label"), problem);
            }
            if choice.sort.is_empty() {
                errors.add(format!("{at}.sort"), msg!("listing-sort-needs-key"));
            }
            sort_problems(errors, &format!("{at}.sort"), &choice.sort);
        }
    }

    /// [`problems`](Self::problems) plus those against `subtypes` (the stored or imported
    /// subtypes of the listing's entity type, and of the types its references may lead to): every listed subtype exists, every field named is
    /// a field of at least one listed subtype with one type in all of them, conditions and
    /// sorts suit its type, the address parameter's field references terms.
    pub fn problems_against(&self, subtypes: &[Subtype]) -> ValidationErrors {
        let mut errors = self.problems();
        let covered: Vec<&Subtype> = self
            .subtypes
            .iter()
            .filter_map(|name| {
                subtypes.iter().find(|subtype| {
                    &subtype.name == name && subtype.entity_type == self.entity_type
                })
            })
            .collect();
        for name in &self.subtypes {
            if !covered.iter().any(|subtype| &subtype.name == name) {
                errors.add(
                    "subtypes",
                    msg!(
                        "listing-not-content-type",
                        name = format!("{}.{name}", self.entity_type)
                    ),
                );
            }
        }
        let owned: Vec<Subtype> = covered.into_iter().cloned().collect();
        let fields = match FieldMap::among(&owned, subtypes) {
            Ok(fields) => fields,
            Err(problem) => {
                errors.add("subtypes", problem);
                return errors;
            }
        };
        let probe = crate::compile::Context::probe();
        fields_walk(
            &mut errors,
            "criteria.items",
            &self.criteria.items,
            &fields,
            &probe,
        );
        for (at, sorts) in std::iter::once(("sort".to_owned(), &self.sort)).chain(
            self.visitor_sorts
                .iter()
                .map(|choice| (format!("visitor_sorts.{}.sort", choice.key), &choice.sort)),
        ) {
            for sort in sorts {
                if let Some(problem) = fields.follow_problem(sort.through.as_ref()) {
                    errors.add(&at, problem);
                    continue;
                }
                if let Some(field) = &sort.field {
                    match fields.kind_at(sort.through.as_ref(), field) {
                        None => {
                            errors.add(&at, msg!("listing-not-a-field", field = field.as_str()));
                        }
                        Some(kind) if !kind.sortable() => {
                            errors.add(&at, msg!("listing-cannot-sort", field = field.as_str()));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        for filter in &self.visitor_filters {
            let at = format!("visitor_filters.{}", filter.key);
            if let Some(problem) = fields.follow_problem(filter.through.as_ref()) {
                errors.add(format!("{at}.field"), problem);
                continue;
            }
            if let Some(field) = &filter.field {
                match fields.kind_at(filter.through.as_ref(), field) {
                    None => {
                        errors.add(
                            format!("{at}.field"),
                            msg!("listing-not-a-field", field = field.as_str()),
                        );
                    }
                    Some(kind) => {
                        if let Some(problem) = compile::visitor_field_problem(kind, filter.op) {
                            errors.add(format!("{at}.op"), problem);
                        }
                    }
                }
            }
        }
        if let Some(AddressParameter::Term { field, .. }) = &self.parameter {
            match fields.definition(field) {
                Some(definition) if compile::references_terms(definition) => {}
                Some(_) => {
                    errors.add(
                        "parameter.field",
                        msg!("listing-not-term-reference", field = field.as_str()),
                    );
                }
                None => {
                    errors.add(
                        "parameter.field",
                        msg!("listing-not-a-field", field = field.as_str()),
                    );
                }
            }
        }
        if let Show::Fields { fields: shown, .. } = &self.show {
            for problem in shown.iter().filter_map(|field| field.problem(&fields)) {
                errors.add("show.fields", problem);
            }
        }
        if let Some(groups) = &self.groups {
            groups.problems_against(&fields, &mut errors);
        }
        errors
    }
}

fn sort_problems(errors: &mut ValidationErrors, at: &str, sorts: &[SortSpec]) {
    if sorts.len() > MAX_SORTS {
        errors.add(at, msg!("listing-sort-keys-count", max = MAX_SORTS));
    }
    for sort in sorts {
        if (sort.by == SortBy::Field) != sort.field.is_some() {
            errors.add(at, msg!("listing-sort-field-exactly"));
        }
    }
}

/// Shape problems of criteria (alone), counting them into `count`.
fn criteria_walk(
    errors: &mut ValidationErrors,
    at: &str,
    items: &[Criterion],
    depth: usize,
    count: &mut usize,
) {
    if depth > MAX_DEPTH {
        errors.add(at, msg!("listing-groups-deep", max = MAX_DEPTH));
        return;
    }
    let probe = crate::compile::Context::probe();
    for (index, item) in items.iter().enumerate() {
        *count += 1;
        let here = format!("{at}.{index}");
        match item {
            Criterion::Condition {
                on,
                field,
                op,
                value,
                ..
            } => {
                if (*on == On::Field) != field.is_some() {
                    errors.add(
                        format!("{here}.field"),
                        msg!("listing-condition-field-exactly"),
                    );
                    continue;
                }
                if *on != On::Field
                    && let Err(problem) = compile::property_restriction(*on, *op, value, &probe)
                {
                    errors.add(format!("{here}.value"), problem);
                }
            }
            Criterion::Group { items, .. } => {
                if items.is_empty() {
                    errors.add(&here, msg!("listing-group-empty"));
                }
                criteria_walk(errors, &format!("{here}.items"), items, depth + 1, count);
            }
        }
    }
}

/// A field a listing reads: of the listed items, or of the items reference field `through` names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Used {
    pub through: Option<Identifier>,
    pub field: Identifier,
}

impl Used {
    pub fn own(field: &Identifier) -> Self {
        Self {
            through: None,
            field: field.clone(),
        }
    }
}

/// The fields a use of `field` through `through` reads: the reference itself is one.
pub(crate) fn uses<'a>(
    through: Option<&'a Identifier>,
    field: Option<&'a Identifier>,
) -> impl Iterator<Item = Used> + use<'a> {
    let named = field.map(|field| Used {
        through: through.cloned(),
        field: field.clone(),
    });
    through.map(Used::own).into_iter().chain(named)
}

impl SortSpec {
    /// The fields the key reads.
    pub fn fields(&self) -> impl Iterator<Item = Used> + use<'_> {
        uses(self.through.as_ref(), self.field.as_ref())
    }
}

impl VisitorFilter {
    /// The fields the filter reads.
    pub fn fields(&self) -> impl Iterator<Item = Used> + use<'_> {
        uses(self.through.as_ref(), self.field.as_ref())
    }
}

/// Hand `through` and `field` of every condition in `items` to `visit`.
fn each_condition(
    items: &[Criterion],
    visit: &mut dyn FnMut(Option<&Identifier>, Option<&Identifier>),
) {
    for item in items {
        match item {
            Criterion::Condition { through, field, .. } => visit(through.as_ref(), field.as_ref()),
            Criterion::Group { items, .. } => each_condition(items, visit),
        }
    }
}

/// The values of a condition: those of a list, or the one.
pub fn each_value(value: &Value) -> impl Iterator<Item = &Value> {
    match value {
        Value::Array(values) => values.iter(),
        one => std::slice::from_ref(one).iter(),
    }
}

/// Hand every text a condition of listing document `data` compares a field with to `visit`, with the
/// reference field the condition looks through, if it does, and the field's name.
pub fn each_compared(data: &mut Value, visit: &mut dyn FnMut(Option<&str>, &str, &mut String)) {
    type Visit<'a> = &'a mut dyn FnMut(Option<&str>, &str, &mut String);

    fn walk(items: Option<&mut Value>, visit: Visit<'_>) {
        for item in items.and_then(Value::as_array_mut).into_iter().flatten() {
            if item.get("items").is_some() {
                walk(item.get_mut("items"), visit);
                continue;
            }
            let named = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
            let Some(field) = named("field") else {
                continue;
            };
            let through = named("through");
            let through = through.as_deref();
            match item.get_mut("value") {
                Some(Value::String(text)) => visit(through, &field, text),
                Some(Value::Array(values)) => {
                    for value in values {
                        if let Value::String(text) = value {
                            visit(through, &field, text);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    walk(
        data.get_mut("criteria")
            .and_then(|criteria| criteria.get_mut("items")),
        visit,
    );
}

/// Field problems of criteria (against the subtypes).
fn fields_walk(
    errors: &mut ValidationErrors,
    at: &str,
    items: &[Criterion],
    fields: &FieldMap,
    probe: &crate::compile::Context<'_>,
) {
    for (index, item) in items.iter().enumerate() {
        let here = format!("{at}.{index}");
        match item {
            Criterion::Condition {
                through: Some(through),
                ..
            } if fields.follow_problem(Some(through)).is_some() => {
                if let Some(problem) = fields.follow_problem(Some(through)) {
                    errors.add(format!("{here}.through"), problem);
                }
            }
            Criterion::Condition {
                through,
                on: On::Field,
                field: Some(field),
                op,
                value,
                ..
            } => match fields.kind_at(through.as_ref(), field) {
                None => {
                    errors.add(
                        format!("{here}.field"),
                        msg!("listing-not-a-field", field = field.as_str()),
                    );
                }
                Some(kind) => {
                    // Only a term is named by its key.
                    if fields
                        .definition_at(through.as_ref(), field)
                        .is_some_and(|field| !compile::references_terms(field))
                        && kind == corlith_entity::FieldKind::Reference
                        && each_value(value).any(|value| compile::named_term(value).is_some())
                    {
                        errors.add(format!("{here}.value"), msg!("listing-must-be-id"));
                    } else if let Err(problem) = compile::field_condition(kind, *op, value, probe) {
                        errors.add(format!("{here}.value"), problem);
                    }
                }
            },
            Criterion::Condition { .. } => {}
            Criterion::Group { items, .. } => {
                fields_walk(errors, &format!("{here}.items"), items, fields, probe);
            }
        }
    }
}
