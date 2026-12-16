import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { Select, TextArea, TextInput } from "../../../components/inputs";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { INTERFACE_URL } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { InterfaceMessageRow, InterfaceProps, TextDirection } from "../../../types/contract";

/** One message: its English, the language's wording, and the site's override (a form of its own). */
function MessageRow({ row, language, dir }: { row: InterfaceMessageRow; language: string; dir: TextDirection }) {
  const t = useT();
  const form = useAppForm({ language, id: row.id, text: row.override ?? "" });
  const field = `override-${row.id}`;
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", INTERFACE_URL, { preserveScroll: true });
  };
  return (
    <li className="interface-message">
      <h2 className="interface-message__id">
        <code>{row.id}</code> <small>{t("admin-interface-scope", { scope: row.scope })}</small>
      </h2>
      <dl className="interface-message__texts">
        <dt>{t("admin-interface-english")}</dt>
        <dd lang="en" dir="ltr">
          {row.english}
        </dd>
        <dt>{t("admin-interface-translation")}</dt>
        <dd lang={language} dir={dir}>
          {row.translation ?? t("admin-interface-untranslated")}
        </dd>
        {row.override_revealed !== null && (
          <>
            <dt>{t("admin-interface-override-shown")}</dt>
            <dd lang={language} dir={dir}>
              {row.override_revealed}
            </dd>
          </>
        )}
      </dl>
      <form className="form form--inline" onSubmit={onSubmit}>
        <Field id={field} label={t("admin-interface-override")} description={t("admin-interface-override-description")} errors={form.error(`messages.${row.id}`)}>
          {(control) => (
            <TextArea
              {...control}
              lang={language}
              dir={dir}
              rows={2}
              value={form.data.text}
              onValueChange={(text) => {
                form.set("text", text);
              }}
            />
          )}
        </Field>
        <Button type="submit" disabled={form.processing}>
          {form.data.text.trim() === "" ? t("admin-interface-remove-override") : t("admin-interface-save-override")}
        </Button>
      </form>
    </li>
  );
}

/**
 * The interface's wording: every message of the catalogues (the framework's and packages'), searchable
 * by id and text, each with the site's override in the chosen language. Overrides are plain text
 * with Fluent placeables (`{ $name }`); markup and hidden control characters are refused, and the
 * invisible marks an override may hold are written out so a reviewer sees them.
 */
export default function InterfaceIndex({ interface_language: language, languages, q, overridden_only, rows, total, limit, offset }: InterfaceProps) {
  const t = useT();
  const [query, setQuery] = useState(q);
  const [chosen, setChosen] = useState(language);
  const [overridden, setOverridden] = useState(overridden_only);
  const dir = languages.find((entry) => entry.code === language)?.dir ?? "ltr";
  const filters = { language, q, overridden: overridden_only ? "1" : undefined };
  const onSearch = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(INTERFACE_URL, { language: chosen, q: query, overridden: overridden ? "1" : undefined }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title={t("admin-interface-title")} description={t("admin-interface-description")} />
      <form className="form form--inline" role="search" onSubmit={onSearch}>
        <Field id="interface-language" label={t("admin-interface-language")}>
          {(control) => (
            <Select
              {...control}
              value={chosen}
              options={languages.map((entry) => ({ value: entry.code, label: entry.name }))}
              onValueChange={setChosen}
            />
          )}
        </Field>
        <Field id="interface-q" label={t("admin-interface-search")} description={t("admin-interface-search-description")}>
          {(control) => <TextInput {...control} type="search" value={query} onValueChange={setQuery} />}
        </Field>
        <CheckboxField id="interface-overridden" label={t("admin-interface-overridden-only")} checked={overridden} onCheckedChange={setOverridden} />
        <Button type="submit">{t("common-search")}</Button>
      </form>
      <p role="status">{t("admin-interface-count", { count: total })}</p>
      <ul className="interface-messages">
        {rows.map((row) => (
          <MessageRow key={`${language}:${row.id}`} row={row} language={language} dir={dir} />
        ))}
      </ul>
      <Pagination total={total} limit={limit} offset={offset} path={INTERFACE_URL} query={filters} />
    </>
  );
}
