import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { useShared } from "../hooks/useShared";
import { useT } from "../hooks/useMessages";
import { pluginAdminUrl } from "../lib/routes";
import type { PluginInfo, TextFormatChoice } from "../types/contract";
import { Button } from "./Button";
import { Field } from "./Field";
import { Select, TextInput } from "./inputs";

/** The text format of what a package writes in its own name, chosen by an administrator. */
export function PluginTextFormat({ plugin, chosen, formats }: { plugin: PluginInfo; chosen: string | null; formats: readonly TextFormatChoice[] }) {
  const t = useT();
  const { errors } = useShared();
  const [format, setFormat] = useState(chosen ?? "");
  const [password, setPassword] = useState("");
  const submit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.put(pluginAdminUrl(plugin.id, "text-format"), { format, password }, { preserveScroll: true });
  };
  return (
    <form className="plugin__settings" aria-label={t("admin-parts-format-aria", { name: plugin.name })} onSubmit={submit} noValidate>
      <Field
        id={`plugin-${plugin.id}-text-format`}
        label={t("admin-parts-format")}
        description={t("admin-parts-format-help")}
        errors={errors.format === undefined ? [] : [errors.format]}
      >
        {(control) => (
          <Select
            {...control}
            value={format}
            placeholder={t("admin-parts-format-default")}
            options={formats.map((choice) => ({ value: choice.name, label: choice.label }))}
            onValueChange={setFormat}
          />
        )}
      </Field>
      <Field
        id={`plugin-${plugin.id}-text-format-password`}
        label={t("admin-plugins-password-label")}
        description={t("admin-parts-format-password-help")}
        errors={errors.password === undefined ? [] : [errors.password]}
      >
        {(control) => <TextInput {...control} type="password" autoComplete="current-password" value={password} onValueChange={setPassword} />}
      </Field>
      <Button type="submit">{t("admin-parts-format-save")}</Button>
    </form>
  );
}
