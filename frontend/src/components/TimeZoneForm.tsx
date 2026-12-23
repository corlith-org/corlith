import type { SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import { useT } from "../hooks/useMessages";
import { SCHEDULED_SETTINGS_URL } from "../lib/routes";
import { Button } from "./Button";
import { useHydrated } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";

/** The zone of this browser, once there is one to ask; "" where it does not say. */
export function useBrowserZone(): string {
  const hydrated = useHydrated();
  return hydrated ? Intl.DateTimeFormat().resolvedOptions().timeZone : "";
}

/** Choose the site's time zone (`chosen`: what it is now). Without one, this browser's is suggested. */
export function TimeZoneForm({ chosen }: { chosen: string | null }) {
  const t = useT();
  const own = useBrowserZone();
  const form = useAppForm<{ time_zone: string | null }>({ time_zone: chosen });
  const value = form.data.time_zone ?? own;
  form.transform(() => ({ time_zone: value }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", SCHEDULED_SETTINGS_URL);
  };
  return (
    <form id="time-zone" className="form" onSubmit={onSubmit}>
      <Field
        id="time_zone"
        label={t("admin-content-zone")}
        description={chosen === null ? `${t("admin-content-zone-none")} ${t("admin-content-zone-description")}` : t("admin-content-zone-description")}
        errors={form.error("time_zone")}
        required
      >
        {(control) => (
          <TextInput
            {...control}
            list="time-zones"
            value={value}
            onValueChange={(zone) => {
              form.set("time_zone", zone);
            }}
          />
        )}
      </Field>
      <datalist id="time-zones">
        {own !== "" && Intl.supportedValuesOf("timeZone").map((zone) => <option key={zone} value={zone} />)}
      </datalist>
      <div className="form__actions">
        <Button type="submit" disabled={form.processing}>
          {t("admin-content-zone-save")}
        </Button>
      </div>
    </form>
  );
}
