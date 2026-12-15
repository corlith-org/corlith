import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice, Time } from "../../../components/display";
import { ScheduleFields } from "../../../components/ScheduleFields";
import { CheckboxField, Field } from "../../../components/Field";
import { FieldInput } from "../../../components/FieldInput";
import { Select, TextInput } from "../../../components/inputs";
import { ContentPathFields } from "../../../components/ContentPathFields";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useAutosave } from "../../../hooks/useAutosave";
import { extrasPayload, initialExtras, type ContentExtras } from "../../../lib/content-extras";
import { initialValues, submitValue } from "../../../lib/fields";
import { humanize } from "../../../lib/format";
import { postJson } from "../../../lib/stream";
import { contentUrl, newContentUrl, previewUrl, workingCopyUrl, type EditSubject } from "../../../lib/routes";
import type { ContentFormProps, ContentPayload, OfferedComponent } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

interface ContentFormData {
  title: string;
  published: boolean;
  fields: Record<string, JsonValue>;
  revision_id?: string;
  extras: ContentExtras;
}

/** The offered components in order, grouped into their sections where the first of a section is. */
function grouped(components: readonly OfferedComponent[]): ({ section: null; component: OfferedComponent } | { section: string; components: OfferedComponent[] })[] {
  const out: ({ section: null; component: OfferedComponent } | { section: string; components: OfferedComponent[] })[] = [];
  for (const component of components) {
    if (component.section === null) {
      out.push({ section: null, component });
      continue;
    }
    const existing = out.find((entry) => entry.section === component.section);
    if (existing !== undefined && existing.section !== null) {
      existing.components.push(component);
    } else {
      out.push({ section: component.section, components: [component] });
    }
  }
  return out;
}

export default function ContentForm({
  bundle,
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
  composition = {},
  schedule = null,
}: ContentFormProps) {
  const form = useAppForm<ContentFormData>({
    title: entity?.title ?? "",
    published: entity?.published ?? false,
    fields: initialValues(bundle, entity),
    extras: initialExtras({ path, meta, menus, menu_link }),
    ...(entity ? { revision_id: entity.revision_id } : {}),
  });
  const offered = entry_form.components;
  // Only the fields the entry form offers are sent: the others keep their stored values.
  form.transform(({ extras, ...data }): ContentPayload => {
    const fields: Record<string, JsonValue> = {};
    for (const component of offered) {
      const definition = bundle.fields.find((field) => field.name === component.field);
      if (definition !== undefined) {
        fields[definition.name] = submitValue(definition, Object.hasOwn(data.fields, definition.name) ? (data.fields[definition.name] ?? null) : null);
      }
    }
    return { ...data, fields, entry_form: entry_form.name, ...extrasPayload(extras, menu_link, data.title) };
  });
  const conflict = form.error("revision_id");
  const subject: EditSubject = entity ? { entityType: entity.entity_type, id: entity.id } : { entityType: bundle.entity_type, bundle: bundle.name };
  // A stored working copy waits for the user's decision before autosave may replace it.
  const [pendingCopy, setPendingCopy] = useState(working_copy);
  const draftPayload = (): ContentPayload => {
    const fields: Record<string, JsonValue> = {};
    for (const component of offered) {
      const definition = bundle.fields.find((field) => field.name === component.field);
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
  const autosave = useAutosave(workingCopyUrl(subject), draftPayload(), pendingCopy === null && !form.processing);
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
    void postJson(workingCopyUrl(subject, true), {}).catch(() => undefined);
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
    if (entity) {
      form.submit("put", contentUrl(entity.entity_type, entity.id));
    } else {
      form.submit("post", newContentUrl(bundle.entity_type, bundle.name));
    }
  };
  const sectionLabel = (name: string) => entry_form.sections.find((section) => section.name === name)?.label ?? humanize(name);
  const input = (component: OfferedComponent) => {
    const definition = bundle.fields.find((field) => field.name === component.field);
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
  const here = entity ? contentUrl(entity.entity_type, entity.id, "edit") : newContentUrl(bundle.entity_type, bundle.name);
  return (
    <>
      <PageHeader
        title={entity ? `Edit ${entity.title}` : `Create ${bundle.label}`}
        description={bundle.description || undefined}
        actions={
          entity && (
            <>
              <Link href={contentUrl(entity.entity_type, entity.id)}>View</Link>
              <Link href={contentUrl(entity.entity_type, entity.id, "revisions")}>Revisions</Link>
            </>
          )
        }
      />
      {entry_form.choices.length > 1 && (
        <Field id="entry-form" label="Entry form" description="Changing it reloads the form: save your changes first.">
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
        <Notice level={pendingCopy.conflict ? "warning" : "info"} title="You have unsaved changes">
          <p>
            Your changes from <Time value={pendingCopy.updated_at} /> were kept as a draft that only you can see.
          </p>
          {pendingCopy.conflict && (
            <p>
              Someone saved this item after you made those changes. Restoring them and saving replaces the newer version&apos;s values with
              yours.
            </p>
          )}
          <div className="form__actions">
            <Button variant="primary" onClick={restore}>
              {pendingCopy.conflict ? "Restore my changes over the newer version" : "Restore my changes"}
            </Button>
            <Button onClick={discard}>Discard them</Button>
          </div>
        </Notice>
      )}
      {autosave.conflict && (
        <Notice level="warning" title="This item was changed by someone else">
          <p>Your draft is kept, but saving will be refused until you reload the latest version.</p>
        </Notice>
      )}
      {conflict.length > 0 && (
        <Notice level="error" title="This content was changed by someone else">
          {conflict.map((message) => (
            <p key={message}>{message}</p>
          ))}
          <p>Your changes have not been saved. Copy anything you need, then reload to edit the latest version.</p>
          <Button
            onClick={() => {
              router.reload();
            }}
          >
            Reload latest version
          </Button>
        </Notice>
      )}
      <form className="form" onSubmit={onSubmit}>
        <Field id="title" label="Title" errors={form.error("title")} required>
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
        <CheckboxField
          id="published"
          label="Published"
          errors={form.error("published")}
          checked={form.data.published}
          onCheckedChange={(published) => {
            form.set("published", published);
          }}
        />
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
          <Button onClick={openPreview} disabled={pendingCopy !== null}>
            Preview
          </Button>
          <Link href={contentUrl(bundle.entity_type)}>Cancel</Link>
          <span className="form__status" role="status" aria-live="polite">
            {autosave.status === "saving" && "Saving draft…"}
            {autosave.status === "saved" && autosave.savedAt !== null && (
              <>
                Draft saved <Time value={autosave.savedAt} />
              </>
            )}
            {autosave.status === "failed" && autosave.problem}
          </span>
        </div>
      </form>
      {entity && schedule !== null && <ScheduleFields entityType={entity.entity_type} id={entity.id} schedule={schedule} />}
    </>
  );
}
