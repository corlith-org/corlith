//! **Account cards**: the site-defined fields of an account (a display name, a biography, a
//! portrait, links — whatever the site adds), kept apart from the account's authority.
//!
//! # The boundary
//!
//! A card is an entity of type [`CARD`] with one subtype of its own (also [`CARD`]), one per
//! account: the `account_cards` table links them, and **a card is an account's only through
//! its link** (a `card` row no link names, or whose `owner_id` is not the linked account, is
//! nobody's). Its fields are defined, presented and edited with the ordinary subtype,
//! presentation and entry-form machinery. **Nothing of the account's authority is ever in
//! it**: the username, the email address, the password and its hash, the status, the roles and
//! grants, the credential epoch, the two-step state and the tokens stay in the authority tables
//! behind the gate (`crate::governance`). The type's subtype refuses every field named like a
//! column or table of those ([`authority_names`], derived from the auth crate's schema, so a
//! new column is covered by itself: a naming guard), and no code copies an account's data into
//! a card. The card is never indexed for search, never listed (listings, the sitemap, feeds,
//! the admin's content lists), and `card` is closed to every generic path
//! ([`corlith_core::is_closed_entity_type`]): the generic entity access refuses every
//! operation on a card to every principal, no plugin capability or typed plugin hook names it
//! and the plugin host refuses it — so only this module reads and writes cards, by its own
//! rules below.
//!
//! # Who sees what
//!
//! Every card field has an **audience** in the site's card settings ([`SETTINGS_DOCUMENT`]):
//! `own` (the default: the account itself and holders of `user.administer`), `administrators`
//! (also holders of `user.view`) or `public` (also everyone who may see the card publicly).
//! The display name (the card's title) is shown wherever the card is. **A field is shown no
//! wider than its account agreed to** ([`Consent`]): the terms its own form showed when it last
//! saved its card, so widening the settings publishes nothing typed before.
//!
//! **Nothing about an account is public by default.** A card is public only when the site
//! opts in ([`Pages`]), the account turned its card on (only the account does, with
//! [`CARDS_PUBLISH_OWN`]) and agreed to the site's mode: `chosen` makes such cards public,
//! `authors` only those of accounts with published content. A card of an account that is not
//! active (blocked, awaiting confirmation, deleted) is shown to nobody but people
//! administrators. A card page (`/cards/<card id>`) answers "not found" alike for an unknown
//! card and one the visitor may not see, and card ids are not the accounts' ids. **Bylines**
//! (the author of an item named on public pages) show a public card's display name, linked to
//! its page, only when the site turns them on; the username is never shown publicly.
//!
//! **A file a card shows** (a portrait) is seen by exactly those who may see that field of that
//! card now ([`shows_file`], asked on every request for the file; sixty-fifth review BF1, BF4):
//! turned off, narrowed, blocked or deleted, the picture is gone with the field. For that the
//! file has to be private: a card takes no public file it does not hold already. Nor is anything
//! signed given out or taken for a file while a card shows it, and viewers of the card learn
//! nothing of the name it was uploaded under ([`crate::media`]; sixty-sixth review BG3, BG4).
//!
//! # Changing a card
//!
//! An account changes its own card with `cards.edit_own` (rate-limited). Changing someone
//! else's is a people change: `user.administer`, the takeover rule and the acting session's
//! step-up, audited `user.card` ([`crate::governance::run_account_action`]); it may turn the
//! card off, never on, and renaming a card that is on turns it off. The values are held to the
//! author rules of every save (text formats, the media writer rule) for whoever saves. A card
//! is created when it is first saved (accounts made before cards existed get theirs then:
//! nothing is migrated). A save of a card public neither before nor after it moves no shared
//! change counter; any other moves it as the last write of the save's one transaction, which
//! also records the card's link (a first save), its consent and its trimmed revisions, so no
//! page is rendered under the new counter from what the save is still changing. Deleting an account removes its link in the same commit, then its card (its
//! files are released under the media rules; the hourly sweep deletes what a failure left);
//! blocking one hides it at once on every instance (the gate moves the shared change counter
//! every cached page is keyed by).
//!
//! # Languages
//!
//! A card is written in the site language; it may have a **translation** per other language of
//! the site: its display name and the values of the card fields marked per-language, kept as a
//! row of the card type whose `translation_of` names the card (the entity layer's own storage
//! of language versions, written only by this module: the generic translation machinery, like
//! every generic path, refuses cards). Shared fields are the card's in every language. A
//! translation is written by whoever may write the card, under the same rules
//! ([`save_translation`]: the account itself with `cards.edit_own`, rate-limited with its card
//! saves; someone else as a people change through the gate, who may not rename it), held to
//! the same author rules; it never has a published state of its own and nothing of it is
//! consented to separately: **a card is shown in a language** ([`seen`], bylines) **exactly as
//! far as the card is** — the same public state, the same audiences and consent per field, the
//! same field access, decided on the card — with the translation's name and per-language values
//! where it has one in the page's language (or one of its fallbacks). Its revisions are trimmed
//! like the card's; it goes with the card (the same delete, so the same transaction) and is
//! deleted on its own by its writer ([`delete_translation`]).

mod name;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_auth::{Principal, User, UserStatus};
use corlith_cache::{Computed, Tag};
use corlith_core::{Error, Identifier, Permission, Result, ValidationErrors, msg};
use corlith_db::Timestamp;
use corlith_db::schema::{Column, Migration, Step, Table, Type, Unique};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{
    ConfigSchema, Entity, EntityData, EntityQuery, EntityTypeDef, FieldDefinition, NewEntity,
    Restriction, Subtype,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::access::EntityEdit;
use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::language::LanguageSettings;
use crate::module::{Module, Registrar};
use name::check_name;

/// The module's name (reserved).
pub const CARDS_MODULE: &str = "cards";
/// The entity type of cards, and its one subtype (closed to every generic path:
/// [`corlith_core::is_closed_entity_type`]).
pub const CARD: &str = corlith_core::ACCOUNT_CARD;
/// The site's card settings.
pub const SETTINGS_DOCUMENT: &str = "card.settings";
/// Choose what of the cards is public (restricted: it decides what the site discloses).
pub const CARDS_ADMINISTER: &str = "cards.administer";
/// Change one's own card (granted to `authenticated` when the module is installed).
pub const CARDS_EDIT_OWN: &str = "cards.edit_own";
/// Turn one's own card on, so it is public while the site shows cards (granted to nobody on
/// install: an open registration publishes no page by itself; eighteenth review J5).
pub const CARDS_PUBLISH_OWN: &str = "cards.publish_own";
/// See the people list and accounts (declared by the admin module).
pub const USER_VIEW: &str = "user.view";
/// The audit action of a settings change.
pub const SETTINGS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::CARD_SETTINGS_UPDATE;
/// The audit action of a change to someone else's card.
pub const CARD_CHANGE: crate::governance::AuditAction = crate::governance::actions::USER_CARD;
/// Where card pages are.
pub const PAGE_PREFIX: &str = "/cards";
/// The table linking accounts to their cards.
pub const LINKS_TABLE: &str = "account_cards";

const LINKS: Table = Table::new(LINKS_TABLE)
    .columns(&[
        Column::new("account_id", Type::Uuid),
        Column::new("card_id", Type::Uuid),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["account_id"])
    .uniques(&[Unique::new("account_cards_card_key", &["card_id"])]);

/// The module's schema.
pub const MIGRATIONS: &[Migration] = &[
    Migration::new(
        CARDS_MODULE,
        "0001_account_cards",
        &[Step::CreateTable(LINKS)],
    ),
    // What each account agreed to make public of its card ([`Consent`], JSON): absent for
    // cards saved before, which agreed to nothing (eighteenth review J3).
    Migration::new(
        CARDS_MODULE,
        "0002_card_consent",
        &[Step::AddColumn {
            table: LINKS_TABLE,
            column: Column::new("consent", Type::Text { max: None }).nullable(),
        }],
    ),
];

fn card() -> Result<Identifier> {
    Identifier::new(CARD)
}

/// Every name of the authority data: the tables of the auth crate's schema and each of their
/// columns, and the words a site might mirror them under. A card field may have none of them.
pub fn authority_names() -> BTreeSet<String> {
    let mut names: BTreeSet<String> = [
        "password",
        "roles",
        "role",
        "permissions",
        "grants",
        "token",
        "tokens",
        "two_step",
        "account",
        "account_id",
        "user",
        "user_id",
        "login",
        "secret",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for migration in corlith_auth::SCHEMA {
        for step in migration.steps {
            match step {
                Step::CreateTable(table) => {
                    names.insert(table.name.to_owned());
                    names.extend(table.columns.iter().map(|column| column.name.to_owned()));
                }
                Step::AddColumn { table, column } => {
                    names.insert((*table).to_owned());
                    names.insert(column.name.to_owned());
                }
                _ => {}
            }
        }
    }
    // A card's own entity properties keep their meaning; only field names are refused.
    names
}

/// The entity type of cards: one subtype, no field named after authority data.
pub fn entity_type() -> Result<EntityTypeDef> {
    Ok(EntityTypeDef::new(card()?, "Account card")
        .single_subtype(card()?)
        .reserved_fields(authority_names()))
}

/// The module: the card type, its link table, its permissions and its settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct CardsModule;

#[async_trait]
impl Module for CardsModule {
    fn name(&self) -> &'static str {
        CARDS_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[
            crate::system::SYSTEM,
            crate::text::TEXT_MODULE,
            crate::media::MEDIA_MODULE,
            crate::display::DISPLAY_MODULE,
        ]
    }

    fn migrations(&self) -> &'static [Migration] {
        MIGRATIONS
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }

    fn register(&self, registrar: &mut Registrar) {
        match entity_type() {
            Ok(definition) => {
                registrar.entity_type_def(definition);
            }
            Err(error) => tracing::error!(%error, "the card entity type is invalid"),
        }
        registrar.job::<SweepCards, _, _>(|_job, _context, app: AppContext| async move {
            sweep(&app)
                .await
                .map(drop)
                .map_err(corlith_jobs::JobError::retry)
        });
        if let Ok(hourly) = corlith_jobs::Every::interval(std::time::Duration::from_secs(3600)) {
            registrar.schedule(
                <SweepCards as corlith_jobs::Job>::TYPE,
                hourly,
                SweepCards::default(),
            );
        }
    }

    /// The card subtype with a biography, a portrait and links; every account may change its
    /// own card. Nothing is public until the site says so.
    async fn install(&self, ctx: &AppContext) -> Result<()> {
        if ctx.subtypes.get(&card()?, &card()?).await.is_err() {
            ctx.entity_access
                .create_subtype(&Actor::system(), default_subtype(ctx)?)
                .await?;
        }
        crate::governance::grant(
            ctx,
            &Actor::system(),
            corlith_auth::AUTHENTICATED_ROLE,
            CARDS_EDIT_OWN,
            false,
        )
        .await
    }
}

/// The card subtype a new site starts with.
fn default_subtype(ctx: &AppContext) -> Result<Subtype> {
    let name = |text: &str| Identifier::new(text);
    let mut subtype = Subtype::new(card()?, card()?, "Account card");
    subtype.description = "What an account says about itself.".to_owned();
    subtype.fields.push(
        FieldDefinition::new(name("biography")?, "Biography", name("formatted_text")?)
            .description("A few words about the person."),
    );
    if ctx.field_types.get("image").is_some() {
        subtype.fields.push(
            FieldDefinition::new(name("portrait")?, "Portrait", name("image")?)
                .description("A picture of the person."),
        );
    }
    subtype.fields.push(
        FieldDefinition::new(name("links")?, "Links", name("url")?)
            .cardinality(corlith_entity::Cardinality::Unlimited)
            .description("Addresses of the person's own pages elsewhere."),
    );
    Ok(subtype)
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            CARDS_MODULE,
            CARDS_ADMINISTER,
            msg!("kernel-cards-administer"),
        )
        .description(msg!("kernel-cards-administer-description"))
        .restricted(),
        Permission::new(CARDS_MODULE, CARDS_EDIT_OWN, msg!("kernel-cards-edit-own"))
            .description(msg!("kernel-cards-edit-own-description")),
        Permission::new(
            CARDS_MODULE,
            CARDS_PUBLISH_OWN,
            msg!("kernel-cards-publish-own"),
        )
        .description(msg!("kernel-cards-publish-own-description")),
    ]
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

/// Whose cards are public.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pages {
    /// Nobody's (the default).
    #[default]
    Hidden,
    /// Those of active accounts with content visitors who are not signed in may view.
    Authors,
    /// Those of active accounts that turned theirs on (the card's published state).
    Chosen,
}

/// Who may see a card field, widest last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// The account and holders of `user.administer` (the default).
    #[default]
    Own,
    /// Also holders of `user.view`.
    Administrators,
    /// Also everyone who may see the card publicly.
    Public,
}

/// `card.settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardSettings {
    #[serde(default)]
    pub pages: Pages,
    /// Name the authors of items on public pages by their public card.
    #[serde(default)]
    pub bylines: bool,
    /// Each field's audience (a field not named: `own`).
    #[serde(default)]
    pub fields: BTreeMap<String, Audience>,
}

impl CardSettings {
    /// The audience of `field`.
    pub fn audience(&self, field: &str) -> Audience {
        self.fields.get(field).copied().unwrap_or_default()
    }

    /// Problems of the settings alone.
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if self.bylines && self.pages == Pages::Hidden {
            errors.add("bylines", msg!("kernel-cards-bylines-need-pages"));
        }
        for name in self.fields.keys() {
            if Identifier::new(name).is_err() {
                errors.add(format!("fields.{name}"), msg!("kernel-cards-unknown-field"));
            }
        }
        errors
    }

    /// Problems against the card subtype (every field named must be one of its fields).
    pub fn problems_against(&self, subtype: &Subtype) -> ValidationErrors {
        let mut errors = self.problems();
        for name in self.fields.keys() {
            if subtype.field(name).is_none() {
                errors.add(format!("fields.{name}"), msg!("kernel-cards-unknown-field"));
            }
        }
        errors
    }
}

/// The configuration schema of [`SETTINGS_DOCUMENT`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsSchema;

impl ConfigSchema for SettingsSchema {
    fn prefix(&self) -> &str {
        SETTINGS_DOCUMENT
    }

    fn validate(&self, _name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        match serde_json::from_value::<CardSettings>(data.clone()) {
            Ok(settings) => settings.problems(),
            Err(error) => {
                let mut errors = ValidationErrors::new();
                errors.add(
                    "",
                    msg!("kernel-cards-not-settings", error = error.to_string()),
                );
                errors
            }
        }
    }

    /// Cards have one subtype, which cannot be renamed.
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// Names and choices only.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }
}

/// The card settings (the defaults without a document, or when it does not parse: logged),
/// cached until a change passes the authority gate.
pub async fn settings(ctx: &AppContext) -> Result<CardSettings> {
    let load = || async {
        Ok::<_, Error>(match ctx.config.get(SETTINGS_DOCUMENT).await? {
            None => CardSettings::default(),
            Some(data) => serde_json::from_value(data).unwrap_or_else(|error| {
                tracing::error!(%error, "the card settings are malformed; no card is public");
                CardSettings::default()
            }),
        })
    };
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json(SETTINGS_DOCUMENT, || async {
            Ok(Computed::value(load().await?, tags()?))
        })
        .await;
    match cached {
        Ok(Some(settings)) => Ok(settings),
        Ok(None) => load().await,
        Err(error) => {
            tracing::warn!(%error, "the cache failed; reading the card settings directly");
            load().await
        }
    }
}

/// The cache tags of what the card settings decide.
pub fn tags() -> Result<Vec<Tag>> {
    Ok(vec![
        Tag::config(SETTINGS_DOCUMENT)?,
        crate::pages::authority_tag()?,
    ])
}

/// Store `settings` as `actor` (`cards.administer`), checked against the card subtype,
/// audited [`SETTINGS_UPDATE`] with before and after.
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: CardSettings,
) -> Result<CardSettings> {
    let subtype = ctx.subtypes.get(&card()?, &card()?).await?;
    settings.problems_against(&subtype).into_result()?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, CARDS_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(SETTINGS_DOCUMENT).await?;
    config
        .set(
            SETTINGS_DOCUMENT,
            &serde_json::to_value(&settings).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({ "before": before, "after": settings }),
    )
    .await?;
    lock.release().await?;
    if let Ok(tag) = Tag::config(SETTINGS_DOCUMENT)
        && let Err(error) = ctx.cache.invalidate_tags(&[tag]).await
    {
        tracing::warn!(%error, "the cache invalidation after a card settings change failed; it stays pending");
    }
    Ok(settings)
}

// ---------------------------------------------------------------------------------------
// Finding cards
// ---------------------------------------------------------------------------------------

/// The card subtype.
pub async fn subtype(ctx: &AppContext) -> Result<Subtype> {
    ctx.subtypes.get(&card()?, &card()?).await
}

/// The id of `account`'s card, if it has one.
pub async fn card_id(ctx: &AppContext, account: Uuid) -> Result<Option<Uuid>> {
    Ok(card_id_on(&ctx.db, account).await?.map(|(id, _)| id))
}

/// `account`'s link on `db`: its card's id and the consent recorded with it.
async fn card_id_on(db: &corlith_db::Db, account: Uuid) -> Result<Option<(Uuid, Consent)>> {
    let row: Option<(Uuid, Option<String>)> = db
        .fetch_optional(
            &Query::select()
                .columns(["card_id", "consent"])
                .from(LINKS_TABLE)
                .and_where(Expr::col("account_id").eq(account))
                .to_owned(),
        )
        .await?;
    Ok(row.map(|(id, consent)| (id, Consent::stored(consent))))
}

/// The cards of `accounts` (those that have one), by account.
pub async fn card_ids(ctx: &AppContext, accounts: &[Uuid]) -> Result<BTreeMap<Uuid, Uuid>> {
    if accounts.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(Uuid, Uuid)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["account_id", "card_id"])
                .from(LINKS_TABLE)
                .and_where(Expr::col("account_id").is_in(accounts.iter().copied()))
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().collect())
}

/// `account`'s card as stored, if it has one.
pub async fn card_of(ctx: &AppContext, account: Uuid) -> Result<Option<Entity>> {
    Ok(card_with_consent(ctx, account).await?.map(|(card, _)| card))
}

/// `account`'s card as stored and what the account agreed to make public of it.
pub async fn card_with_consent(
    ctx: &AppContext,
    account: Uuid,
) -> Result<Option<(Entity, Consent)>> {
    match card_id(ctx, account).await? {
        None => Ok(None),
        Some(id) => stored(ctx, id).await,
    }
}

/// The card `id` as stored, with its account's consent (`None` for anything that is not a
/// card). **A card is an account's only through its link** (eighteenth review J1): a `card`
/// row no link names, or whose owner is not the linked account (a raw write moved it), is
/// nobody's.
async fn stored(ctx: &AppContext, id: Uuid) -> Result<Option<(Entity, Consent)>> {
    let link: Option<(Uuid, Option<String>)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["account_id", "consent"])
                .from(LINKS_TABLE)
                .and_where(Expr::col("card_id").eq(id))
                .to_owned(),
        )
        .await?;
    let Some((account, consent)) = link else {
        return Ok(None);
    };
    Ok(raw_card(ctx, id)
        .await?
        .filter(|entity| entity.owner_id == Some(account))
        .map(|entity| (entity, Consent::stored(consent))))
}

/// The `card` row `id` (a card or a translation of one), whoever it is of.
async fn raw_card(ctx: &AppContext, id: Uuid) -> Result<Option<Entity>> {
    match ctx.entities.get_raw(id).await {
        Ok(entity) => Ok((entity.entity_type.as_str() == CARD).then_some(entity)),
        Err(Error::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

// ---------------------------------------------------------------------------------------
// Consent
// ---------------------------------------------------------------------------------------

/// **What an account agreed to make public of its card** (eighteenth review J3): the pages
/// mode and each field's audience its own form showed when it last saved its card. Recorded
/// with the card's link by the account's own saves only; a card shows no more than it, so
/// nothing an account typed while the site kept it private is published when the settings
/// widen — the widened parts wait until the account saves its card again (its form says
/// so). A card saved before consent was recorded agreed to nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consent {
    #[serde(default)]
    pub pages: Pages,
    /// Each field's audience (a field not named: `own`).
    #[serde(default)]
    pub fields: BTreeMap<String, Audience>,
}

impl Consent {
    /// What `settings` offer for `subtype`'s fields: what the account's form shows.
    pub fn offered(settings: &CardSettings, subtype: &Subtype) -> Self {
        Self {
            pages: settings.pages,
            fields: subtype
                .fields
                .iter()
                .map(|field| {
                    (
                        field.name.to_string(),
                        settings.audience(field.name.as_str()),
                    )
                })
                .filter(|(_, audience)| *audience != Audience::Own)
                .collect(),
        }
    }

    /// The consent stored with a link (none when absent or unreadable: logged).
    fn stored(text: Option<String>) -> Self {
        text.and_then(|text| {
            serde_json::from_str(&text)
                .map_err(|error| tracing::error!(%error, "a card's consent is malformed; it agreed to nothing"))
                .ok()
        })
        .unwrap_or_default()
    }

    /// The audience the account agreed to for `field`.
    pub fn audience(&self, field: &str) -> Audience {
        self.fields.get(field).copied().unwrap_or_default()
    }

    /// What both allow: the narrower pages (`authors` is narrower than `chosen`: it needs
    /// published content too) and each field's narrower audience.
    pub fn narrowed(&self, other: &Self) -> Self {
        let pages = match (self.pages, other.pages) {
            (mine, theirs) if mine == theirs => mine,
            (Pages::Chosen, Pages::Authors) | (Pages::Authors, Pages::Chosen) => Pages::Authors,
            _ => Pages::Hidden,
        };
        let fields = self
            .fields
            .iter()
            .map(|(name, audience)| (name.clone(), (*audience).min(other.audience(name))))
            .filter(|(_, audience)| *audience != Audience::Own)
            .collect();
        Self { pages, fields }
    }

    /// Whether the account agreed to a public card under `pages`.
    pub fn covers(&self, pages: Pages) -> bool {
        pages != Pages::Hidden
            && self
                .narrowed(&Self {
                    pages,
                    fields: BTreeMap::new(),
                })
                .pages
                == pages
    }

    /// Whether `settings` show more of a card than this consent allows (the widened parts
    /// wait for the account).
    pub fn behind(&self, settings: &CardSettings, subtype: &Subtype) -> bool {
        let offered = Self::offered(settings, subtype);
        self.narrowed(&offered) != offered
    }

    /// The audience of `field` on a card with this consent under `settings`.
    pub fn shown_to(&self, settings: &CardSettings, field: &str) -> Audience {
        settings.audience(field).min(self.audience(field))
    }
}

// ---------------------------------------------------------------------------------------
// Who sees what
// ---------------------------------------------------------------------------------------

/// How far into a card a viewer reaches: the widest audience they belong to. The account
/// itself reaches its `own` fields only with `cards.edit_own` (a token scoped to something
/// else reaches what its other permissions give: eighteenth review J9).
pub fn reach_of(principal: &Principal, account: Uuid) -> Option<Audience> {
    let own = principal.user_id() == Some(account) && principal.can(CARDS_EDIT_OWN);
    if own || principal.can(crate::governance::USER_ADMINISTER) {
        Some(Audience::Own)
    } else if principal.can(USER_VIEW) {
        Some(Audience::Administrators)
    } else {
        None
    }
}

/// Whether `card` (of `account`, whose consent is `consent`) is public under `settings`.
pub async fn is_public(
    ctx: &AppContext,
    settings: &CardSettings,
    account: &User,
    card: &Entity,
    consent: &Consent,
) -> Result<bool> {
    would_be_public(ctx, settings, account, card.status, consent).await
}

/// Whether a card of `account` shown publicly by its account (`shown`) with `consent` is
/// public under `settings`: only an active account's, only while the site shows cards, only
/// when the account turned its card on and agreed to the site's pages mode, and in
/// `authors` only once it has published content.
async fn would_be_public(
    ctx: &AppContext,
    settings: &CardSettings,
    account: &User,
    shown: bool,
    consent: &Consent,
) -> Result<bool> {
    if account.status != UserStatus::Active || !shown || !consent.covers(settings.pages) {
        return Ok(false);
    }
    match settings.pages {
        Pages::Hidden => Ok(false),
        Pages::Chosen => Ok(true),
        Pages::Authors => has_public_content(ctx, account.id).await,
    }
}

/// Whether `account` owns an item a visitor who is not signed in may view (the published
/// content the public site shows; restricted in the database like every list).
async fn has_public_content(ctx: &AppContext, account: Uuid) -> Result<bool> {
    let anonymous = ctx.access.principal_for(None).await?;
    let query = EntityQuery::new(Identifier::new(crate::CONTENT)?)
        .restrict(Restriction::Owner(account))
        .status(true)
        .limit(1);
    Ok(ctx.entity_access.query(&anonymous, query).await?.total > 0)
}

/// A card as one viewer may see it.
#[derive(Debug, Clone)]
pub struct Seen {
    /// The card in the request's language (its translation's name and per-language values
    /// where it has one, under the card's identity), its fields cut down to what the viewer
    /// may see.
    pub card: Entity,
    /// The language of what is shown.
    pub language: String,
    pub account: Uuid,
    /// The viewer's audience.
    pub reach: Audience,
    /// Whether the card is public (its page answers visitors).
    pub public: bool,
}

/// Card `id` as `principal` may see it, or `None` (unknown, not a card, or not for them):
/// the fields of audiences the viewer reaches (as far as the account agreed), then field
/// access (`view_fields`), hide wins.
pub async fn seen(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<Option<Seen>> {
    let Some((card, consent)) = stored(ctx, id).await? else {
        return Ok(None);
    };
    seen_card(ctx, principal, card, &consent).await
}

/// Whether `principal` may see, now, the file that `field` of `holder` (a card, or a card's
/// translation) shows: exactly when they may see that field of that card ([`seen`], the same
/// decision). A translation's own file is shown where its values are: while the field is
/// per-language and the language enabled (its writers see it on the form in any case).
pub async fn shows_file(
    ctx: &AppContext,
    principal: &Principal,
    holder: Uuid,
    field: &str,
    file: Uuid,
) -> Result<bool> {
    let Some(raw) = raw_card(ctx, holder).await? else {
        return Ok(false);
    };
    let Some((card, consent)) = stored(ctx, raw.translation_of.unwrap_or(raw.id)).await? else {
        return Ok(false);
    };
    let Some(reached) = Box::pin(reached(ctx, principal, &card, &consent)).await? else {
        return Ok(false);
    };
    // Nor through a part the design of the field keeps back.
    if !reached.fields.contains(field)
        || !crate::design::render::shows_file(&ctx.entities, &reached.subtype, &raw, field, file)
            .await?
    {
        return Ok(false);
    }
    // Nor of a card a plugin closed: the picture's own address is behind no gate.
    if reached.reach == Audience::Public
        && !crate::plugin_visitors::gate::admits_card(ctx, principal, card.id).await?
    {
        return Ok(false);
    }
    if !raw.is_translation() {
        return Ok(true);
    }
    let per_language = reached
        .subtype
        .field(field)
        .is_some_and(|field| field.per_language);
    let enabled = ctx
        .languages
        .settings()
        .await?
        .language(&raw.language)
        .is_some_and(|language| language.enabled);
    Ok(per_language && (enabled || reached.reach == Audience::Own))
}

/// How far a viewer reaches into one card, and the fields that shows them: **the one decision
/// about who sees what of a card** (in every language, and for the files it shows).
struct Reached {
    account: Uuid,
    reach: Audience,
    public: bool,
    subtype: Subtype,
    /// The fields the viewer may see: of audiences they reach, as far as the account agreed,
    /// and not hidden from them by field access.
    fields: BTreeSet<String>,
}

async fn reached(
    ctx: &AppContext,
    principal: &Principal,
    card: &Entity,
    consent: &Consent,
) -> Result<Option<Reached>> {
    let Some(account) = card.owner_id else {
        return Ok(None);
    };
    let user = match ctx.users.get(account).await {
        Ok(user) => user,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let settings = settings(ctx).await?;
    let public = is_public(ctx, &settings, &user, card, consent).await?;
    let reach = match reach_of(principal, account) {
        // The account itself only while it is active (a blocked one has no session anyway).
        Some(Audience::Own) if principal.user_id() == Some(account) => {
            (user.status == UserStatus::Active).then_some(Audience::Own)
        }
        Some(reach) => Some(reach),
        None if public => Some(Audience::Public),
        None => None,
    };
    let Some(reach) = reach else {
        return Ok(None);
    };
    let subtype = subtype(ctx).await?;
    // Field access, audiences and consent are decided on the card itself, whichever language
    // is shown: a translation is never more visible than its card.
    let fields = ctx
        .display
        .visible_fields(principal, card, &subtype)
        .await?
        .into_iter()
        .filter(|name| consent.shown_to(&settings, name) >= reach)
        .collect();
    Ok(Some(Reached {
        account,
        reach,
        public,
        subtype,
        fields,
    }))
}

async fn seen_card(
    ctx: &AppContext,
    principal: &Principal,
    card: Entity,
    consent: &Consent,
) -> Result<Option<Seen>> {
    let Some(reached) = Box::pin(reached(ctx, principal, &card, consent)).await? else {
        return Ok(None);
    };
    let (mut shown, language) = version_in(ctx, &card, &reached.subtype, None).await?;
    shown.fields.retain(|name, _| reached.fields.contains(name));
    let (subtype, item) = (&reached.subtype, card.item_id());
    crate::design::render::withhold(&ctx.entities, subtype, item, &mut shown.fields).await?;
    Ok(Some(Seen {
        card: shown,
        language,
        account: reached.account,
        reach: reached.reach,
        public: reached.public,
    }))
}

// ---------------------------------------------------------------------------------------
// Languages
// ---------------------------------------------------------------------------------------

/// The language `card` is written in (the site language for one written before languages).
pub fn card_language(card: &Entity, settings: &LanguageSettings) -> String {
    crate::language::translation::original_language(card, settings)
}

/// `card`'s translations, as stored (read by this module only).
pub async fn translations(ctx: &AppContext, card: &Entity) -> Result<Vec<Entity>> {
    if card.is_translation() {
        return Ok(Vec::new());
    }
    Ok(ctx
        .entities
        .storage()
        .query(
            &EntityQuery::new(self::card()?)
                .translations_of([card.id])
                .limit(corlith_entity::MAX_LIMIT),
        )
        .await?
        .items)
}

/// `card`'s translation into `code`, as stored.
pub async fn translation_in(ctx: &AppContext, card: &Entity, code: &str) -> Result<Option<Entity>> {
    Ok(translations(ctx, card)
        .await?
        .into_iter()
        .find(|translation| translation.language == code))
}

/// `card` as shown in language `code` (the current request's when `None`): its translation
/// in the first of the language's chain it has one in (enabled languages only), completed with
/// the card's shared values under the card's identity and published state, else the card
/// itself; and the language of what is shown. The walk stops at the card's own language, as
/// content's does (`translation::shown`; twenty-first review M7): a fallback after it never
/// wins over the card as written. No access decision: [`seen`] makes it, on the card, before.
async fn version_in(
    ctx: &AppContext,
    card: &Entity,
    subtype: &Subtype,
    code: Option<&str>,
) -> Result<(Entity, String)> {
    let (code, settings) = match code {
        Some(code) => (code.to_owned(), ctx.languages.settings().await?),
        None => crate::language::translation::now(ctx).await?,
    };
    let own = card_language(card, &settings);
    if settings.languages.len() < 2 || code == own {
        return Ok((card.clone(), own));
    }
    let versions = translations(ctx, card).await?;
    for step in settings.chain(&code) {
        if step == own {
            break;
        }
        if !settings
            .language(&step)
            .is_some_and(|language| language.enabled)
        {
            continue;
        }
        if let Some(translation) = versions.iter().find(|version| version.language == step) {
            let mut shown = crate::language::translation::complete(translation, card, subtype);
            shown.status = card.status;
            shown.owner_id = card.owner_id;
            return Ok((shown, step));
        }
    }
    Ok((card.clone(), own))
}

/// The languages `account`'s card may be translated into: the site's other languages.
pub async fn translation_languages(ctx: &AppContext, card: Option<&Entity>) -> Result<Vec<String>> {
    let settings = ctx.languages.settings().await?;
    let own = card.map_or_else(
        || settings.default.clone(),
        |card| card_language(card, &settings),
    );
    Ok(settings
        .languages
        .iter()
        .filter(|language| language.code != own)
        .map(|language| language.code.clone())
        .collect())
}

/// The address of card `id`'s page.
pub fn page_path(id: Uuid) -> String {
    format!("{PAGE_PREFIX}/{}", id.hyphenated())
}

/// How public pages name the author of an item: a public card's display name and page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Byline {
    pub card: Uuid,
    pub name: String,
    pub url: String,
}

/// The bylines of `accounts` for public pages: only while the site shows bylines, only for
/// active accounts with a public card. Anything else is named by nothing.
pub async fn bylines(ctx: &AppContext, accounts: &[Uuid]) -> Result<BTreeMap<Uuid, Byline>> {
    let settings = settings(ctx).await?;
    if !settings.bylines || settings.pages == Pages::Hidden {
        return Ok(BTreeMap::new());
    }
    let links = card_ids(ctx, accounts).await?;
    let mut out = BTreeMap::new();
    let mut card_subtype = None;
    for (account, card_id) in links {
        let Some((card, consent)) = stored(ctx, card_id).await? else {
            continue;
        };
        let public = match ctx.users.get(account).await {
            Ok(user) => is_public(ctx, &settings, &user, &card, &consent).await?,
            Err(Error::NotFound(_)) => false,
            Err(error) => return Err(error),
        };
        if public {
            // The name in the page's language (a translation's, where the card has one); the
            // card subtype is read once for the whole list (twenty-first review M3).
            let subtype = match card_subtype.take() {
                Some(subtype) => subtype,
                None => subtype(ctx).await?,
            };
            let (shown, _) = version_in(ctx, &card, &subtype, None).await?;
            card_subtype = Some(subtype);
            out.insert(
                account,
                Byline {
                    card: card.id,
                    name: shown.title,
                    url: page_path(card.id),
                },
            );
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Changing cards
// ---------------------------------------------------------------------------------------

/// Own-card saves an account may make at once, then one every [`SAVE_INTERVAL_MS`] (per
/// process; eighteenth review J4).
pub const SAVE_BURST: f64 = 10.0;
pub const SAVE_INTERVAL_MS: f64 = 6.0 * 60.0 * 1000.0;
/// Revisions kept of each card (the current one included): cards have no history page, and
/// the few kept say who changed a card lately (eighteenth review J4).
pub const KEPT_REVISIONS: usize = 5;
/// How old a card row no link names must be before the sweep deletes it (a first save writes
/// its row and its link in one transaction; the grace covers rows written before it did).
pub const ORPHAN_GRACE_MINUTES: i64 = 10;

/// The module's per-process state.
#[derive(Debug)]
pub struct CardService {
    db: corlith_db::Db,
    hooks: Arc<corlith_core::HookBus>,
    subtypes: corlith_entity::SubtypeStore,
    /// Own-card saves per account.
    saves: crate::text::PreviewLimiter,
    /// What each card write names, recorded in its transaction.
    uses: crate::file_uses::EntityUses,
    /// The content records of each card write (its trims, its deletions), in its transaction.
    records: crate::revisions::ContentRecords,
}

impl CardService {
    /// The service writing cards on `db`, with the entity `hooks` and `subtypes`, recording
    /// what each card write names with `uses`.
    pub(crate) fn new(
        db: corlith_db::Db,
        hooks: Arc<corlith_core::HookBus>,
        subtypes: corlith_entity::SubtypeStore,
        uses: crate::file_uses::EntityUses,
        records: crate::revisions::ContentRecords,
    ) -> Self {
        Self {
            db,
            hooks,
            subtypes,
            saves: crate::text::PreviewLimiter::new(SAVE_BURST, SAVE_INTERVAL_MS),
            uses,
            records,
        }
    }

    /// **The one entity service that writes cards** (the generic one refuses them, nineteenth
    /// review K3). `public`: the write moves the shared change counter every cached public
    /// page is keyed by, as its transaction's last write — only when the card is public
    /// before or after it (eighteenth review J4). `step`: what the save records of the card
    /// beside the entity (its link, its consent, its trimmed revisions), in the same
    /// transaction, before the counter moves (nineteenth review K4, K5).
    fn entities(&self, public: bool, step: Option<Arc<SaveStep>>) -> corlith_entity::EntityService {
        let mut storage =
            corlith_entity::DbEntityStorage::recorded(self.db.clone(), Arc::new(self.uses.clone()))
                .with_before_commit(Arc::new(self.records.clone()));
        if public {
            storage = storage.with_commit_marker(crate::plugins::decision_epoch_bump());
        }
        if let Some(step) = step {
            storage = storage.with_before_commit(step);
        }
        corlith_entity::EntityService::with_storage(
            Arc::new(storage),
            Arc::clone(&self.hooks),
            self.subtypes.clone(),
        )
        .owning_closed_types()
    }
}

/// What a card save records beside the card, in the card's own transaction.
#[derive(Debug)]
struct SaveStep {
    account: Uuid,
    /// The consent to record (JSON), when it changes; always on a first save.
    consent: Option<String>,
    /// A first save: link the card to the account (refused unless the account is active).
    link: bool,
    /// Tells who carries the record of a trim into the audit log.
    wake: crate::paths::FollowUpWake,
}

#[async_trait]
impl corlith_entity::BeforeCommit for SaveStep {
    async fn run(
        &self,
        tx: &mut corlith_db::Tx,
        written: &[corlith_entity::Written],
    ) -> Result<()> {
        // The row's own save (a card has no pending version).
        let Some(card) = written.iter().rev().find(|written| !written.pending) else {
            return Ok(());
        };
        if self.link {
            link(tx, self.account, card.entity_id, self.consent.as_deref()).await?;
        } else if let Some(consent) = &self.consent {
            tx.execute(
                &Query::update()
                    .table(LINKS_TABLE)
                    .value("consent", consent.clone())
                    .and_where(Expr::col("account_id").eq(self.account))
                    .to_owned(),
            )
            .await?;
        }
        if prune_revisions(tx, card).await? {
            self.wake.wake_after(tx);
        }
        Ok(())
    }
}

/// Refuse a public file in a file field of `edited` that the field does not hold already in
/// `stored`: whoever has a public file's address sees it whatever the card says (sixty-fifth
/// review BF1). One stored before is kept (the form asks for it to be uploaded again).
async fn check_files(
    ctx: &AppContext,
    subtype: &Subtype,
    edited: &serde_json::Map<String, Value>,
    stored: Option<&Entity>,
) -> Result<()> {
    let types = ctx.subtypes.field_types();
    let mut errors = ValidationErrors::new();
    for (name, value) in edited {
        let of = |value: Option<&Value>| {
            let one = value
                .map(|value| (name.clone(), value.clone()))
                .into_iter()
                .collect();
            crate::media::field_files(subtype, &one, types)
        };
        let held = of(stored.and_then(|stored| stored.fields.get(name)));
        let mut new = of(Some(value));
        new.retain(|file| !held.contains(file));
        if new.is_empty() {
            continue;
        }
        let files = ctx.media.files().find(&new).await?;
        if files
            .iter()
            .any(|file| file.visibility == corlith_media::Visibility::Public)
        {
            errors.add(format!("fields.{name}"), msg!("kernel-cards-file-public"));
        }
    }
    errors.into_result()
}

/// Who saves a card.
enum Writer {
    /// The account itself, with the terms its form showed (`None`: the consent recorded
    /// stays as it is).
    Own(Option<Consent>),
    /// Someone else, as a people change.
    Other,
}

/// Save `account`'s card as `principal` (`actor` is the same caller for the gate): its own
/// with `cards.edit_own` (rate-limited), someone else's as a people change (see the module
/// documentation). `revision` is the card's revision the form was made from (`None` for a
/// first save); `agreed` the terms the account's own form showed it ([`Consent::offered`]
/// when it was made), ignored for someone else's card.
pub async fn save(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    account: Uuid,
    revision: Option<Uuid>,
    edit: EntityEdit,
    agreed: Option<Consent>,
) -> Result<Entity> {
    let user = ctx.users.get(account).await?;
    if user.status != UserStatus::Active {
        return Err(Error::invalid("title", msg!("kernel-cards-not-active")));
    }
    if principal.user_id() == Some(account) {
        principal.require(CARDS_EDIT_OWN)?;
        if !ctx.cards.saves.admit(account, ctx.clock.monotonic()) {
            return Err(Error::invalid("title", msg!("kernel-cards-throttled")));
        }
        return recorded(
            principal,
            actor,
            write(ctx, principal, &user, revision, edit, Writer::Own(agreed)),
        )
        .await;
    }
    let intent = json!({
        "fields": edit.fields.keys().collect::<Vec<_>>(),
        "published": edit.published,
    });
    crate::governance::run_account_action(
        ctx,
        actor,
        CARD_CHANGE,
        account,
        intent,
        || {
            recorded(
                principal,
                actor,
                write(ctx, principal, &user, revision, edit, Writer::Other),
            )
        },
        |card: &Entity| {
            json!({ "card": card.id, "revision": card.revision_id, "published": card.status })
        },
    )
    .await
}

/// `save`, a card write by `principal` as `actor`: its revisions attributed to `actor`, and the
/// revisions its trim destroys recorded as `actor`'s, in its own transaction
/// ([`crate::revisions`]).
async fn recorded<T>(
    principal: &Principal,
    actor: &Actor,
    save: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    crate::governance::authoring(actor, principal, crate::revisions::recording(actor, save)).await
}

/// The write itself, after the decision: create the card on its first save, else edit it.
/// Fields the principal may not see (field access) keep their stored values; the principal
/// is the author of the values (formats, files).
///
/// **Only the account turns its card on** (eighteenth review J2): someone else may turn it
/// off, and renaming a card that is on turns it off (its account turns it on again under
/// the new name). The change counter every cached public page is keyed by moves only when
/// the card is public before or after the save; otherwise only the card's own cache entries
/// are dropped (J4).
async fn write(
    ctx: &AppContext,
    principal: &Principal,
    account: &User,
    revision: Option<Uuid>,
    mut edit: EntityEdit,
    writer: Writer,
) -> Result<Entity> {
    let subtype = subtype(ctx).await?;
    let settings = settings(ctx).await?;
    edit.fields
        .retain(|name, _| subtype.field(name.as_str()).is_some());
    let current = card_with_consent(ctx, account.id).await?;
    let before = current
        .as_ref()
        .map(|(_, consent)| consent.clone())
        .unwrap_or_default();
    let on = current.as_ref().is_some_and(|(card, _)| card.status);
    let consent = match writer {
        Writer::Own(agreed) => {
            if edit.published && !on && !principal.can(CARDS_PUBLISH_OWN) {
                return Err(Error::invalid(
                    "published",
                    msg!("kernel-cards-publish-needed"),
                ));
            }
            match agreed {
                Some(agreed) => Consent::offered(&settings, &subtype).narrowed(&agreed),
                None => before.clone(),
            }
        }
        Writer::Other => {
            let renamed = current
                .as_ref()
                .is_some_and(|(card, _)| card.title != edit.title);
            if !on || renamed {
                edit.published = false;
            }
            before.clone()
        }
    };
    // A name stored before names were checked does not keep a card from being turned off.
    let stored = current.as_ref().map(|(card, _)| card);
    if edit.published || stored.is_none_or(|card| card.title != edit.title) {
        check_name(&edit.title)?;
    }
    check_files(ctx, &subtype, &edit.fields, stored).await?;
    let was_public = match &current {
        Some((card, consent)) => is_public(ctx, &settings, account, card, consent).await?,
        None => false,
    };
    let will_be_public = would_be_public(ctx, &settings, account, edit.published, &consent).await?;
    let recorded = serde_json::to_string(&consent).map_err(Error::internal)?;
    let step = SaveStep {
        account: account.id,
        consent: (current.is_none() || consent != before).then_some(recorded),
        link: current.is_none(),
        wake: ctx.paths.follow_ups().clone(),
    };
    let entities = ctx
        .cards
        .entities(was_public || will_be_public, Some(Arc::new(step)));
    let saved = match current {
        Some((stored, _)) => {
            let revision = revision.ok_or_else(|| {
                Error::invalid("revision_id", msg!("kernel-cards-revision-needed"))
            })?;
            let hidden = ctx
                .entity_access
                .hidden_fields(principal, &stored, &subtype)
                .await?;
            crate::text::as_author(
                principal,
                entities.edit(
                    stored.id,
                    revision,
                    crate::revisions::meta(principal, "Updated"),
                    move |data| {
                        crate::access::merge_edit(data, edit, &hidden);
                        Ok(())
                    },
                ),
            )
            .await?
        }
        None => {
            let mut unsaved = crate::display::unsaved_item(&subtype, principal);
            unsaved.owner_id = Some(account.id);
            let hidden = ctx
                .entity_access
                .hidden_fields(principal, &unsaved, &subtype)
                .await?;
            let mut fields = edit.fields;
            fields.retain(|name, _| !hidden.contains(name));
            let data = EntityData {
                title: edit.title,
                status: edit.published,
                owner_id: Some(account.id),
                language: ctx.languages.settings().await?.default,
                fields,
            };
            let created = crate::text::as_author(
                principal,
                entities.create(
                    NewEntity::new(card()?, card()?, data),
                    crate::revisions::meta(principal, "Created"),
                ),
            )
            .await;
            match created {
                Ok(created) => created,
                // Another save made the account's card first (decided by the link itself, not
                // by the name a backend gives the violated key): nothing of this one stays.
                Err(error) if !matches!(error, Error::Validation(_)) => {
                    if card_id(ctx, account.id).await?.is_some() {
                        return Err(Error::conflict(
                            corlith_core::Text::from(msg!("kernel-cards-made-meanwhile")).current(),
                        ));
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            }
        }
    };
    forget(ctx, saved.id).await;
    Ok(saved)
}

/// Save `account`'s card in language `code` — its translation's display name and per-language
/// values — as `principal` (`actor` is the same caller for the gate), under the rules of
/// [`save`]: its own with `cards.edit_own` (rate-limited with its card saves), someone else's
/// as a people change (audited [`CARD_CHANGE`] with the language), who may not rename it.
/// `revision` is the translation's revision the form was made from (`None` when it is added).
/// The card must have been saved first; `code` is another language of the site.
pub async fn save_translation(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    account: Uuid,
    code: &str,
    revision: Option<Uuid>,
    edit: EntityEdit,
) -> Result<Entity> {
    let user = ctx.users.get(account).await?;
    if user.status != UserStatus::Active {
        return Err(Error::invalid("title", msg!("kernel-cards-not-active")));
    }
    let (card, consent) = card_with_consent(ctx, account)
        .await?
        .ok_or_else(|| Error::invalid("language", msg!("kernel-cards-translation-needs-card")))?;
    let settings = ctx.languages.settings().await?;
    if settings.language(code).is_none() || code == card_language(&card, &settings) {
        return Err(Error::invalid(
            "language",
            msg!("kernel-cards-translation-language"),
        ));
    }
    let target = Translated {
        card,
        consent,
        code: code.to_owned(),
    };
    if principal.user_id() == Some(account) {
        principal.require(CARDS_EDIT_OWN)?;
        if !ctx.cards.saves.admit(account, ctx.clock.monotonic()) {
            return Err(Error::invalid("title", msg!("kernel-cards-throttled")));
        }
        return recorded(
            principal,
            actor,
            write_translation(ctx, principal, &user, &target, revision, edit, true),
        )
        .await;
    }
    let intent = json!({
        "language": code,
        "fields": edit.fields.keys().collect::<Vec<_>>(),
    });
    crate::governance::run_account_action(
        ctx,
        actor,
        CARD_CHANGE,
        account,
        intent,
        || {
            recorded(
                principal,
                actor,
                write_translation(ctx, principal, &user, &target, revision, edit, false),
            )
        },
        |saved: &Entity| {
            json!({ "card": target.card.id, "translation": saved.id, "language": saved.language })
        },
    )
    .await
}

/// A card and the language of the translation being written.
struct Translated {
    card: Entity,
    consent: Consent,
    code: String,
}

/// The write of a translation, after the decision (see [`save_translation`]). Shared fields
/// are refused (they are the card's in every language); fields the principal may not see keep
/// their stored values; the principal is the author of the values.
async fn write_translation(
    ctx: &AppContext,
    principal: &Principal,
    account: &User,
    target: &Translated,
    revision: Option<Uuid>,
    mut edit: EntityEdit,
    own: bool,
) -> Result<Entity> {
    let subtype = subtype(ctx).await?;
    let settings = settings(ctx).await?;
    // A second line, for the message's sake: the entity layer refuses a shared field in any
    // translation, too.
    let mut errors = ValidationErrors::new();
    for name in edit.fields.keys() {
        if subtype.field(name).is_some_and(|field| !field.per_language) {
            errors.add(format!("fields.{name}"), msg!("kernel-cards-field-shared"));
        }
    }
    errors.into_result()?;
    edit.fields
        .retain(|name, _| subtype.field(name.as_str()).is_some());
    // A translation has no published state of its own: the card's decides (a second line: what
    // is shown takes the card's, `version_in`).
    edit.published = false;
    let existing = translation_in(ctx, &target.card, &target.code).await?;
    let name = existing
        .as_ref()
        .map_or(&target.card.title, |translation| &translation.title);
    if !own && edit.title != *name {
        return Err(Error::invalid(
            "title",
            msg!("kernel-cards-translation-name-own"),
        ));
    }
    // Shown with the card, so checked whatever the translation was named before.
    check_name(&edit.title)?;
    check_files(ctx, &subtype, &edit.fields, existing.as_ref()).await?;
    let public = is_public(ctx, &settings, account, &target.card, &target.consent).await?;
    let step = SaveStep {
        account: account.id,
        consent: None,
        link: false,
        wake: ctx.paths.follow_ups().clone(),
    };
    let entities = ctx.cards.entities(public, Some(Arc::new(step)));
    let saved = match existing {
        Some(stored) => {
            let revision = revision.ok_or_else(|| {
                Error::invalid("revision_id", msg!("kernel-cards-revision-needed"))
            })?;
            let hidden = ctx
                .entity_access
                .hidden_fields(principal, &stored, &subtype)
                .await?;
            crate::text::as_author(
                principal,
                entities.edit(
                    stored.id,
                    revision,
                    crate::revisions::meta(principal, "Updated"),
                    move |data| {
                        crate::access::merge_edit(data, edit, &hidden);
                        Ok(())
                    },
                ),
            )
            .await?
        }
        None => {
            let mut unsaved = crate::display::unsaved_item(&subtype, principal);
            unsaved.owner_id = Some(account.id);
            unsaved.translation_of = Some(target.card.id);
            unsaved.language.clone_from(&target.code);
            let hidden = ctx
                .entity_access
                .hidden_fields(principal, &unsaved, &subtype)
                .await?;
            let mut fields = edit.fields;
            fields.retain(|name, _| !hidden.contains(name));
            let data = EntityData {
                title: edit.title,
                status: false,
                owner_id: Some(account.id),
                language: target.code.clone(),
                fields,
            };
            crate::text::as_author(
                principal,
                entities.create(
                    NewEntity::new(card()?, card()?, data).translating(target.card.id),
                    crate::revisions::meta(principal, format!("Translated into {}", target.code)),
                ),
            )
            .await?
        }
    };
    forget(ctx, target.card.id).await;
    Ok(saved)
}

/// Delete `account`'s card translation into `code` as `principal` (its own with
/// `cards.edit_own`; someone else's as a people change through the gate, audited
/// [`CARD_CHANGE`]). The card and its other translations stay.
pub async fn delete_translation(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    account: Uuid,
    code: &str,
) -> Result<()> {
    let user = ctx.users.get(account).await?;
    let (card, consent) = card_with_consent(ctx, account)
        .await?
        .ok_or_else(|| Error::not_found("card translation"))?;
    let translation = translation_in(ctx, &card, code)
        .await?
        .ok_or_else(|| Error::not_found("card translation"))?;
    let remove = || async {
        let settings = settings(ctx).await?;
        let public = is_public(ctx, &settings, &user, &card, &consent).await?;
        // Its revisions go with it: recorded as made by `actor` (forty-second review AI2).
        crate::revisions::recording(
            actor,
            ctx.cards.entities(public, None).delete(translation.id),
        )
        .await?;
        forget(ctx, card.id).await;
        Ok::<_, Error>(translation.id)
    };
    if principal.user_id() == Some(account) {
        principal.require(CARDS_EDIT_OWN)?;
        remove().await?;
        return Ok(());
    }
    crate::governance::run_account_action(
        ctx,
        actor,
        CARD_CHANGE,
        account,
        json!({ "language": code, "delete": true }),
        remove,
        |deleted: &Uuid| json!({ "card": card.id, "translation": deleted, "deleted": true }),
    )
    .await
    .map(drop)
}

/// Link `card` to `account` with `consent`, in the card's transaction, holding the account's
/// row (eighteenth review J7): an account deleted or blocked meanwhile gets no card (its
/// deletion waits for this commit and then removes the link with it), and a second first save
/// finds the link and loses. The card and its link commit together, or neither does.
async fn link(
    tx: &mut corlith_db::Tx,
    account: Uuid,
    card: Uuid,
    consent: Option<&str>,
) -> Result<()> {
    let active: Option<(String,)> = tx
        .fetch_optional(
            &Query::select()
                .column("status")
                .from("users")
                .and_where(Expr::col("id").eq(account))
                .lock_shared()
                .to_owned(),
        )
        .await?;
    if active.map(|(status,)| status).as_deref() != Some(UserStatus::Active.as_str()) {
        return Err(Error::invalid("title", msg!("kernel-cards-not-active")));
    }
    tx.execute(
        &Query::insert()
            .into_table(LINKS_TABLE)
            .columns(["account_id", "card_id", "created_at", "consent"])
            .values([
                account.into(),
                card.into(),
                Timestamp::now().into(),
                consent.unwrap_or_default().to_owned().into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// Keep only the newest [`KEPT_REVISIONS`] revisions of `card`, in its save's transaction
/// (nineteenth review K5): **never the revision the card shows** (`card.revision_id`), and the
/// others by their place in the card's chain (forty-third review AJ14: never by an id an
/// instance's clock made, nor by a stored clock time; revisions written before places existed
/// are the oldest, by id). Whether any went, which was then recorded.
async fn prune_revisions(tx: &mut corlith_db::Tx, card: &corlith_entity::Written) -> Result<bool> {
    let others: Vec<(Uuid,)> = tx
        .fetch_all(
            &Query::select()
                .column("id")
                .from("entity_revisions")
                .and_where(Expr::col("entity_id").eq(card.entity_id))
                .and_where(Expr::col("id").ne(card.revision_id))
                .order_by_expr(
                    Expr::col("seq").is_null(),
                    corlith_db::sea_query::Order::Asc,
                )
                .order_by("seq", corlith_db::sea_query::Order::Desc)
                .order_by("id", corlith_db::sea_query::Order::Desc)
                .to_owned(),
        )
        .await?;
    let old: Vec<Uuid> = others
        .into_iter()
        .skip(KEPT_REVISIONS.saturating_sub(1))
        .map(|(revision,)| revision)
        .collect();
    let trims = !old.is_empty();
    if trims {
        crate::revisions::destroying(tx, card.entity_id, &old, crate::revisions::Cause::Trimmed)
            .await?;
        tx.execute(
            &Query::delete()
                .from_table("entity_revisions")
                .and_where(Expr::col("entity_id").eq(card.entity_id))
                .and_where(Expr::col("id").ne(card.revision_id))
                .and_where(Expr::col("id").is_in(old))
                .to_owned(),
        )
        .await?;
    }
    Ok(trims)
}

/// Inside the gate's transaction that deletes `account` (`db` is its handle): remove the
/// account's link, so its card is nobody's from the same commit (eighteenth review J7).
/// Returns the card's id, for [`account_deleted`] to delete after the commit.
pub(crate) async fn unlink(db: &corlith_db::Db, account: Uuid) -> Result<Option<Uuid>> {
    let card = card_id_on(db, account).await?.map(|(id, _)| id);
    db.execute(
        &Query::delete()
            .from_table(LINKS_TABLE)
            .and_where(Expr::col("account_id").eq(account))
            .to_owned(),
    )
    .await?;
    Ok(card)
}

/// An account was deleted (its link went with it, [`unlink`]): delete its card, whose files
/// are released as any item's are. A failure is logged; the card is nobody's already and the
/// sweep ([`sweep`]) deletes it.
pub async fn account_deleted(ctx: &AppContext, card: Option<Uuid>) {
    let Some(card) = card else { return };
    match delete_card(ctx, card).await {
        Ok(()) | Err(Error::NotFound(_)) => {}
        Err(error) => {
            tracing::warn!(%error, %card, "the card of a deleted account could not be deleted; the sweep will");
        }
    }
    forget(ctx, card).await;
}

/// Delete every card row no link names (older than [`ORPHAN_GRACE_MINUTES`]): the cards of
/// deleted accounts whose deletion failed. Hourly, and returns how
/// many it deleted.
pub async fn sweep(ctx: &AppContext) -> Result<u64> {
    let cutoff = Timestamp::from_datetime(
        chrono::Utc::now() - chrono::TimeDelta::minutes(ORPHAN_GRACE_MINUTES),
    )?;
    let orphans: Vec<(Uuid,)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("id")
                .from("entities")
                .and_where(Expr::col("entity_type").eq(CARD))
                // A translation is its card's: it goes with it.
                .and_where(Expr::col("translation_of").is_null())
                .and_where(Expr::col("created_at").lt(cutoff))
                .and_where(
                    Expr::col("id").not_in_subquery(
                        Query::select()
                            .column("card_id")
                            .from(LINKS_TABLE)
                            .to_owned(),
                    ),
                )
                .to_owned(),
        )
        .await?;
    let mut deleted = 0;
    for (id,) in orphans {
        match delete_card(ctx, id).await {
            Ok(()) => deleted += 1,
            Err(Error::NotFound(_)) => {}
            Err(error) => tracing::warn!(%error, card = %id, "an orphan card could not be deleted"),
        }
    }
    Ok(deleted)
}

/// Delete card `id` as the system, recording what its deletion destroyed
/// ([`crate::revisions`]).
async fn delete_card(ctx: &AppContext, id: Uuid) -> Result<()> {
    let entities = ctx.cards.entities(true, None);
    let system = crate::governance::Actor::system();
    crate::revisions::recording(&system, entities.delete(id)).await
}

/// Sweep orphan cards (hourly; [`sweep`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SweepCards {}

impl corlith_jobs::Job for SweepCards {
    const TYPE: &'static str = "cards.sweep";
}

/// An account was blocked (or left active): its card's cached forms are dropped. The gate
/// already moved the change counter every cached page is keyed by; this covers any cache
/// keyed by the card alone.
pub async fn account_status_changed(ctx: &AppContext, account: Uuid) {
    if let Ok(Some(card)) = card_id(ctx, account).await {
        forget(ctx, card).await;
    }
}

async fn forget(ctx: &AppContext, id: Uuid) {
    let Ok(card_type) = card() else { return };
    if let Err(error) = ctx
        .cache
        .invalidate_tags(&[Tag::entity(&card_type, id)])
        .await
    {
        tracing::warn!(%error, card = %id, "the cache invalidation of a card failed; it stays pending");
    }
}
