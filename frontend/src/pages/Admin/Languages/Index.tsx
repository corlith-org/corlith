import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { Select, TextInput } from "../../../components/inputs";
import { useAppForm } from "../../../hooks/useAppForm";
import { LANGUAGES_URL } from "../../../lib/routes";
import type { ConfiguredLanguage, LanguageSettings, LanguagesProps } from "../../../types/contract";

function blank(): ConfiguredLanguage {
  return { code: "", name: "", direction: "ltr", enabled: true };
}

/** The site's languages: codes, names, directions, prefixes, the site language and how visitors' languages are chosen. */
export default function Languages({ settings }: LanguagesProps) {
  const form = useAppForm<LanguageSettings>(settings);
  const update = (index: number, change: Partial<ConfiguredLanguage>) => {
    form.update((data) => ({
      ...data,
      languages: data.languages.map((language, at) => (at === index ? { ...language, ...change } : language)),
    }));
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", LANGUAGES_URL);
  };
  return (
    <>
      <PageHeader title="Languages" description="The languages content and the site are offered in." />
      <form className="form" onSubmit={onSubmit}>
        <Field id="default" label="Site language" errors={form.error("default")} description="Unprefixed addresses, new items and the last fallback.">
          {(control) => (
            <Select
              {...control}
              value={form.data.default}
              options={form.data.languages.filter((language) => language.code !== "").map((language) => ({ value: language.code, label: language.name || language.code }))}
              onValueChange={(code) => {
                form.set("default", code);
              }}
            />
          )}
        </Field>
        {form.data.languages.map((language, index) => (
          <Fieldset key={index} id={`language-${String(index)}`} legend={language.name || `Language ${String(index + 1)}`} errors={form.error(`languages.${String(index)}`)}>
            <Field id={`language-${String(index)}-code`} label="Code" description="A BCP 47 language tag, such as fr, pt-br or ar." errors={form.error(`languages.${String(index)}.code`)} required>
              {(control) => (
                <TextInput
                  {...control}
                  value={language.code}
                  onValueChange={(code) => {
                    update(index, { code: code.trim().toLowerCase() });
                  }}
                />
              )}
            </Field>
            <Field id={`language-${String(index)}-name`} label="Name" description="In the language itself (Français, العربية)." errors={form.error(`languages.${String(index)}.name`)} required>
              {(control) => (
                <TextInput
                  {...control}
                  lang={language.code || undefined}
                  dir="auto"
                  value={language.name}
                  onValueChange={(name) => {
                    update(index, { name });
                  }}
                />
              )}
            </Field>
            <Field id={`language-${String(index)}-direction`} label="Writing direction" errors={form.error(`languages.${String(index)}.direction`)}>
              {(control) => (
                <Select
                  {...control}
                  value={language.direction}
                  options={[
                    { value: "ltr", label: "Left to right" },
                    { value: "rtl", label: "Right to left" },
                  ]}
                  onValueChange={(direction) => {
                    update(index, { direction: direction === "rtl" ? "rtl" : "ltr" });
                  }}
                />
              )}
            </Field>
            <Field id={`language-${String(index)}-prefix`} label="Address prefix" description="Empty: the code (none for the site language)." errors={form.error(`languages.${String(index)}.prefix`)}>
              {(control) => (
                <TextInput
                  {...control}
                  value={language.prefix ?? ""}
                  onValueChange={(prefix) => {
                    form.update((data) => ({
                      ...data,
                      languages: data.languages.map((entry, at) => {
                        if (at !== index) {
                          return entry;
                        }
                        const next: ConfiguredLanguage = { code: entry.code, name: entry.name, direction: entry.direction, enabled: entry.enabled };
                        if (entry.domain !== undefined) {
                          next.domain = entry.domain;
                        }
                        if (prefix.trim() !== "") {
                          next.prefix = prefix.trim();
                        }
                        return next;
                      }),
                    }));
                  }}
                />
              )}
            </Field>
            <CheckboxField
              id={`language-${String(index)}-enabled`}
              label="Enabled"
              checked={language.enabled}
              onCheckedChange={(enabled) => {
                update(index, { enabled });
              }}
            />
            <Button
              variant="ghost"
              onClick={() => {
                form.update((data) => ({ ...data, languages: data.languages.filter((_, at) => at !== index) }));
              }}
            >
              Remove {language.name || "this language"}
            </Button>
          </Fieldset>
        ))}
        <Button
          onClick={() => {
            form.update((data) => ({ ...data, languages: [...data.languages, blank()] }));
          }}
        >
          Add a language
        </Button>
        <Fieldset id="resolution" legend="How a visitor's language is chosen" description="The address prefix always decides first.">
          <CheckboxField
            id="resolution-domain"
            label="By host name"
            checked={form.data.resolution.domain}
            onCheckedChange={(domain) => {
              form.set("resolution", { ...form.data.resolution, domain });
            }}
          />
          <CheckboxField
            id="resolution-accept-language"
            label="By the browser's preferred languages"
            checked={form.data.resolution.accept_language}
            onCheckedChange={(accept_language) => {
              form.set("resolution", { ...form.data.resolution, accept_language });
            }}
          />
        </Fieldset>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
        </div>
      </form>
    </>
  );
}
