import { useT } from "../hooks/useMessages";
import type { PieceSetting, PieceSettingField, PluginPieceChoice } from "../types/contract";
import { CheckboxField, Field } from "./Field";
import { LookField } from "./LookField";
import { Select, TextArea, TextInput } from "./inputs";

export interface PlacedPiece {
  plugin: string;
  name: string;
  settings: Record<string, PieceSetting>;
}

export interface PluginPieceFieldsProps {
  id: string;
  choices: readonly PluginPieceChoice[];
  value: PlacedPiece;
  /** The messages for `plugin`, `name` or `settings.<name>`. */
  errors: (field: string) => string[];
  onChange: (value: PlacedPiece) => void;
}

const keyOf = (plugin: string, name: string | null) => `${plugin}/${name ?? ""}`;

/** What was typed for a setting, as its type; as typed when it is not one, for the server to say so. */
function typed(field: PieceSettingField, raw: string): PieceSetting | undefined {
  if (raw.trim() === "") {
    return undefined;
  }
  if (field.type === "integer" || field.type === "number") {
    const number = Number(raw);
    return Number.isFinite(number) ? number : raw;
  }
  return field.type === "list" ? raw.split("\n").filter((line) => line.trim() !== "") : raw;
}

/** Choosing a plugin's piece and its settings, in a zone of the site or inside content. */
export function PluginPieceFields({ id, choices, value, errors, onChange }: PluginPieceFieldsProps) {
  const t = useT();
  const chosen =
    choices.find((choice) => choice.plugin === value.plugin && choice.name === value.name) ??
    choices.find((choice) => choice.plugin === value.plugin && choice.name === null);
  const options = choices.map((choice) => ({
    value: keyOf(choice.plugin, choice.name),
    label: choice.name === null ? choice.plugin_name : `${choice.plugin_name}: ${choice.title}`,
  }));
  if (chosen === undefined && value.plugin !== "") {
    // Of a plugin that does not run now: kept, and named as it was placed.
    options.push({ value: keyOf(value.plugin, value.name), label: keyOf(value.plugin, value.name) });
  }
  const set = (name: string, next: PieceSetting | undefined) => {
    const settings = Object.fromEntries(Object.entries(value.settings).filter(([key]) => key !== name));
    onChange({ ...value, settings: next === undefined ? settings : { ...settings, [name]: next } });
  };
  return (
    <>
      <Field id={`${id}-plugin`} label={t("admin-pieces-piece")} description={chosen?.description} errors={errors("plugin")} required>
        {(control) => (
          <Select
            {...control}
            value={value.plugin === "" ? "" : keyOf(value.plugin, chosen === undefined ? value.name : chosen.name)}
            placeholder={t("admin-pieces-choose")}
            options={options}
            onValueChange={(key) => {
              const choice = choices.find((each) => keyOf(each.plugin, each.name) === key);
              if (choice !== undefined) {
                onChange({ plugin: choice.plugin, name: choice.name ?? "", settings: {} });
              }
            }}
          />
        )}
      </Field>
      {chosen?.name === null && (
        <Field id={`${id}-name`} label={t("admin-pieces-name")} errors={errors("name")}>
          {(control) => (
            <TextInput
              {...control}
              value={value.name}
              onValueChange={(name) => {
                onChange({ ...value, name });
              }}
            />
          )}
        </Field>
      )}
      {Object.entries(chosen?.settings ?? {}).map(([name, field]) => {
        const current = Object.hasOwn(value.settings, name) ? value.settings[name] : (field.default ?? undefined);
        const shared = { id: `${id}-setting-${name}`, label: field.title, description: field.description || undefined, errors: errors(`settings.${name}`) };
        if (field.type === "boolean") {
          return (
            <CheckboxField
              key={name}
              {...shared}
              checked={current === true}
              onCheckedChange={(checked) => {
                set(name, checked);
              }}
            />
          );
        }
        const raw = Array.isArray(current) ? current.join("\n") : current === undefined ? "" : String(current);
        const change = (next: string) => {
          set(name, typed(field, next));
        };
        if (field.type === "look") {
          return <LookField key={name} {...shared} value={raw} onChange={change} />;
        }
        return (
          <Field key={name} {...shared} required={field.required === true}>
            {(control) =>
              field.type === "choice" ? (
                <Select
                  {...control}
                  value={raw}
                  placeholder={t("admin-pieces-choose")}
                  options={(field.options ?? []).map((option) => ({ value: option, label: option }))}
                  onValueChange={change}
                />
              ) : field.type === "text" || field.type === "list" ? (
                <TextArea {...control} value={raw} onValueChange={change} />
              ) : (
                <TextInput {...control} inputMode={field.type === "integer" || field.type === "number" ? "decimal" : undefined} value={raw} onValueChange={change} />
              )
            }
          </Field>
        );
      })}
    </>
  );
}
