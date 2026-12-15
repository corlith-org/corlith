import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { AUDIT_URL } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { AuditEntry, AuditIndexProps } from "../../../types/contract";

const ACTION_LABELS: Record<string, string> = {
  "user.": "Accounts",
  "role.": "Roles and permissions",
  "config.": "Configuration",
  "plugin.": "Plugins and publisher keys",
  "bundle.": "Content structure",
  "job.": "Background jobs",
  "cache.": "Caches",
};

/** The audit log of authority changes: who changed what, from where. */
export default function AuditIndex({ entries, filters, actions, sources, chain }: AuditIndexProps) {
  const [action, setAction] = useState(filters.action);
  const [source, setSource] = useState(filters.source);
  const [q, setQ] = useState(filters.q);
  const filtered = filters.action !== "" || filters.source !== "" || filters.q !== "";
  const onFilter = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(AUDIT_URL, { action, source, q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title="Audit log" />
      {chain.intact ? (
        <Notice level="success" title="The audit log is intact">
          <p>
            {chain.records} chained record{chain.records === 1 ? "" : "s"} verified
            {chain.unchained > 0 ? ` (${chain.unchained} written before the chain existed)` : ""}.
            {chain.head_hash !== null && (
              <>
                {" "}
                Head: record {chain.head_seq}, <code>{chain.head_hash.slice(0, 16)}…</code>
              </>
            )}
          </p>
        </Notice>
      ) : (
        <Notice level="error" title="The audit log was tampered with">
          <p>{chain.problem}</p>
        </Notice>
      )}
      <form className="filters" role="search" aria-label="Filter the audit log" onSubmit={onFilter}>
        <Field id="audit-action" label="Change">
          {(control) => (
            <Select
              {...control}
              value={action}
              onValueChange={setAction}
              placeholder="Every change"
              options={actions.map((value) => ({ value, label: ACTION_LABELS[value] ?? value }))}
            />
          )}
        </Field>
        <Field id="audit-source" label="Made from">
          {(control) => (
            <Select
              {...control}
              value={source}
              onValueChange={setSource}
              placeholder="Anywhere"
              options={sources.map((value) => ({ value, label: value }))}
            />
          )}
        </Field>
        <Field id="audit-q" label="Who or what">
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">Filter</Button>
          {filtered && (
            <Link href={AUDIT_URL} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<AuditEntry>
        caption="Recorded changes"
        rows={entries.items}
        rowKey={(row) => row.id}
        empty={filtered ? "No recorded change matches these filters." : "No changes recorded yet."}
        columns={[
          { key: "at", header: "When", rowHeader: true, render: (row) => <Time value={row.at} /> },
          {
            key: "actor",
            header: "Who",
            render: (row) => (
              <>
                {row.actor_name} <Badge tone="neutral">{row.actor_kind}</Badge>
              </>
            ),
          },
          {
            key: "source",
            header: "From",
            render: (row) => (
              <>
                {row.source}
                {row.ip !== null && <> · {row.ip}</>}
                {row.session !== null && (
                  <>
                    {" "}
                    · session <code>{row.session}</code>
                  </>
                )}
              </>
            ),
          },
          { key: "action", header: "Change", render: (row) => <code>{row.action}</code> },
          { key: "target", header: "Of", render: (row) => row.target },
          {
            key: "summary",
            header: "Details",
            render: (row) => (
              <details>
                <summary>Show</summary>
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
