import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { AUDIT_URL, auditUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { AuditEntry, AuditIndexProps } from "../../../types/contract";

const ACTION_LABELS: Record<string, string> = {
  "user.": messageId("admin-audit-action-user"),
  "role.": messageId("admin-audit-action-role"),
  "config.": messageId("admin-audit-action-config"),
  "plugin.": messageId("admin-audit-action-plugin"),
  "subtype.": messageId("admin-audit-action-subtype"),
  "job.": messageId("admin-audit-action-job"),
  "cache.": messageId("admin-audit-action-cache"),
  "agent.": messageId("admin-audit-action-agent"),
  "approval.": messageId("admin-audit-action-approval"),
  "audit.": messageId("admin-audit-action-audit"),
};

/** The audit log of authority changes: who changed what, from where. */
export default function AuditIndex({ entries, filters, actions, sources, chain }: AuditIndexProps) {
  const t = useT();
  const [action, setAction] = useState(filters.action);
  const [source, setSource] = useState(filters.source);
  const [q, setQ] = useState(filters.q);
  const filtered = filters.action !== "" || filters.source !== "" || filters.q !== "";
  const actionLabel = (value: string) => {
    const id = ACTION_LABELS[value];
    return id === undefined ? value : t(id);
  };
  const onFilter = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(AUDIT_URL, { action, source, q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title={t("admin-audit-title")} />
      {chain.intact ? (
        <Notice level="success" title={t("admin-audit-intact")}>
          <p>
            {t("admin-audit-verified", { count: chain.records })}
            {chain.unchained > 0 ? ` ${t("admin-audit-unchained", { count: chain.unchained })}` : ""}.
            {chain.head_hash !== null && (
              <>
                {" "}
                {t("admin-audit-head", { seq: chain.head_seq ?? 0 })} <code>{chain.head_hash.slice(0, 16)}…</code>
              </>
            )}
          </p>
        </Notice>
      ) : (
        <Notice level="error" title={t("admin-audit-tampered")}>
          <p>{chain.problem}</p>
        </Notice>
      )}
      <form className="filters" role="search" aria-label={t("admin-audit-filter-label")} onSubmit={onFilter}>
        <Field id="audit-action" label={t("admin-audit-change")}>
          {(control) => (
            <Select
              {...control}
              value={action}
              onValueChange={setAction}
              placeholder={t("admin-audit-every-change")}
              options={actions.map((value) => ({ value, label: actionLabel(value) }))}
            />
          )}
        </Field>
        <Field id="audit-source" label={t("admin-audit-made-from")}>
          {(control) => (
            <Select
              {...control}
              value={source}
              onValueChange={setSource}
              placeholder={t("admin-audit-anywhere")}
              options={sources.map((value) => ({ value, label: value }))}
            />
          )}
        </Field>
        <Field id="audit-q" label={t("admin-audit-who-or-what")}>
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-filter")}</Button>
          {filtered && (
            <Link href={AUDIT_URL} className="btn btn--ghost">
              {t("admin-jobs-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<AuditEntry>
        caption={t("admin-audit-recorded")}
        rows={entries.items}
        rowKey={(row) => row.id}
        empty={filtered ? t("admin-audit-no-match") : t("admin-audit-empty")}
        columns={[
          {
            key: "at",
            header: t("admin-events-when"),
            rowHeader: true,
            render: (row) => (
              <Link href={auditUrl(row.id)}>
                <Time value={row.at} />
              </Link>
            ),
          },
          {
            key: "actor",
            header: t("admin-audit-who"),
            render: (row) => (
              <>
                {row.actor_name} <Badge tone="neutral">{row.actor_kind}</Badge>
              </>
            ),
          },
          {
            key: "source",
            header: t("admin-audit-from"),
            render: (row) => (
              <>
                {row.source}
                {row.ip !== null && <> · {row.ip}</>}
                {row.session !== null && (
                  <>
                    {" "}
                    · {t("admin-audit-session")} <code>{row.session}</code>
                  </>
                )}
              </>
            ),
          },
          { key: "action", header: t("admin-audit-change"), render: (row) => <code>{row.action}</code> },
          {
            key: "target",
            header: t("admin-audit-of"),
            render: (row) => (row.redacted ? <Badge tone="neutral">{t("admin-audit-hidden")}</Badge> : row.target),
          },
          {
            key: "summary",
            header: t("admin-events-details"),
            render: (row) =>
              row.redacted ? (
                t("admin-audit-hidden-detail")
              ) : (
                <details>
                  <summary>{t("common-show")}</summary>
                  <pre className="audit__summary">{JSON.stringify(row.summary, null, 2)}</pre>
                </details>
              ),
          },
        ]}
      />
      <Pagination total={entries.total} limit={entries.limit} offset={entries.offset} path={AUDIT_URL} query={filters} />
    </>
  );
}
