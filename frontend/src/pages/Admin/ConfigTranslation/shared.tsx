import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { useT } from "../../../hooks/useMessages";
import { configTranslationUrl } from "../../../lib/routes";
import type { ConfigTranslationLanguage } from "../../../types/contract";

/** The message id naming a family of configuration documents (the first segment of their names). */
export function familyMessage(family: string) {
  switch (family) {
    case "subtype":
      return "admin-config-translation-family-subtype" as const;
    case "menu":
      return "admin-config-translation-family-menu" as const;
    case "listing":
      return "admin-config-translation-family-listing" as const;
    case "theme":
      return "admin-config-translation-family-theme" as const;
    case "stage_set":
      return "admin-config-translation-family-stage-set" as const;
    case "presentation":
      return "admin-config-translation-family-presentation" as const;
    case "entry_form":
      return "admin-config-translation-family-entry-form" as const;
    case "system":
      return "admin-config-translation-family-system" as const;
    default:
      return "admin-config-translation-family-other" as const;
  }
}

/** Choose the language to translate into (a search form: it shows the same page in that language). */
export function LanguageChooser({ language, languages, document }: { language: ConfigTranslationLanguage; languages: ConfigTranslationLanguage[]; document?: string }) {
  const t = useT();
  const [chosen, setChosen] = useState(language.code);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(configTranslationUrl(document, chosen));
  };
  return (
    <form className="form form--inline" onSubmit={onSubmit} aria-label={t("admin-config-translation-choose-language")}>
      <Field id="config-translation-language" label={t("admin-config-translation-language")}>
        {(control) => <Select {...control} value={chosen} options={languages.map((entry) => ({ value: entry.code, label: entry.name }))} onValueChange={setChosen} />}
      </Field>
      <Button type="submit">{t("admin-config-translation-show")}</Button>
    </form>
  );
}
