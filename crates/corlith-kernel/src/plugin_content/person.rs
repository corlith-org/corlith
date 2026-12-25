//! `as_visitor`: a package's call made by the person whose request it answers.
//!
//! The way of the content web API ([`crate::items`]) with nothing added: the item they may view,
//! then change; the fields the entry form offers them; formats, files and references as their
//! own save; the moves of a stage set they may make. Writing needs `admin.access` too, as the
//! web API and the content form do.

use corlith_auth::Principal;
use corlith_core::{Error, Identifier};
use corlith_entity::{Entity, Subtype};
use corlith_media::Visibility;
use corlith_plugin::content::{ItemRef, ItemSave, Translation};
use corlith_plugin::services::{MediaItem, NewMedia, ServiceError};
use corlith_plugin::{Acting, ServiceResult};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{dates, item_id, json, no_item, stored, written_fields};
use crate::access::{EntityEdit, Operation, Target};
use crate::context::AppContext;
use crate::governance::{Actor, Source, author_of, authoring};
use crate::language::translation;
use crate::stages::StageSet;
use crate::stages::items::MoveRequest;

/// The person of one call, through one package. Made for each call and dropped with it.
pub(crate) struct Person<'a> {
    ctx: &'a AppContext,
    plugin: &'a Identifier,
    pub principal: Principal,
    /// `content:visible`: only what is published, however much more this person may see.
    pub published: bool,
    /// Records only: it confers nothing.
    actor: Actor,
}

/// Not found for everything that tells the caller nothing more than "no".
fn hidden(error: Error) -> ServiceError {
    crate::items::hidden(error).into()
}

impl<'a> Person<'a> {
    /// The person `acting` names, as the site knows them now. What the broker decided is held
    /// here again: it is the request's own account, and a change follows from a request that
    /// may change something.
    pub async fn of(
        ctx: &'a AppContext,
        plugin: &'a Identifier,
        acting: &Acting,
        change: bool,
    ) -> ServiceResult<Self> {
        let nobody = || ServiceError::denied("nobody is signed in");
        let (account, scope) = match acting {
            Acting::Person { account, scope } => (account, scope),
            Acting::Visitor { account } if !change => {
                // Blocked or deleted since: an anonymous visitor.
                let account = account.as_deref().and_then(item_id);
                let principal = ctx.access.principal_for(account).await?;
                return Ok(Self {
                    ctx,
                    plugin,
                    actor: author_of(&principal).via(Source::Plugin),
                    principal,
                    published: true,
                });
            }
            Acting::Visitor { .. } | Acting::Package => return Err(nobody()),
        };
        if scope.account.as_ref() != Some(account) || (change && !scope.changes) {
            return Err(nobody());
        }
        let id = item_id(account).ok_or_else(nobody)?;
        // Blocked or deleted since: no account.
        let principal = ctx.access.principal_for(Some(id)).await?;
        if principal.user_id() != Some(id) {
            return Err(nobody());
        }
        let actor = author_of(&principal).via(Source::Plugin);
        Ok(Self {
            ctx,
            plugin,
            principal,
            published: false,
            actor,
        })
    }

    /// Whether `raw` is among what this call may show at all, before anyone's rights: with
    /// `content:visible` what is published, a translation only beside a published original. One in
    /// a language that is switched off is being prepared: for those who may see drafts of it.
    async fn offers(&self, raw: &Entity) -> ServiceResult<bool> {
        if raw.is_translation() {
            let languages = self.ctx.languages.settings().await?;
            let language = languages.language(&raw.language);
            let access = &self.ctx.entity_access;
            if !language.is_some_and(|language| language.enabled)
                && (self.published || !access.may_view_unpublished(&self.principal, raw).await?)
            {
                return Ok(false);
            }
        }
        if !self.published {
            return Ok(true);
        }
        if !raw.status {
            return Ok(false);
        }
        let Some(original) = raw.translation_of else {
            return Ok(true);
        };
        match self.ctx.entities.get_raw(original).await {
            Ok(original) => Ok(original.status),
            Err(Error::NotFound(_)) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether this call may show `raw`: the restricted query and the access hooks both
    /// decide, as on the item's own page.
    pub async fn sees(&self, raw: &Entity) -> ServiceResult<bool> {
        let access = &self.ctx.entity_access;
        Ok(self.offers(raw).await?
            && access
                .allows(&self.principal, Operation::View, &Target::entity(raw))
                .await?)
    }

    /// [`sees`](Self::sees) for the item `item` names, and with `latest` its latest version too.
    /// No such item: `false`, as for one that is hidden.
    pub async fn sees_named(&self, item: &ItemRef, latest: bool) -> ServiceResult<bool> {
        let Ok(entity_type) = Identifier::new(item.entity_type.as_str()) else {
            return Ok(false);
        };
        if corlith_core::is_closed_entity_type(entity_type.as_str()) {
            return Ok(false);
        }
        let Some(raw) = stored(self.ctx, &entity_type, &item.id).await? else {
            return Ok(false);
        };
        let access = &self.ctx.entity_access;
        Ok(self.sees(&raw).await?
            && (!latest || access.may_view_unpublished(&self.principal, &raw).await?))
    }

    /// Run `work`, a save by this person, so that its revision names the package beside them.
    async fn writing<F: Future>(&self, work: F) -> F::Output {
        let named = crate::revisions::through(self.plugin, work);
        Box::pin(authoring(&self.actor, &self.principal, named)).await
    }

    fn may_write(&self) -> ServiceResult<()> {
        self.principal.require(crate::items::ADMIN_ACCESS)?;
        Ok(())
    }

    async fn subtype_of(&self, entity: &Entity) -> ServiceResult<Subtype> {
        let subtypes = &self.ctx.subtypes;
        Ok(subtypes.get(&entity.entity_type, &entity.subtype).await?)
    }

    /// `entity` (after the `load` hooks) as this person may see it: their fields, no trace of a
    /// pending version they may not see, and an owner only where the site names one to them.
    pub async fn shown(&self, entity: &Entity, raw: &Entity) -> ServiceResult<Value> {
        let (ctx, principal) = (self.ctx, &self.principal);
        let subtype = self.subtype_of(raw).await?;
        let mut shown = ctx
            .display
            .restrict(principal, entity, raw, &subtype)
            .await?;
        let access = &ctx.entity_access;
        if self.published
            || !access
                .allows(principal, Operation::Update, &Target::entity(raw))
                .await?
        {
            crate::composition::viewable_embeds(ctx, principal, &subtype, &mut shown.fields)
                .await?;
        }
        if shown.pending.is_some()
            && (self.published || !access.may_view_unpublished(principal, raw).await?)
        {
            shown.pending = None;
        }
        if shown.owner_id != principal.user_id() && !crate::items::may_list_users(principal) {
            shown.owner_id = None;
        }
        Ok(json(shown)?)
    }

    /// Item `id`, shown, if this person may view it.
    async fn view(&self, id: Uuid) -> ServiceResult<Value> {
        let (entity, raw) = self.loaded(id).await?;
        self.shown(&entity, &raw).await
    }

    /// [`view`](Self::view), if what was loaded is still among what this call may show.
    async fn view_offered(&self, id: Uuid) -> ServiceResult<Value> {
        let (entity, raw) = self.loaded(id).await?;
        if !(self.offers(&entity).await? && self.offers(&raw).await?) {
            return Err(no_item());
        }
        self.shown(&entity, &raw).await
    }

    async fn loaded(&self, id: Uuid) -> ServiceResult<(Entity, Entity)> {
        let access = &self.ctx.entity_access;
        let entity = access
            .load(&self.principal, id, Operation::View)
            .await
            .map_err(hidden)?;
        let raw = self.ctx.entities.get_raw(id).await?;
        Ok((entity, raw))
    }

    pub async fn get(&self, entity_type: &Identifier, id: &str) -> ServiceResult<Option<Value>> {
        let Some(raw) = stored(self.ctx, entity_type, id).await? else {
            return Ok(None);
        };
        if !self.offers(&raw).await? {
            return Ok(None);
        }
        match self.view_offered(raw.id).await {
            Ok(shown) => Ok(Some(shown)),
            Err(error) if error.code == corlith_plugin::codes::NOT_FOUND => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Item `id` (no translation) as stored, which this person may view, then `operation`.
    pub async fn item(
        &self,
        entity_type: &Identifier,
        id: &str,
        operation: Operation,
    ) -> ServiceResult<Entity> {
        let raw = stored(self.ctx, entity_type, id)
            .await?
            .filter(|raw| !raw.is_translation())
            .ok_or_else(no_item)?;
        let access = &self.ctx.entity_access;
        access
            .viewable(&self.principal, raw.id)
            .await
            .map_err(hidden)?;
        if operation == Operation::View {
            return Ok(raw);
        }
        Ok(access.load(&self.principal, raw.id, operation).await?)
    }

    /// The format of a text for field `name`: the one named, else the stored value's, else the
    /// first this person may use. The save checks that they may use it.
    async fn formats(
        &self,
        base: Option<&Entity>,
        texts: &super::Texts,
    ) -> ServiceResult<impl Fn(&str, Option<&str>) -> ServiceResult<String> + use<>> {
        let usable: Vec<String> = if texts.is_empty() {
            Vec::new()
        } else {
            let choices = self.ctx.text.choices(&self.principal).await?;
            let mut usable: Vec<String> = choices
                .into_iter()
                .filter(|choice| choice.permitted)
                .map(|choice| choice.name)
                .collect();
            usable.sort_by_key(|name| name != super::DEFAULT_FORMAT);
            usable
        };
        let held: std::collections::BTreeMap<String, String> = texts
            .keys()
            .filter_map(|name| {
                let value = base?.fields.get(name)?;
                let value = value
                    .as_array()
                    .map_or(Some(value), |values| values.first())?;
                Some((name.clone(), value.get("format")?.as_str()?.to_owned()))
            })
            .collect();
        Ok(move |name: &str, asked: Option<&str>| {
            if let Some(asked) = asked {
                return Ok(asked.to_owned());
            }
            held.get(name)
                .filter(|format| usable.contains(format))
                .or_else(|| usable.first())
                .cloned()
                .ok_or_else(|| ServiceError::denied("this person may use no text format"))
        })
    }

    /// The move of `set` that leads from `from` to `stage`, which this person holds; `None`
    /// when the version is there already. The stage set decides again when it is made.
    fn move_to(
        &self,
        set: &StageSet,
        from: &Identifier,
        stage: &str,
    ) -> ServiceResult<Option<MoveRequest>> {
        if from.as_str() == stage {
            return Ok(None);
        }
        if set.stage(stage).is_none() {
            return Err(ServiceError::invalid(format!("`{stage}` is no stage here")));
        }
        let holds = |name: &Identifier| {
            let permission = crate::stages::move_permission(set.name.as_str(), name.as_str());
            self.principal.can(&permission)
        };
        let found = set.moves.iter().find(|mv| {
            mv.to.as_str() == stage
                && mv.from.contains(from)
                && !mv.note_required
                && holds(&mv.name)
        });
        found
            .map(|mv| Some(MoveRequest::new(mv.name.as_str(), "")))
            .ok_or_else(|| ServiceError::denied(format!("they may not move it to `{stage}`")))
    }

    pub async fn save(&self, entity_type: &Identifier, item: ItemSave) -> ServiceResult<Value> {
        self.may_write()?;
        let planned = dates::Planned::of(self.ctx, &item).await?;
        if planned.any() {
            // The core lets nobody else choose an item's dates.
            self.principal
                .require(crate::editorial::PUBLISHING_SCHEDULE)?;
        }
        let saved = match item.id.clone() {
            None => self.create(entity_type, item).await?,
            Some(id) => self.change(entity_type, &id, item).await?,
        };
        if let Some(created) = planned.created {
            dates::set_created(self.ctx, &saved, created).await?;
        }
        for (action, at) in planned.schedules() {
            let raw = self.ctx.entities.get_raw(saved.id).await?;
            crate::editorial::schedule::set(
                self.ctx,
                &self.principal,
                &self.actor,
                entity_type,
                saved.id,
                action,
                Some(at),
                Some(raw.latest_revision_id()),
            )
            .await?;
        }
        self.saved(saved.id).await
    }

    /// What was saved, as they may see it; its id alone if they may not view what they made.
    async fn saved(&self, id: Uuid) -> ServiceResult<Value> {
        match self.view(id).await {
            Err(error) if error.code == corlith_plugin::codes::NOT_FOUND => {
                Ok(serde_json::json!({ "id": id }))
            }
            other => other,
        }
    }

    async fn create(&self, entity_type: &Identifier, item: ItemSave) -> ServiceResult<Entity> {
        let (ctx, principal) = (self.ctx, &self.principal);
        let name = item.subtype.as_deref().unwrap_or_default();
        let subtype =
            crate::items::visible_type(ctx, principal, entity_type.as_str(), name).await?;
        let target = Target::new_entity(&subtype.entity_type, &subtype.name);
        ctx.entity_access
            .authorize(principal, Operation::Create, &target)
            .await?;
        if let Some(language) = &item.language
            && *language != ctx.languages.settings().await?.default
        {
            return Err(ServiceError::invalid(
                "a new item is written in the site's language; others are translations",
            ));
        }
        let texts = super::texts_of(item.texts, item.text_lists);
        let format = self.formats(None, &texts).await?;
        let given = written_fields(&subtype, item.fields, texts, item.compositions, format)?;
        let fields = self.offered(&subtype, None, given, &Map::new()).await?;
        let request = match (
            &item.stage,
            ctx.entity_access
                .staged_type(entity_type, &subtype.name)
                .await?,
        ) {
            (None, _) => None,
            (Some(stage), Some(set)) => self.move_to(&set, &set.start, stage)?,
            (Some(_), None) => return Err(no_stages()),
        };
        let edit = EntityEdit {
            title: item.title.unwrap_or_default(),
            published: item.status.unwrap_or(false),
            fields,
        };
        let create = ctx.entity_access.create_logged(
            principal,
            subtype.entity_type.clone(),
            subtype.name.clone(),
            edit,
            request.as_ref(),
            "Created",
        );
        Ok(self.writing(create).await?)
    }

    /// `given` over `base`, held to what the entry form offers this person for `stored`.
    async fn offered(
        &self,
        subtype: &Subtype,
        stored: Option<&Entity>,
        given: Map<String, Value>,
        base: &Map<String, Value>,
    ) -> ServiceResult<Map<String, Value>> {
        corlith_api::input::known_fields(subtype, &given)?;
        crate::items::capped(&given)?;
        let named: Vec<String> = given.keys().cloned().collect();
        let merged = corlith_api::input::merge(base, given);
        let (ctx, principal) = (self.ctx, &self.principal);
        Ok(
            crate::items::offered_fields(ctx, principal, subtype, stored, named.iter(), merged)
                .await?,
        )
    }

    /// The version of `raw` a change is made to, and the stage set of its type.
    async fn latest(&self, raw: &Entity) -> ServiceResult<(Entity, Option<StageSet>)> {
        let access = &self.ctx.entity_access;
        let set = access.stage_set_of(raw).await?;
        let base = match set {
            Some(_) => access.load_latest(&self.principal, raw.id).await?.1,
            None => raw.clone(),
        };
        Ok((base, set))
    }

    async fn change(
        &self,
        entity_type: &Identifier,
        id: &str,
        item: ItemSave,
    ) -> ServiceResult<Entity> {
        let raw = self.item(entity_type, id, Operation::Update).await?;
        let (base, set) = self.latest(&raw).await?;
        if let Some(revision) = &item.revision
            && item_id(revision) != Some(base.revision_id)
        {
            return Err(crate::items::stale_revision().into());
        }
        if item
            .language
            .is_some_and(|language| language != raw.language)
        {
            return Err(ServiceError::invalid("an item keeps its language"));
        }
        if set.is_some() && item.status.is_some_and(|status| status != raw.status) {
            return Err(Error::invalid("status", crate::stages::needs_a_move()).into());
        }
        let content = item.title.is_some()
            || item.status.is_some()
            || !(item.fields.is_empty()
                && item.texts.is_empty()
                && item.text_lists.is_empty()
                && item.compositions.is_empty());
        let request = match (&item.stage, &set) {
            (None, _) => None,
            (Some(stage), Some(set)) => {
                let from = match &raw.pending {
                    Some(pending) => set.pending_stage(&pending.stage),
                    None => set.effective(raw.stage.as_deref(), raw.status),
                };
                let from = from.ok_or_else(|| ServiceError::unavailable("no such stage"))?;
                self.move_to(set, &from.name, stage)?
            }
            (Some(_), None) => return Err(no_stages()),
        };
        if !content && request.is_none() {
            return Ok(raw);
        }
        let subtype = self.subtype_of(&raw).await?;
        let texts = super::texts_of(item.texts, item.text_lists);
        let format = self.formats(Some(&base), &texts).await?;
        let given = written_fields(&subtype, item.fields, texts, item.compositions, format)?;
        let fields = self
            .offered(&subtype, Some(&base), given, &base.fields)
            .await?;
        let edit = EntityEdit {
            title: item.title.unwrap_or_else(|| base.title.clone()),
            published: item.status.unwrap_or(raw.status),
            fields,
        };
        let update = self.ctx.entity_access.update_moving_logged(
            &self.principal,
            raw.id,
            base.revision_id,
            edit,
            request.as_ref(),
            "Updated",
        );
        Ok(self.writing(update).await?)
    }

    /// Every item it removes, cascaded ones included, is one this person may delete and of a
    /// type the package may write ([`crate::access::through_plugin`]).
    pub async fn delete(&self, entity_type: &Identifier, id: &str) -> ServiceResult<()> {
        self.may_write()?;
        let raw = self.item(entity_type, id, Operation::Delete).await?;
        let mut context = crate::access::query_context(&self.principal, entity_type);
        crate::access::through_plugin(&mut context, self.plugin);
        let delete = self.ctx.entities.delete_with_context(raw.id, context);
        crate::revisions::recording(&self.actor, delete)
            .await
            .map_err(crate::items::masked_deletion)?;
        Ok(())
    }

    pub async fn translate(
        &self,
        entity_type: &Identifier,
        id: &str,
        translation: Translation,
    ) -> ServiceResult<Value> {
        self.may_write()?;
        let (ctx, principal) = (self.ctx, &self.principal);
        let original = self.item(entity_type, id, Operation::View).await?;
        let code = known_language(ctx, &translation.language).await?;
        ctx.entity_access
            .authorize_versions(principal, &original, &code, Operation::Update)
            .await?;
        let subtype = self.subtype_of(&original).await?;
        let existing =
            translation::visible_translation_in(ctx, principal, &original, &code).await?;
        let texts = super::texts_of(translation.texts, translation.text_lists);
        let format = self.formats(existing.as_ref(), &texts).await?;
        let given = written_fields(
            &subtype,
            translation.fields,
            texts,
            std::collections::BTreeMap::new(),
            format,
        )?;
        let saved = match existing {
            None => {
                let unsaved = Entity {
                    translation_of: Some(original.id),
                    language: code.clone(),
                    fields: Map::new(),
                    status: false,
                    stage: None,
                    pending: None,
                    ..original.clone()
                };
                let fields = self
                    .offered(&subtype, Some(&unsaved), given, &Map::new())
                    .await?;
                let edit = EntityEdit {
                    title: translation.title,
                    published: translation.publish,
                    fields,
                };
                let add = translation::add(ctx, principal, original.id, &code, None, edit);
                self.writing(add).await?
            }
            Some(raw) => {
                let target = Target::entity(&raw);
                ctx.entity_access
                    .authorize(principal, Operation::Update, &target)
                    .await?;
                let (base, set) = self.latest(&raw).await?;
                if raw.status && !translation.publish && set.is_none() {
                    return Err(published_already());
                }
                let fields = self
                    .offered(&subtype, Some(&base), given, &base.fields)
                    .await?;
                let edit = EntityEdit {
                    title: translation.title,
                    published: translation.publish,
                    fields,
                };
                let save = translation::save(ctx, principal, raw.id, base.revision_id, edit, false);
                self.writing(save).await?
            }
        };
        self.saved(saved.id).await
    }

    pub async fn save_media(&self, file: NewMedia, bytes: Vec<u8>) -> ServiceResult<MediaItem> {
        let upload = crate::media::NewUpload {
            filename: file.name,
            declared_type: None,
            visibility: if file.private {
                Visibility::Private
            } else {
                Visibility::Public
            },
        };
        let (ctx, principal) = (self.ctx, &self.principal);
        let stored = ctx
            .media
            .upload(ctx, principal, &self.actor, None, upload, bytes.as_slice())
            .await?;
        crate::plugin_media::describe(ctx, self.plugin, &stored, file.alt).await
    }
}

pub(super) fn no_stages() -> ServiceError {
    ServiceError::invalid("the content type has no review stages")
}

/// A draft cannot take the place of a translation everyone reads.
pub(super) fn published_already() -> ServiceError {
    ServiceError::conflict("the translation is published; a draft would replace it")
}

/// `code` as the site writes it, if it is one of its languages.
pub(super) async fn known_language(ctx: &AppContext, code: &str) -> ServiceResult<String> {
    let unknown = || ServiceError::invalid("not a language of the site");
    let code = crate::language::code::parse(code).map_err(|_| unknown())?;
    let settings = ctx.languages.settings().await?;
    settings
        .language(&code)
        .map(|language| language.code.clone())
        .ok_or_else(unknown)
}
