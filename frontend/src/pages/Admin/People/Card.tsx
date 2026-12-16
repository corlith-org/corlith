import { Link, router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Notice } from "../../../components/display";
import { CheckboxField, Field } from "../../../components/Field";
import { FieldInput } from "../../../components/FieldInput";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { grouped, initialValues, submitValue } from "../../../lib/fields";
import { humanize } from "../../../lib/format";
import { peopleUrl } from "../../../lib/routes";
import type { CardAudience, CardFormProps, OfferedComponent } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

interface CardFormData {
  title: string;
  published: boolean;
  fields: Record<string, JsonValue>;
  revision_id?: string;
}

/**
 * An account card: the display name, whether it is shown publicly (only the account turns it on; others may turn it off),
 * what showing it makes public, and the card's fields with who sees each. One's own save agrees to the terms shown.
 */
export default function CardForm({ account, own, action, subtype, entity, entry_form, terms, text_formats, media, upload, card_settings, can_publish, public_url }: CardFormProps) {
  const t = useT();
  const form = useAppForm<CardFormData>({
    title: entity?.title ?? "",
    // Under `authors` a new card of an account that may show it is proposed shown (it may opt out).
    published: entity?.published ?? (own && can_publish && card_settings.pages === "authors"),
    fields: initialValues(subtype, entity),
    ...(entity ? { revision_id: entity.revision_id } : {}),
  });
  const offered = entry_form.components;
  form.transform((data) => {
    const fields: Record<string, JsonValue> = {};
    for (const component of offered) {
      const definition = subtype.fields.find((field) => field.name === component.field);
      if (definition !== undefined) {
        fields[definition.name] = submitValue(definition, Object.hasOwn(data.fields, definition.name) ? (data.fields[definition.name] ?? null) : null);
      }
    }
    return { ...data, fields, entry_form: entry_form.name, ...(own ? { agreed: card_settings.terms } : {}) };
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", action);
  };
  const audienceLabels: Record<CardAudience, string> = {
    own: t("admin-cards-audience-own"),
    administrators: t("admin-cards-audience-administrators"),
    public: t("admin-cards-audience-public"),
  };
  const sectionLabel = (name: string) => entry_form.sections.find((section) => section.name === name)?.label ?? humanize(name);
  const input = (component: OfferedComponent) => {
    const definition = subtype.fields.find((field) => field.name === component.field);
    if (definition === undefined) {
      return null;
    }
    const audience = Object.hasOwn(card_settings.audiences, definition.name) ? card_settings.audiences[definition.name] : "own";
    return (
      <div key={definition.name} className="card-field">
        <FieldInput
          field={definition}
          offered={component}
          terms={Object.hasOwn(terms, definition.name) ? terms[definition.name] : undefined}
          value={form.data.fields[definition.name] ?? null}
          errors={form.errors}
          textFormats={text_formats}
          media={media}
          upload={upload}
          onChange={(value) => {
            form.update((data) => ({ ...data, fields: { ...data.fields, [definition.name]: value } }));
          }}
        />
        <p className="field__description">{t("admin-cards-seen-by", { audience: audienceLabels[audience ?? "own"] })}</p>
      </div>
    );
  };
  const conflict = form.error("revision_id");
  const publicFields = subtype.fields.filter((field) => card_settings.audiences[field.name] === "public").map((field) => field.label);
  // Only the account turns its card on (it needs `cards.publish_own`); anyone else sees the switch only to turn it off.
  const stored = entity?.published ?? false;
  const showSwitch = card_settings.pages !== "hidden" && (own ? can_publish || stored : stored);
  return (
    <>
      <PageHeader
        title={own ? t("admin-cards-own-title") : t("admin-cards-title", { username: account.username })}
        description={t("admin-cards-description")}
        actions={
          <>
            {!own && <Link href={peopleUrl(account.id, "edit")}>{t("admin-cards-account-link")}</Link>}
            {public_url !== null && <a href={public_url}>{t("admin-cards-public-link")}</a>}
          </>
        }
      />
      {card_settings.pages === "hidden" && (
        <Notice level="info" title={t("admin-cards-private-title")}>
          <p>{t("admin-cards-private-body")}</p>
        </Notice>
      )}
      {card_settings.consent_behind && (
        <Notice level="warning" title={t("admin-cards-behind-title")}>
          <p>{own ? t("admin-cards-behind-own") : t("admin-cards-behind-other")}</p>
        </Notice>
      )}
      {card_settings.pages !== "hidden" && (
        <p className="field__description">
          {publicFields.length > 0 ? t("admin-cards-public-summary", { fields: publicFields.join(", ") }) : t("admin-cards-public-summary-name")}
        </p>
      )}
      {conflict.length > 0 && (
        <Notice level="error" title={t("admin-content-stale-title")}>
          {conflict.map((message) => (
            <p key={message}>{message}</p>
          ))}
          <Button
            onClick={() => {
              router.reload();
            }}
          >
            {t("admin-content-reload")}
          </Button>
        </Notice>
      )}
      <form className="form" onSubmit={onSubmit}>
        <Field id="title" label={t("admin-cards-display-name")} description={t("admin-cards-display-name-help")} errors={form.error("title")} required>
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
        {showSwitch && (
          <CheckboxField
            id="published"
            label={own ? t("admin-cards-show-publicly") : t("admin-cards-shown-publicly")}
            description={own ? t("admin-cards-show-publicly-help") : t("admin-cards-shown-publicly-help")}
            checked={form.data.published}
            disabled={!own && !form.data.published}
            errors={form.error("published")}
            onCheckedChange={(checked) => {
              form.set("published", checked);
            }}
          />
        )}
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
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
      </form>
    </>
  );
}
