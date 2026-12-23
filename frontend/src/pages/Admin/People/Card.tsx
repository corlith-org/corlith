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
export default function CardForm({
  account,
  own,
  action,
  base,
  translation,
  languages,
  subtype,
  entity,
  entry_form,
  terms,
  text_formats,
  media,
  upload,
  kept_versions,
  card_settings,
  can_publish,
  public_url,
}: CardFormProps) {
  const t = useT();
  // A translation not stored yet starts from the card's values but has no revision of its own.
  const revision = entity !== null && (translation === null || translation.saved) ? { revision_id: entity.revision_id } : {};
  const form = useAppForm<CardFormData>({
    title: entity?.title ?? "",
    // Under `authors` a new card of an account that may show it is proposed shown (it may opt out).
    published: entity?.published ?? (own && can_publish && card_settings.pages === "authors"),
    fields: initialValues(subtype, entity),
    ...revision,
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
  // Stored before a card's files were private: whoever has the address sees it, whatever the card shows.
  const publicFiles = Object.values(media).filter((file) => file.visibility === "public");
  const conflict = form.error("revision_id");
  const publicFields = subtype.fields.filter((field) => card_settings.audiences[field.name] === "public").map((field) => field.label);
  // Only the account turns its card on (it needs `cards.publish_own`); anyone else sees the switch only to turn it off. A
  // translation has no switch: the card's decides in every language.
  const stored = entity?.published ?? false;
  const showSwitch = translation === null && card_settings.pages !== "hidden" && (own ? can_publish || stored : stored);
  // The answer is the card's form in its own language: a fresh form, not the translation's values.
  const removeTranslation = () => {
    router.delete(action, { preserveState: false });
  };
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
      {languages.length > 1 && (
        <nav aria-label={t("admin-cards-languages")} className="language-switcher">
          <ul className="language-switcher__list">
            {languages.map((language) => (
              <li key={language.code} className="language-switcher__item">
                {language.current ? (
                  <span aria-current="true" lang={language.code} dir={language.dir}>
                    {language.name}
                  </span>
                ) : (
                  <Link href={language.original ? base : `${base}?language=${encodeURIComponent(language.code)}`} lang={language.code} dir={language.dir}>
                    {language.name}
                  </Link>
                )}{" "}
                {!language.translated && <span className="field__description">{t("admin-cards-language-missing")}</span>}
              </li>
            ))}
          </ul>
        </nav>
      )}
      {publicFiles.length > 0 && (
        <Notice level="warning" title={t("admin-cards-public-file-title")}>
          <p>{t("admin-cards-public-file-body", { files: publicFiles.map((file) => file.filename).join(", ") })}</p>
        </Notice>
      )}
      {translation !== null && (
        <Notice level="info" title={t("admin-cards-translating-title", { language: translation.name })}>
          <p>{t("admin-cards-translating-body")}</p>
        </Notice>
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
      <form className="form" onSubmit={onSubmit} lang={translation?.code} dir={translation?.dir}>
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
        {entity !== null && <p className="field__description">{t("admin-cards-kept-versions", { count: kept_versions })}</p>}
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
        {translation?.saved === true && (
          <Button variant="danger" onClick={removeTranslation} disabled={form.processing}>
            {t("admin-cards-translation-remove", { language: translation.name })}
          </Button>
        )}
      </form>
    </>
  );
}
