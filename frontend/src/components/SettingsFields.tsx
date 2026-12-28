import { useT } from "../hooks/useMessages";
import type { DisplaySetting } from "../types/contract";
import type { JsonValue } from "../types/json";
import { CheckboxField, Field, Fieldset } from "./Field";
import { JsonInput, NumberInput, Select, TextInput } from "./inputs";

export interface SettingsFieldsProps {
  /** Prefix of the controls' ids, unique on the page. */
  id: string;
  /** The field of the content type whose settings these are: names the group. */
  of: string;
  /** What the presenter or input says about its settings; `null` when it says nothing, and they are written as JSON. */
  settings: DisplaySetting[] | null;
  value: Record<string, JsonValue>;
  onChange: (value: Record<string, JsonValue>) => void;
  /** The image renditions a setting may name. */
  renditions: readonly string[];
}

/**
 * A field for each setting of a presenter or input. A setting left at its default is left out of
 * the object, so that a document holds only what was chosen.
 */
export function SettingsFields({ id, of, settings, value, onChange, renditions }: SettingsFieldsProps) {
  const t = useT();
  if (settings === null) {
    return (
      <Field id={id} label={t("admin-display-settings-json-of", { field: of })}>
        {(control) => (
          <JsonInput
            {...control}
            objectOnly
            rows={2}
            value={value}
            onValueChange={(next) => {
              onChange(next !== null && typeof next === "object" && !Array.isArray(next) ? next : {});
            }}
          />
        )}
      </Field>
    );
  }
  if (settings.length === 0) {
    return null;
  }
  const put = (name: string, next: JsonValue | undefined) => {
    const rest = Object.fromEntries(Object.entries(value).filter(([key]) => key !== name));
    onChange(next === undefined ? rest : { ...rest, [name]: next });
  };
  return (
    <Fieldset id={id} legend={t("admin-display-settings-of", { field: of })}>
      {settings.map((setting) => {
        const own = Object.hasOwn(value, setting.name) ? value[setting.name] : undefined;
        const control = `${id}-${setting.name}`;
        if (setting.kind === "boolean") {
          return (
            <CheckboxField
              key={setting.name}
              id={control}
              label={setting.label}
              description={setting.help}
              checked={typeof own === "boolean" ? own : setting.default}
              onCheckedChange={(checked) => {
                put(setting.name, checked === setting.default ? undefined : checked);
              }}
            />
          );
        }
        const text = typeof own === "string" ? own : "";
        return (
          <Field key={setting.name} id={control} label={setting.label} description={setting.help}>
            {(props) => {
              switch (setting.kind) {
                case "integer":
                  return (
                    <NumberInput
                      {...props}
                      integer
                      min={setting.min}
                      max={setting.max}
                      placeholder={setting.default === null ? undefined : String(setting.default)}
                      value={typeof own === "number" ? own : null}
                      onValueChange={(number) => {
                        put(setting.name, number ?? undefined);
                      }}
                    />
                  );
                case "text":
                  return (
                    <TextInput
                      {...props}
                      maxLength={setting.max}
                      placeholder={setting.default === "" ? undefined : setting.default}
                      value={text}
                      onValueChange={(next) => {
                        put(setting.name, next === "" ? undefined : next);
                      }}
                    />
                  );
                case "choice":
                  return (
                    <Select
                      {...props}
                      value={text === "" ? setting.default : text}
                      options={setting.choices}
                      onValueChange={(next) => {
                        put(setting.name, next === setting.default ? undefined : next);
                      }}
                    />
                  );
                case "image_rendition":
                  return (
                    <Select
                      {...props}
                      value={text}
                      placeholder={t("admin-display-original")}
                      // One that is gone stays listed, so that it is seen and can be replaced.
                      options={(text === "" || renditions.includes(text) ? renditions : [...renditions, text]).map((name) => ({ value: name, label: name }))}
                      onValueChange={(next) => {
                        put(setting.name, next === "" ? undefined : next);
                      }}
                    />
                  );
              }
            }}
          </Field>
        );
      })}
    </Fieldset>
  );
}
