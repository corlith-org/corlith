import { Link, router } from "@inertiajs/react";
import { useEffect, useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { PATHS_REGENERATE_URL, PATHS_URL, pathAliasUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { AliasRow, PathsAliasesProps, RegenerateStatus } from "../../../types/contract";

/** Milliseconds between two progress checks while a regeneration runs. */
export const POLL_INTERVAL = 2000;

const STATE_LABELS: Record<RegenerateStatus["state"], string> = {
  queued: "Waiting to start",
  running: "Running",
  done: "Finished",
  failed: "Failed",
};

function useProgressPolling(regenerate: RegenerateStatus | null) {
  const active = regenerate?.state === "queued" || regenerate?.state === "running";
  useEffect(() => {
    if (!active) {
      return;
    }
    const timer = setInterval(() => {
      router.reload({ only: ["regenerate"] });
    }, POLL_INTERVAL);
    return () => {
      clearInterval(timer);
    };
  }, [active]);
}

function Progress({ regenerate, bundles }: { regenerate: RegenerateStatus; bundles: PathsAliasesProps["bundles"] }) {
  const scope =
    regenerate.bundle === null ? "all content types" : (bundles.find((bundle) => bundle.name === regenerate.bundle)?.label ?? regenerate.bundle);
  return (
    <section className="card" aria-labelledby="regenerate-progress-title">
      <h3 id="regenerate-progress-title">Regeneration of {scope}</h3>
      <p role="status">
        {STATE_LABELS[regenerate.state]}: {regenerate.done} of {regenerate.total} items checked, {regenerate.changed} changed.
      </p>
      <progress aria-label="Regeneration progress" max={Math.max(regenerate.total, 1)} value={regenerate.state === "done" ? Math.max(regenerate.total, 1) : regenerate.done} />
      {regenerate.error !== null && <p className="field__error">{regenerate.error}</p>}
    </section>
  );
}

function RegenerateForm({ bundles, busy }: { bundles: PathsAliasesProps["bundles"]; busy: boolean }) {
  const form = useAppForm<{ bundle: string }>({ bundle: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", PATHS_REGENERATE_URL);
  };
  return (
    <form className="filters" aria-label="Regenerate aliases" onSubmit={onSubmit}>
      <Field
        id="regenerate-bundle"
        label="Regenerate aliases of"
        description="Rewrites the generated aliases from the patterns. Aliases set by hand are kept; old addresses redirect."
        errors={form.error("bundle")}
      >
        {(control) => (
          <Select
            {...control}
            value={form.data.bundle}
            onValueChange={(bundle) => {
              form.set("bundle", bundle);
            }}
            placeholder="All content types"
            options={bundles.map((bundle) => ({ value: bundle.name, label: bundle.label }))}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" disabled={form.processing || busy}>
          Regenerate aliases
        </Button>
      </div>
    </form>
  );
}

function PathEditor({ row, onDone }: { row: AliasRow; onDone: () => void }) {
  const form = useAppForm<{ path: string }>({ path: row.path });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", pathAliasUrl(row.id), { preserveState: "errors", onSuccess: onDone });
  };
  return (
    <form className="filters" aria-label={`Edit the address ${row.path}`} onSubmit={onSubmit}>
      <Field id={`alias-${row.id}`} label="Address" errors={form.error("path")}>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.path}
            onValueChange={(path) => {
              form.set("path", path);
            }}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          Save
        </Button>
        <Button onClick={onDone}>Cancel</Button>
      </div>
    </form>
  );
}

/** The addresses of content items: search, edit by hand, delete, and regenerate from the patterns. */
export default function PathsAliases({ aliases, filters, bundles, regenerate }: PathsAliasesProps) {
  const [q, setQ] = useState(filters.q);
  const [editing, setEditing] = useState<string | null>(null);
  useProgressPolling(regenerate);
  const busy = regenerate?.state === "queued" || regenerate?.state === "running";
  const onSearch = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(PATHS_URL, { q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title="Addresses" description="The addresses (aliases) content is reached at, how they are generated and what happens to old ones." />
      <PathsNav current={PATHS_URL} />
      <RegenerateForm bundles={bundles} busy={busy} />
      {regenerate !== null && <Progress regenerate={regenerate} bundles={bundles} />}
      <form className="filters" role="search" aria-label="Search the addresses" onSubmit={onSearch}>
        <Field id="aliases-q" label="Search addresses and titles">
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">Search</Button>
          {filters.q !== "" && (
            <Link href={PATHS_URL} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<AliasRow>
        caption="Addresses"
        rows={aliases.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? "No content has an address yet." : "No address matches this search."}
        columns={[
          {
            key: "path",
            header: "Address",
            rowHeader: true,
            render: (row) =>
              editing === row.id ? (
                <PathEditor
                  row={row}
                  onDone={() => {
                    setEditing(null);
                  }}
                />
              ) : (
                <code>{row.path}</code>
              ),
          },
          {
            key: "item",
            header: "Content",
            render: (row) =>
              row.title === null ? (
                "(deleted item)"
              ) : row.edit_url === null ? (
                row.title
              ) : (
                <Link href={row.edit_url}>{row.title}</Link>
              ),
          },
          {
            key: "kind",
            header: "Set",
            render: (row) => <Badge tone={row.manual ? "info" : "neutral"}>{row.manual ? "Manual" : "Generated"}</Badge>,
          },
          { key: "updated", header: "Changed", render: (row) => <Time value={row.updated_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Button
                  aria-label={`Edit the address ${row.path}`}
                  disabled={editing === row.id}
                  onClick={() => {
                    setEditing(row.id);
                  }}
                >
                  Edit
                </Button>
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete the address ${row.path}`}
                  title={`Delete the address ${row.path}?`}
                  message="The address then redirects to the content, so links to it keep working."
                  onConfirm={() => {
                    router.delete(pathAliasUrl(row.id), { preserveScroll: true });
                  }}
                />
              </>
            ),
          },
        ]}
      />
      <Pagination total={aliases.total} limit={aliases.limit} offset={aliases.offset} path={PATHS_URL} query={{ q: filters.q }} />
    </>
  );
}
