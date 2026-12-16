import type { SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { TextArea, TextInput } from "../../../components/inputs";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { CONFIG_TRANSLATION_URL, configTranslationUrl } from "../../../lib/routes";
import type { ConfigTranslationEditProps, ConfigTranslationLanguage, ConfigTranslationRow } from "../../../types/contract";
import { LanguageChooser, familyMessage } from "./shared";

interface TranslationForm {
  language: string;
  document: string;
  texts: Record<string, string>;
}

/** One translatable text: the original (in the site language) beside its translation's input. */
function TextRow({
  row,
  index,
  value,
  errors,
  language,
  source,
  onChange,
}: {
  row: ConfigTranslationRow;
  index: number;
  value: string;
  errors: readonly string[];
  language: ConfigTranslationLanguage;
  source: ConfigTranslationLanguage;
  onChange: (value: string) => void;
}) {
  const t = useT();
  const id = `config-translation-${index}`;
  const originalId = `${id}-original`;
  return (
    <fieldset className="config-translation__row card">
      <legend>
        <code>{row.key}</code>
      </legend>
      <div className="config-translation__pair">
        <div className="config-translation__original">
          <p className="field__label">{t("admin-config-translation-original", { language: source.name })}</p>
          <p id={originalId} lang={source.code} dir={source.dir} className="config-translation__text">
            {row.original}
          </p>
          {row.format !== null && <p className="field__description">{t("admin-config-translation-format", { format: row.format })}</p>}
        </div>
        <Field
          id={id}
          label={t("admin-config-translation-translation", { language: language.name })}
          description={t("admin-config-translation-limit", { limit: row.max_chars })}
          errors={errors}
        >
          {(control) => {
            const describedBy = [control["aria-describedby"], originalId].filter(Boolean).join(" ");
            const shared = { ...control, "aria-describedby": describedBy, lang: language.code, dir: language.dir, maxLength: row.max_chars, value, onValueChange: onChange };
            return row.kind === "line" ? <TextInput {...shared} /> : <TextArea {...shared} rows={row.kind === "formatted" ? 6 : 3} />;
          }}
        </Field>
      </div>
    </fieldset>
  );
}

/**
 * The translation of one configuration document into one language: every translatable text side by
 * side with the original. Empty translations show the original; only text is ever translated (the
 * server refuses anything else).
 */
export default function ConfigTranslationEdit({ document, family, title, target: language, languages, source, rows }: ConfigTranslationEditProps) {
  const t = useT();
  const form = useAppForm<TranslationForm>({
    language: language.code,
    document,
    texts: Object.fromEntries(rows.map((row) => [row.key, row.translation])),
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", CONFIG_TRANSLATION_URL);
  };
  return (
    <>
      <PageHeader
        title={t("admin-config-translation-edit-title", { title, language: language.name })}
        description={t("admin-config-translation-edit-description", { kind: t(familyMessage(family)), document })}
        actions={<ButtonLink href={configTranslationUrl(undefined, language.code)}>{t("admin-config-translation-back")}</ButtonLink>}
      />
      <LanguageChooser language={language} languages={languages} document={document} />
      <form className="form config-translation" onSubmit={onSubmit}>
        {rows.map((row, index) => (
          <TextRow
            key={`${language.code}:${row.key}`}
            row={row}
            index={index}
            value={form.data.texts[row.key] ?? ""}
            errors={form.error(`texts.${row.key}`)}
            language={language}
            source={source}
            onChange={(text) => {
              form.update((previous) => ({ ...previous, texts: { ...previous.texts, [row.key]: text } }));
            }}
          />
        ))}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-config-translation-save")}
          </Button>
        </div>
      </form>
    </>
  );
}
