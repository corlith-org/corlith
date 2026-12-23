import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Badge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { PATHS_PLUGINS_URL } from "../../../lib/routes";
import type { PathsPluginsProps, PluginAddresses } from "../../../types/contract";

function PluginForm({ plugin }: { plugin: PluginAddresses }) {
  const t = useT();
  const form = useAppForm<{ addresses: Record<string, string> }>({
    addresses: Object.fromEntries(plugin.pages.map((page) => [page.route, page.address])),
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", `${PATHS_PLUGINS_URL}/${plugin.id}`);
  };
  return (
    <form className="form" aria-label={plugin.name} onSubmit={onSubmit}>
      <h2>{plugin.name}</h2>
      {plugin.pages.map((page, index) => (
        <div key={page.route}>
          <Field
            id={`address-${plugin.id}-${String(index)}`}
            label={t("admin-paths-plugins-page", { address: page.own })}
            description={page.proposed === "" ? undefined : t("admin-paths-plugins-proposed", { address: page.proposed })}
            errors={form.error(`addresses.${page.route}`)}
          >
            {(control) => (
              <TextInput
                {...control}
                value={form.data.addresses[page.route] ?? ""}
                onValueChange={(address) => {
                  form.set("addresses", { ...form.data.addresses, [page.route]: address });
                }}
              />
            )}
          </Field>
          {page.address !== "" && !page.in_use && <Badge tone="warning">{t("admin-paths-plugins-taken")}</Badge>}
        </div>
      ))}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("common-save")}
        </Button>
      </div>
    </form>
  );
}

/** Where the public pages of plugins answer on the site. */
export default function PathsPlugins({ plugins }: PathsPluginsProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-paths-plugins-title")} description={t("admin-paths-plugins-description")} />
      <PathsNav current={PATHS_PLUGINS_URL} />
      {plugins.length === 0 ? <p className="empty-state">{t("admin-paths-plugins-empty")}</p> : plugins.map((plugin) => <PluginForm key={plugin.id} plugin={plugin} />)}
    </>
  );
}
