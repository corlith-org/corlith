import { router } from "@inertiajs/react";
import { useId, useState, type SubmitEvent } from "react";
import { pluginAdminUrl } from "../lib/routes";
import { useT } from "../hooks/useMessages";
import { humanize } from "../lib/format";
import { useShared } from "../hooks/useShared";
import type { PluginInfo, PluginSetting, PluginSettingValue, SavePluginSettingsPayload } from "../types/contract";
import { AccountPicker } from "./AccountPicker";
import { Button } from "./Button";
import { CheckboxField, Field } from "./Field";
import { LookField } from "./LookField";
import { Select, TextArea, TextInput } from "./inputs";

/** The steps and places the `size` and `position` settings of interface 0.3 choose from. */
const SIZES = ["none", "small", "medium", "large", "full"];
const POSITIONS = ["top_left", "top", "top_right", "left", "centre", "right", "bottom_left", "bottom", "bottom_right"];

/** How many settings are shown before the rest is folded. */
const AT_ONCE = 4;

type Draft = Record<string, string | boolean>;

function initialDraft(settings: PluginSetting[]): Draft {
  return Object.fromEntries(
    settings.map((setting) => [
      setting.name,
      setting.kind === "boolean"
        ? setting.value === true
        : Array.isArray(setting.value)
          ? setting.value.join("\n")
          : setting.value === null
            ? ""
            : String(setting.value),
    ]),
  );
}

/**
 * What a field's text means as a value of its declared type. An empty optional field
 * reverts to the default (`null`); a number that does not parse is sent as typed, so the
 * server's check explains the problem on the field. A list is its lines that say something.
 */
export function settingValue(setting: PluginSetting, raw: string | boolean): PluginSettingValue {
  if (typeof raw === "boolean") {
    return raw;
  }
  if (raw.trim() === "") {
    return setting.kind === "string" && setting.required ? "" : null;
  }
  if (setting.kind === "list") {
    return raw
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line !== "");
  }
  if (setting.kind === "integer" || setting.kind === "number") {
    const number = Number(raw);
    const valid = Number.isFinite(number) && (setting.kind === "number" || Number.isInteger(number));
    return valid ? number : raw;
  }
  return raw;
}

/** The settings a plugin declares, edited and saved together (checked by the server
 * against the plugin's manifest). */
export function PluginSettingsForm({ plugin }: { plugin: PluginInfo }) {
  const t = useT();
  const { errors, auth } = useShared();
  // A security-critical plugin's settings can switch its restrictions off: they take full
  // authority and the password, as disabling it does.
  const critical = plugin.removal.length > 0;
  const locked = critical && !auth.is_admin;
  const [password, setPassword] = useState("");
  const passwordId = useId();
  const [draft, setDraft] = useState<Draft>(() => initialDraft(plugin.settings));
  const [processing, setProcessing] = useState(false);
  const fieldErrors = (name: string): string[] => {
    const message = errors[`settings.${name}`];
    return message === undefined ? [] : [message];
  };
  const submit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const payload: SavePluginSettingsPayload = {
      settings: Object.fromEntries(
        plugin.settings.map((setting) => [setting.name, settingValue(setting, draft[setting.name] ?? "")]),
      ),
      ...(critical ? { password } : {}),
    };
    router.put(pluginAdminUrl(plugin.id, "settings"), { ...payload }, {
      preserveScroll: true,
      onStart: () => {
        setProcessing(true);
      },
      onFinish: () => {
        setProcessing(false);
      },
    });
  };
  const id = (name: string) => `plugin-${plugin.id}-setting-${name}`;
  // What it cannot do without comes first; a long list keeps its tail folded.
  const ordered = [...plugin.settings.filter((setting) => setting.required), ...plugin.settings.filter((setting) => !setting.required)];
  const split = Math.min(AT_ONCE, ordered.length);
  const [shown, further] = [ordered.slice(0, split), ordered.slice(split)];
  const field = (setting: PluginSetting) =>
    setting.kind === "boolean" ? (
      <CheckboxField
        key={setting.name}
        id={id(setting.name)}
        label={setting.title}
        description={setting.description || undefined}
        errors={fieldErrors(setting.name)}
        checked={draft[setting.name] === true}
        onCheckedChange={(checked) => {
          setDraft((previous) => ({ ...previous, [setting.name]: checked }));
        }}
      />
    ) : setting.kind === "look" ? (
      <LookField
        key={setting.name}
        id={id(setting.name)}
        label={setting.title}
        description={setting.description || undefined}
        errors={fieldErrors(setting.name)}
        value={String(draft[setting.name] ?? "")}
        onChange={(next) => {
          setDraft((previous) => ({ ...previous, [setting.name]: next }));
        }}
      />
    ) : (
      <Field
        key={setting.name}
        id={id(setting.name)}
        label={setting.title}
        description={setting.description || undefined}
        errors={fieldErrors(setting.name)}
        required={setting.required}
      >
        {(control) => {
          const value = String(draft[setting.name] ?? "");
          const set = (next: string) => {
            setDraft((previous) => ({ ...previous, [setting.name]: next }));
          };
          switch (setting.kind) {
            case "text":
            case "rich_text":
            case "list":
              return <TextArea {...control} value={value} onValueChange={set} />;
            case "choice":
              return (
                <Select
                  {...control}
                  value={value}
                  onValueChange={set}
                  options={setting.options.map((option) => ({ value: option, label: option }))}
                  placeholder={t("admin-plugins-ui-select")}
                />
              );
            case "size":
            case "position":
              return (
                <Select
                  {...control}
                  value={value}
                  onValueChange={set}
                  options={(setting.kind === "size" ? SIZES : POSITIONS).map((option) => ({ value: option, label: humanize(option) }))}
                  placeholder={t("admin-plugins-ui-select")}
                />
              );
            case "colour":
              return (
                <>
                  <input
                    {...control}
                    type="color"
                    // The browser shows black for "nothing chosen"; the words beside it say so.
                    value={value === "" ? "#000000" : value}
                    onChange={(event) => {
                      set(event.target.value.toLowerCase());
                    }}
                  />{" "}
                  <span>{value === "" ? t("admin-parts-colour-none") : value}</span>
                  {value !== "" && !setting.required && (
                    <Button
                      onClick={() => {
                        set("");
                      }}
                    >
                      {t("admin-parts-colour-clear")}
                    </Button>
                  )}
                </>
              );
            case "account":
              return <AccountPicker control={control} value={value} onChange={set} />;
            case "secret":
              return (
                <input
                  {...control}
                  className="input"
                  type="password"
                  autoComplete="off"
                  value={value}
                  // A stored secret arrives as a placeholder: typing replaces all of it.
                  onFocus={(event) => {
                    event.target.select();
                  }}
                  onChange={(event) => {
                    set(event.target.value);
                  }}
                />
              );
            default:
              return (
                <input
                  {...control}
                  className="input"
                  type="text"
                  inputMode={setting.kind === "integer" || setting.kind === "number" ? "decimal" : undefined}
                  value={value}
                  onChange={(event) => {
                    set(event.target.value);
                  }}
                />
              );
          }
        }}
      </Field>
    );
  return (
    <form className="plugin__settings" aria-label={t("admin-plugins-settings-aria", { name: plugin.name })} onSubmit={submit} noValidate>
      <h3>{t("common-settings")}</h3>
      {shown.map(field)}
      {further.length > 0 && (
        <details className="fold" open={further.some((setting) => fieldErrors(setting.name).length > 0)}>
          <summary>{t("admin-plugins-settings-more", { count: further.length })}</summary>
          {further.map(field)}
        </details>
      )}
      {critical && (
        locked ? (
          <p className="field__description">{t("admin-plugins-settings-locked")}</p>
        ) : (
          <Field
            id={passwordId}
            label={t("admin-plugins-password-label")}
            description={t("admin-plugins-settings-password-help")}
            errors={errors.password === undefined ? [] : [errors.password]}
            required
          >
            {(control) => (
              <TextInput
                {...control}
                type="password"
                autoComplete="current-password"
                value={password}
                onValueChange={setPassword}
              />
            )}
          </Field>
        )
      )}
      <Button type="submit" disabled={processing || locked || (critical && password === "")}>
        {t("admin-plugins-settings-save")}
      </Button>
    </form>
  );
}
