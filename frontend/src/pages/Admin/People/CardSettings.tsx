import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import type { CardAudience, CardPages, CardSettingsProps } from "../../../types/contract";

interface CardSettingsData {
  pages: CardPages;
  bylines: boolean;
  fields: Record<string, CardAudience>;
}

const PAGES: CardPages[] = ["hidden", "authors", "chosen"];
const AUDIENCES: CardAudience[] = ["own", "administrators", "public"];

/** Whose account cards are public, whether bylines name authors, and who sees each card field. */
export default function CardSettings({ pages, bylines, fields }: CardSettingsProps) {
  const t = useT();
  const form = useAppForm<CardSettingsData>({
    pages,
    bylines,
    fields: Object.fromEntries(fields.map((field) => [field.name, field.audience])),
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", "/admin/people/cards");
  };
  const pageLabels: Record<CardPages, string> = {
    hidden: t("admin-cards-pages-hidden"),
    authors: t("admin-cards-pages-authors"),
    chosen: t("admin-cards-pages-chosen"),
  };
  const audienceLabels: Record<CardAudience, string> = {
    own: t("admin-cards-audience-own"),
    administrators: t("admin-cards-audience-administrators"),
    public: t("admin-cards-audience-public"),
  };
  return (
    <>
      <PageHeader title={t("admin-cards-settings-title")} description={t("admin-cards-settings-description")} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="pages" label={t("admin-cards-pages")} description={t("admin-cards-pages-help")} errors={form.error("pages")}>
          {(control) => (
            <Select
              {...control}
              value={form.data.pages}
              options={PAGES.map((value) => ({ value, label: pageLabels[value] }))}
              onValueChange={(value) => {
                form.set("pages", value as CardPages);
              }}
            />
          )}
        </Field>
        <CheckboxField
          id="bylines"
          label={t("admin-cards-bylines")}
          description={t("admin-cards-bylines-help")}
          checked={form.data.bylines}
          errors={form.error("bylines")}
          onCheckedChange={(checked) => {
            form.set("bylines", checked);
          }}
        />
        <fieldset className="fieldset">
          <legend className="field__label">{t("admin-cards-audiences")}</legend>
          <p className="field__description">{t("admin-cards-audiences-help")}</p>
          {fields.map((field) => (
            <Field key={field.name} id={`audience-${field.name}`} label={field.label} errors={form.error(`fields.${field.name}`)}>
              {(control) => (
                <Select
                  {...control}
                  value={form.data.fields[field.name] ?? "own"}
                  options={AUDIENCES.map((value) => ({ value, label: audienceLabels[value] }))}
                  onValueChange={(value) => {
                    form.update((data) => ({ ...data, fields: { ...data.fields, [field.name]: value as CardAudience } }));
                  }}
                />
              )}
            </Field>
          ))}
        </fieldset>
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
      </form>
    </>
  );
}
