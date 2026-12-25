import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { NumberInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT, type Translate } from "../../../hooks/useMessages";
import { PLUGIN_SITE_LINKS_URL } from "../../../lib/routes";
import type { ClosedPart, PluginSiteProps } from "../../../types/contract";

const DAYS = 7;

function named({ path, subtype, item }: ClosedPart["except"][number], t: Translate): string {
  return [
    path !== null && path !== "/" ? t("admin-plugin-site-path", { path }) : null,
    subtype === null ? null : t("admin-plugin-site-subtype", { subtype }),
    item === null ? null : t("admin-plugin-site-item", { item }),
  ]
    .filter((part) => part !== null)
    .join(", ");
}

/** What a rule closes, in words. */
function closes({ scope, except, not_found }: ClosedPart, t: Translate): string {
  return [
    named(scope, t) || t("admin-plugin-site-everything"),
    ...except.map((open) => t("admin-plugin-site-except", { what: named(open, t) || t("admin-plugin-site-start") })),
    ...(not_found ? [t("admin-plugin-site-not-found")] : []),
  ].join("; ");
}

function passes(part: ClosedPart, t: Translate): string {
  const ways = [
    t("admin-plugin-site-administrators"),
    ...part.roles.map((role) => t("admin-plugin-site-role", { role })),
    ...(part.password ? [t("admin-plugin-site-password")] : []),
    ...(part.stay === null ? [] : [part.stay === 0 ? t("admin-plugin-site-stay-browser") : t("admin-plugin-site-stay", { days: part.stay })]),
    ...(part.private_link ? [t("admin-plugin-site-link")] : []),
  ];
  const never = part.kept_out.map((role) => t("admin-plugin-site-kept-out", { role }));
  return [ways.join(", "), ...never].join("; ");
}

function PrivateLinks({ part }: { part: ClosedPart }) {
  const t = useT();
  const form = useAppForm({ plugin: part.plugin, rule: part.name, days: DAYS });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", PLUGIN_SITE_LINKS_URL, { preserveScroll: true });
  };
  const label = t("admin-plugin-site-links-of", { rule: part.name });
  return (
    <form className="filters" aria-label={label} onSubmit={onSubmit}>
      <Field id={`days-${part.plugin}-${part.name}`} label={t("admin-plugin-site-days")} errors={form.error("days")} required>
        {(control) => (
          <NumberInput
            {...control}
            min={1}
            max={365}
            value={form.data.days}
            onValueChange={(days) => {
              form.set("days", days ?? DAYS);
            }}
          />
        )}
      </Field>
      <Button type="submit" disabled={form.processing}>
        {t("admin-plugin-site-make")}
      </Button>
      <ConfirmAction
        label={t("admin-plugin-site-end")}
        title={label}
        message={t("admin-plugin-site-end-ask")}
        onConfirm={() => {
          router.delete(PLUGIN_SITE_LINKS_URL, { data: { plugin: part.plugin, rule: part.name }, preserveScroll: true });
        }}
      />
    </form>
  );
}

/** What plugins do to the whole site: what they close, and their short links. */
export default function PluginSite({ closed, held, links, link }: PluginSiteProps) {
  const t = useT();
  const plugin = t("admin-plugin-site-plugin");
  return (
    <>
      <PageHeader title={t("admin-plugin-site-title")} description={t("admin-plugin-site-help")} />
      {link !== null && (
        <Notice level="success" title={t("admin-plugin-site-made")}>
          <p>{t("admin-plugin-site-once")}</p>
          <p>
            <code>{link}</code>
          </p>
        </Notice>
      )}
      {held.map(({ plugin: id, reason }) => (
        <Notice key={id} level="warning" title={t("admin-plugin-site-held", { plugin: id })}>
          <p>{t("admin-plugin-site-held-help")}</p>
          <p>{reason}</p>
        </Notice>
      ))}
      {closed
        .filter((part) => part.unknown_roles.length > 0)
        .map((part) => (
          <Notice
            key={`${part.plugin}/${part.name}`}
            level="warning"
            title={t("admin-plugin-site-unknown-roles", { plugin: part.plugin, rule: part.name, roles: part.unknown_roles.join(", ") })}
          >
            <p>{t("admin-plugin-site-unknown-roles-help")}</p>
          </Notice>
        ))}
      <h2>{t("admin-plugin-site-closed")}</h2>
      <DataTable
        caption={t("admin-plugin-site-closed")}
        rows={closed}
        rowKey={(part) => `${part.plugin}/${part.name}`}
        empty={t("admin-plugin-site-none-closed")}
        columns={[
          { key: "plugin", header: plugin, render: (part) => part.plugin },
          { key: "what", header: t("admin-plugin-site-what"), render: (part) => closes(part, t) },
          { key: "when", header: t("admin-plugin-site-when"),
            render: (part) => (
              <>
                {part.scope.from !== null && <Time value={part.scope.from} />} – {part.scope.until !== null && <Time value={part.scope.until} />}
              </>
            ),
          },
          { key: "who", header: t("admin-plugin-site-who"), render: (part) => passes(part, t) },
          { key: "links", header: t("admin-plugin-site-links"), render: (part) => (part.private_link ? <PrivateLinks part={part} /> : null) },
        ]}
      />
      <h2>{t("admin-plugin-site-short")}</h2>
      <DataTable
        caption={t("admin-plugin-site-short")}
        rows={links}
        rowKey={(short) => short.path}
        empty={t("admin-plugin-site-none")}
        columns={[
          { key: "plugin", header: plugin, render: (short) => short.plugin },
          { key: "from", header: t("admin-plugin-site-from"), render: (short) => <code>{short.path}</code> },
          { key: "to", header: t("admin-plugin-site-to"), render: (short) => <code>{short.target}</code> },
          { key: "status", header: t("admin-plugin-site-status"), render: (short) => short.status },
        ]}
      />
    </>
  );
}
