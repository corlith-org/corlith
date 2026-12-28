import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice, Time } from "../../../components/display";
import { ScheduleFields } from "../../../components/ScheduleFields";
import { CheckboxField, Field } from "../../../components/Field";
import type { DesignLink } from "../../../components/DesignedField";
import { FieldInput } from "../../../components/FieldInput";
import { Select, TextInput } from "../../../components/inputs";
import { ContentPathFields } from "../../../components/ContentPathFields";
import { KeyField } from "../../../components/KeyField";
import { PluginPanels } from "../../../components/PluginParts";
import { PageHeader } from "../../../components/PageHeader";
import { latestMoves, LiveMoves, liveRevisionId, StageHistory, StageMoveFields, StageSummary } from "../../../components/ReviewStages";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { useAutosave } from "../../../hooks/useAutosave";
import { extrasPayload, initialExtras, type ContentExtras } from "../../../lib/content-extras";
import { grouped, initialValues, submitValue } from "../../../lib/fields";
import { humanize } from "../../../lib/format";
import { postJson } from "../../../lib/stream";
import { DraftLine } from "../../../lib/drafts";
import { contentUrl, newContentUrl, previewUrl, translationsUrl, workingCopyUrl, type EditSubject } from "../../../lib/routes";
import type { ContentFormProps, ContentPayload, OfferedComponent } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

interface ContentFormData {
  title: string;
  published: boolean;
  fields: Record<string, JsonValue>;
  revision_id?: string;
  /** The item's first stable key ("" for none). */
  key: string;
  extras: ContentExtras;
  keep_outdated: boolean;
  /** Review stages: the move to make with the save ("" for none) and its note. */
  move: string;
  note: string;
}

export default function ContentForm({
  subtype,
  entity,
  entry_form,
  terms,
  text_formats,
  media,
  upload,
  path,
  meta,
  menus,
  menu_link,
  working_copy = null,
  draft_saved_at = null,
  composition = {},
  schedule = null,
  may_share: mayShare = false,
  translation = null,
  stages = null,
  panels = [],
  item_key: itemKey = null,
}: ContentFormProps) {
  const t = useT();
  // Adding a translation: the form starts from the original's values but is a new item, so
  // there is no working copy, preview or schedule until it is saved.
  const adding = translation?.mode === "add";
  const form = useAppForm<ContentFormData>({
    title: entity?.title ?? "",
    published: entity?.published ?? false,
    fields: initialValues(subtype, entity),
    key: "",
    extras: initialExtras({ path, meta, menus, menu_link }),
    keep_outdated: false,
    move: "",
    note: "",
    ...(entity && !adding ? { revision_id: entity.revision_id } : {}),
  });
  const offered = entry_form.components;
  /** `design`: the field to go on designing once a new item is saved. */
  const payload = ({ extras, keep_outdated, move, note, key, ...data }: ContentFormData, design?: string): ContentPayload => {
    // Only the fields the entry form offers are sent: the others keep their stored values.
    const fields: Record<string, JsonValue> = {};
    for (const component of offered) {
      const definition = subtype.fields.find((field) => field.name === component.field);
      if (definition !== undefined) {
        fields[definition.name] = submitValue(definition, Object.hasOwn(data.fields, definition.name) ? (data.fields[definition.name] ?? null) : null);
      }
    }
    return {
      ...data,
      fields,
      entry_form: entry_form.name,
      ...(key.trim() === "" ? {} : { key: key.trim() }),
      ...(translation?.mode === "edit" && keep_outdated ? { keep_outdated } : {}),
      ...(stages !== null && move !== "" ? { move, note } : {}),
      ...(design === undefined ? {} : { design }),
      ...extrasPayload(extras, menu_link, data.title),
    };
  };
  const [line] = useState(() => new DraftLine(draft_saved_at));
  // The draft this window has seen is done with once the item is saved; another window's is not.
  const whole = (data: ContentFormData, design?: string) => ({ ...payload(data, design), ...(adding ? {} : { saved_at: line.seen }) });
  form.transform((data) => whole(data));
  const conflict = form.error("revision_id");
  const subject: EditSubject = entity ? { entityType: entity.entity_type, id: entity.id } : { entityType: subtype.entity_type, subtype: subtype.name };
  // A stored working copy waits for the user's decision before autosave may replace it.
  const [pendingCopy, setPendingCopy] = useState(working_copy);
  const draftPayload = (): ContentPayload => {
    const fields: Record<string, JsonValue> = {};
    for (const component of offered) {
      const definition = subtype.fields.find((field) => field.name === component.field);
      if (definition !== undefined) {
        fields[definition.name] = submitValue(definition, Object.hasOwn(form.data.fields, definition.name) ? (form.data.fields[definition.name] ?? null) : null);
      }
    }
    return {
      title: form.data.title,
      published: form.data.published,
      fields,
      entry_form: entry_form.name,
      ...(form.data.revision_id === undefined ? {} : { revision_id: form.data.revision_id }),
    };
  };
  const autosave = useAutosave(workingCopyUrl(subject), draftPayload(), line, !adding && pendingCopy === null && !form.processing);
  const restore = () => {
    if (pendingCopy === null) {
      return;
    }
    form.update((data) => ({
      ...data,
      title: pendingCopy.draft.title,
      published: pendingCopy.draft.published,
      fields: { ...data.fields, ...pendingCopy.draft.fields },
    }));
    setPendingCopy(null);
  };
  const discard = () => {
    setPendingCopy(null);
    void line.post((sent) => postJson(workingCopyUrl(subject, true), sent), {}, { again: false }).catch(() => undefined);
  };
  const [designFailed, setDesignFailed] = useState(false);
  /** To the designer, with what was typed here in the working copy both share. */
  const openDesigner = (field: string) => {
    if (entity === null) {
      form.transform((data) => whole(data, field));
      line.afterwards(() => {
        form.submit("post", newContentUrl(subtype.entity_type, subtype.name));
      });
      return;
    }
    const href = `${contentUrl(entity.entity_type, entity.id, "design")}?${new URLSearchParams({ field }).toString()}`;
    // A form nothing was typed in leaves no working copy behind.
    void (form.isDirty ? autosave.flush() : Promise.resolve(true)).then((saved) => {
      setDesignFailed(!saved);
      if (saved) {
        router.visit(href);
      }
    });
  };
  const designLink: DesignLink = { state: adding ? "new" : entity === null ? "create" : pendingCopy === null ? "ready" : "asked", failed: designFailed, open: openDesigner };
  // A panel proposes text; for formatted text the format stays the person's.
  const take = (name: string, value: JsonValue) => {
    if (name === "title") {
      if (typeof value === "string") {
        form.set("title", value);
      }
      return;
    }
    const definition = subtype.fields.find((field) => field.name === name);
    if (definition === undefined || !offered.some((component) => component.field === name)) {
      return;
    }
    form.update((data) => {
      const held = data.fields[name];
      const format =
        typeof held === "object" && held !== null && !Array.isArray(held) && typeof held.format === "string"
          ? held.format
          : (text_formats.find((choice) => choice.permitted)?.name ?? "");
      const taken = definition.field_type === "formatted_text" && typeof value === "string" ? { value, format } : value;
      return { ...data, fields: { ...data.fields, [name]: taken } };
    });
  };
  const openPreview = () => {
    void autosave.flush().then((saved) => {
      if (saved) {
        window.open(previewUrl(subject), "_blank", "noopener");
      }
    });
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    line.afterwards(() => {
      if (translation) {
        form.submit(adding ? "post" : "put", translation.action);
      } else if (entity) {
        form.submit("put", contentUrl(entity.entity_type, entity.id));
      } else {
        form.submit("post", newContentUrl(subtype.entity_type, subtype.name));
      }
    });
  };
  const sectionLabel = (name: string) => entry_form.sections.find((section) => section.name === name)?.label ?? humanize(name);
  const input = (component: OfferedComponent) => {
    const definition = subtype.fields.find((field) => field.name === component.field);
    if (definition === undefined) {
      return null;
    }
    return (
      <FieldInput
        key={definition.name}
        field={definition}
        offered={component}
        terms={Object.hasOwn(terms, definition.name) ? terms[definition.name] : undefined}
        composition={Object.hasOwn(composition, definition.name) ? composition[definition.name] : undefined}
        design={designLink}
        value={form.data.fields[definition.name] ?? null}
        errors={form.errors}
        textFormats={text_formats}
        media={media}
        upload={upload}
        onChange={(value) => {
          form.update((data) => ({ ...data, fields: { ...data.fields, [definition.name]: value } }));
        }}
      />
    );
  };
  const here = adding
    ? `${translation.overview}/${translation.language.code}/new`
    : entity
      ? contentUrl(entity.entity_type, entity.id, "edit")
      : newContentUrl(subtype.entity_type, subtype.name);
  const share = mayShare && entity && <Link href={contentUrl(entity.entity_type, entity.id, "share-links")}>{t("admin-content-share")}</Link>;
  const heading = translation
    ? adding
      ? t("admin-content-translate-heading", { title: translation.original.title, language: translation.language.name })
      : t("admin-content-edit-translation-heading", { title: translation.original.title, language: translation.language.name })
    : entity
      ? t("admin-content-edit-heading", { title: entity.title })
      : t("admin-content-create-heading", { type: subtype.label });
  return (
    <>
      <PageHeader
        title={heading}
        description={subtype.description || undefined}
        actions={
          translation ? (
            <>
              <Link href={translation.overview}>{t("common-translations")}</Link>
              {!adding && entity && <Link href={contentUrl(entity.entity_type, entity.id, "revisions")}>{t("common-revisions")}</Link>}
              {share}
            </>
          ) : (
            entity && (
              <>
                <Link href={contentUrl(entity.entity_type, entity.id)}>{t("common-view")}</Link>
                <Link href={contentUrl(entity.entity_type, entity.id, "revisions")}>{t("common-revisions")}</Link>
                <Link href={translationsUrl(entity.entity_type, entity.id)}>{t("common-translations")}</Link>
                {share}
              </>
            )
          )
        }
      />
      {translation && (
        <Notice level="info" title={t("admin-content-translating-title", { language: translation.language.name })}>
          <p>{t("admin-content-translating-body")}</p>
        </Notice>
      )}
      {translation?.outdated && (
        <Notice level="warning" title={t("admin-content-outdated-title")}>
          <p>{t("admin-content-outdated-body")}</p>
        </Notice>
      )}
      {entry_form.choices.length > 1 && (
        <Field id="entry-form" label={t("admin-content-entry-form")} description={t("admin-content-entry-form-description")}>
          {(control) => (
            <Select
              {...control}
              value={entry_form.name}
              options={entry_form.choices.map(({ name }) => ({ value: name, label: humanize(name) }))}
              onValueChange={(name) => {
                router.get(here, { form: name });
              }}
            />
          )}
        </Field>
      )}
      {pendingCopy !== null && (
        <Notice level={pendingCopy.conflict ? "warning" : "info"} title={t("admin-content-unsaved-title")}>
          <p>
            {t("admin-content-copy-before")} <Time value={pendingCopy.updated_at} /> {t("admin-content-copy-after")}
          </p>
          {pendingCopy.conflict && <p>{t("admin-content-copy-conflict")}</p>}
          <div className="form__actions">
            <Button variant="primary" onClick={restore}>
              {pendingCopy.conflict ? t("admin-content-restore-over") : t("admin-content-restore")}
            </Button>
            <Button onClick={discard}>{t("admin-content-discard")}</Button>
          </div>
        </Notice>
      )}
      {autosave.conflict && (
        <Notice level="warning" title={t("admin-content-changed-title")}>
          <p>{t("admin-content-changed-body")}</p>
        </Notice>
      )}
      {conflict.length > 0 && (
        <Notice level="error" title={t("admin-content-stale-title")}>
          {conflict.map((message) => (
            <p key={message}>{message}</p>
          ))}
          <p>{t("admin-content-stale-body")}</p>
          <Button
            onClick={() => {
              router.reload();
            }}
          >
            {t("admin-content-reload")}
          </Button>
        </Notice>
      )}
      {stages !== null && <StageSummary stages={stages} creating={entity === null || adding} />}
      <form className="form" onSubmit={onSubmit} {...(translation ? { lang: translation.language.code, dir: translation.language.dir } : {})}>
        <Field id="title" label={t("common-title")} errors={form.error("title")} required>
          {(control) => (
            <TextInput
              {...control}
              value={form.data.title}
              onValueChange={(title) => {
                form.set("title", title);
              }}
            />
          )}
        </Field>
        {grouped(offered).map((entry) =>
          entry.section === null ? (
            input(entry.component)
          ) : (
            <fieldset key={`section-${entry.section}`} className="fieldset form-section">
              <legend className="field__label">{sectionLabel(entry.section)}</legend>
              {entry.components.map(input)}
            </fieldset>
          ),
        )}
        <ContentPathFields
          extras={form.data.extras}
          pattern={path?.pattern ?? ""}
          menus={menus ?? null}
          menuLink={menu_link}
          errors={form.error}
          onChange={(extras) => {
            form.set("extras", extras);
          }}
        />
        {itemKey !== null && (
          <KeyField
            state={itemKey}
            value={form.data.key}
            errors={form.error("key")}
            onChange={(key) => {
              form.set("key", key);
            }}
          />
        )}
        {translation?.mode === "edit" && translation.outdated && (
          <CheckboxField
            id="keep_outdated"
            label={t("admin-content-keep-outdated")}
            checked={form.data.keep_outdated}
            onCheckedChange={(keep) => {
              form.set("keep_outdated", keep);
            }}
          />
        )}
        {stages === null ? (
          <CheckboxField
            id="published"
            label={t("common-published")}
            errors={form.error("published")}
            checked={form.data.published}
            onCheckedChange={(published) => {
              form.set("published", published);
            }}
          />
        ) : (
          <StageMoveFields
            moves={latestMoves(stages)}
            move={form.data.move}
            note={form.data.note}
            errors={(key) => (key === "move" ? [...form.error("move"), ...form.error("published")] : form.error(key))}
            onMoveChange={(move) => {
              form.set("move", move);
            }}
            onNoteChange={(note) => {
              form.set("note", note);
            }}
          />
        )}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("common-save")}
          </Button>
          {!adding && (
            <Button onClick={openPreview} disabled={pendingCopy !== null}>
              {t("common-preview")}
            </Button>
          )}
          <Link href={contentUrl(subtype.entity_type)}>{t("common-cancel")}</Link>
          <span className="form__status" role="status" aria-live="polite">
            {autosave.status === "saving" && t("admin-content-draft-saving")}
            {autosave.status === "saved" && autosave.savedAt !== null && (
              <>
                {t("admin-content-draft-saved")} <Time value={autosave.savedAt} />
              </>
            )}
            {autosave.status === "failed" && autosave.problem}
          </span>
        </div>
      </form>
      <PluginPanels
        panels={adding ? [] : panels}
        draft={{
          entity_type: subtype.entity_type,
          subtype: subtype.name,
          ...(entity ? { id: entity.id } : {}),
          title: form.data.title,
          fields: draftPayload().fields as Record<string, JsonValue>,
        }}
        onTake={take}
      />
      {entity && !adding && stages !== null && (
        <>
          <LiveMoves stages={stages} entityType={entity.entity_type} id={entity.id} revisionId={liveRevisionId(stages, entity.revision_id)} />
          <StageHistory history={stages.history} />
        </>
      )}
      {entity && !adding && schedule !== null && <ScheduleFields entityType={entity.entity_type} id={entity.id} schedule={schedule} />}
    </>
  );
}
