import { router } from "@inertiajs/react";
import { useId, useState, type SubmitEvent } from "react";
import { pluginAdminUrl } from "../lib/routes";
import { useT } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import type { PluginInfo, PluginSetting, SavePluginSettingsPayload } from "../types/contract";
import { Button } from "./Button";
import { CheckboxField, Field } from "./Field";
import { TextInput } from "./inputs";

type Draft = Record<string, string | boolean>;

function initialDraft(settings: PluginSetting[]): Draft {
  return Object.fromEntries(
    settings.map((setting) => [
      setting.name,
      setting.kind === "boolean" ? setting.value === true : setting.value === null ? "" : String(setting.value),
    ]),
  );
}

/**
 * What a field's text means as a value of its declared type. An empty optional field
 * reverts to the default (`null`); a number that does not parse is sent as typed, so the
 * server's check explains the problem on the field.
 */
export function settingValue(setting: PluginSetting, raw: string | boolean): string | number | boolean | null {
  if (typeof raw === "boolean") {
    return raw;
  }
  if (raw.trim() === "") {
    return setting.kind === "string" && setting.required ? "" : null;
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
  return (
    <form className="plugin__settings" aria-label={t("admin-plugins-settings-aria", { name: plugin.name })} onSubmit={submit} noValidate>
      <h3>{t("common-settings")}</h3>
      {plugin.settings.map((setting) =>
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
        ) : (
          <Field
            key={setting.name}
            id={id(setting.name)}
            label={setting.title}
            description={setting.description || undefined}
            errors={fieldErrors(setting.name)}
            required={setting.required}
          >
            {(control) => (
              <input
                {...control}
                type="text"
                inputMode={setting.kind === "string" ? undefined : "decimal"}
                value={String(draft[setting.name] ?? "")}
                onChange={(event) => {
                  setDraft((previous) => ({ ...previous, [setting.name]: event.target.value }));
                }}
              />
            )}
          </Field>
        ),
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
