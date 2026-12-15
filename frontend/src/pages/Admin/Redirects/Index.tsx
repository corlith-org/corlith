import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { NumberInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { REDIRECTS_PRUNE_URL, REDIRECTS_URL, redirectUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { RedirectPayload, RedirectRow, RedirectsIndexProps } from "../../../types/contract";

const DEFAULT_STATUS = 301;
const DEFAULT_UNUSED_DAYS = 365;

interface RedirectFormProps {
  idPrefix: string;
  label: string;
  initial: RedirectPayload;
  method: "post" | "put";
  url: string;
  submitLabel: string;
  statuses: number[];
  canExternal: boolean;
  /** Called after a successful save (and on Cancel when `cancellable`). */
  onDone?: () => void;
  cancellable?: boolean;
}

function RedirectForm({ idPrefix, label, initial, method, url, submitLabel, statuses, canExternal, onDone, cancellable = false }: RedirectFormProps) {
  const form = useAppForm<RedirectPayload>(initial);
  // Errors are keyed by field name on every form of the page: show them under the one submitted.
  const [submitted, setSubmitted] = useState(false);
  const errors = (name: keyof RedirectPayload) => (submitted ? form.error(name) : []);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSubmitted(true);
    form.submit(method, url, {
      preserveState: "errors",
      onSuccess: () => {
        form.update(() => initial);
        setSubmitted(false);
        onDone?.();
      },
    });
  };
  return (
    <form className="filters" aria-label={label} onSubmit={onSubmit}>
      <Field id={`${idPrefix}-source`} label="Old address" description="A path on this site, like /old-page." errors={errors("source")} required>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.source}
            onValueChange={(source) => {
              form.set("source", source);
            }}
          />
        )}
      </Field>
      <Field
        id={`${idPrefix}-target`}
        label="Goes to"
        description={
          canExternal
            ? "A path on this site, or an http(s) address elsewhere."
            : "A path on this site. An address elsewhere needs the restricted permission to create redirects to other sites."
        }
        errors={errors("target")}
        required
      >
        {(control) => (
          <TextInput
            {...control}
            value={form.data.target}
            onValueChange={(target) => {
              form.set("target", target);
            }}
          />
        )}
      </Field>
      <Field id={`${idPrefix}-status`} label="Status" errors={errors("status")}>
        {(control) => (
          <Select
            {...control}
            value={String(form.data.status)}
            options={statuses.map((status) => ({ value: String(status), label: String(status) }))}
            onValueChange={(status) => {
              form.set("status", Number(status));
            }}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {submitLabel}
        </Button>
        {cancellable && <Button onClick={onDone}>Cancel</Button>}
      </div>
    </form>
  );
}

function PruneForm() {
  const form = useAppForm<{ unused_days: number }>({ unused_days: DEFAULT_UNUSED_DAYS });
  return (
    <form
      className="filters"
      aria-label="Delete unused automatic redirects"
      onSubmit={(event) => {
        event.preventDefault();
      }}
    >
      <Field
        id="prune-days"
        label="Unused for at least (days)"
        description="Only redirects made automatically, and not used for that long, are deleted."
        errors={form.error("unused_days")}
      >
        {(control) => (
          <NumberInput
            {...control}
            integer
            value={form.data.unused_days}
            onValueChange={(days) => {
              form.set("unused_days", days ?? 0);
            }}
          />
        )}
      </Field>
      <div className="filters__actions">
        <ConfirmAction
          label="Delete unused…"
          ariaLabel="Delete unused automatic redirects"
          title="Delete unused automatic redirects?"
          message={`Every automatic redirect that has not been used for ${String(form.data.unused_days)} days is deleted for good.`}
          confirmLabel="Delete"
          onConfirm={() => {
            form.submit("post", REDIRECTS_PRUNE_URL);
          }}
        />
      </div>
    </form>
  );
}

/** Redirects from old addresses: search, create, edit, delete and prune. */
export default function RedirectsIndex({ redirects, filters, statuses, can_external }: RedirectsIndexProps) {
  const [q, setQ] = useState(filters.q);
  const [editing, setEditing] = useState<string | null>(null);
  const onSearch = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(REDIRECTS_URL, { q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title="Redirects" description="Send visitors from an old address to a new one. Changing an address also makes a redirect on its own." />
      <PathsNav current={REDIRECTS_URL} />
      <h2>Add a redirect</h2>
      <RedirectForm
        idPrefix="new-redirect"
        label="Add a redirect"
        initial={{ source: "", target: "", status: statuses.includes(DEFAULT_STATUS) ? DEFAULT_STATUS : (statuses[0] ?? DEFAULT_STATUS) }}
        method="post"
        url={REDIRECTS_URL}
        submitLabel="Add redirect"
        statuses={statuses}
        canExternal={can_external}
      />
      <h2>Redirects</h2>
      <form className="filters" role="search" aria-label="Search the redirects" onSubmit={onSearch}>
        <Field id="redirects-q" label="Search addresses">
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">Search</Button>
          {filters.q !== "" && (
            <Link href={REDIRECTS_URL} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<RedirectRow>
        caption="Redirects"
        rows={redirects.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? "No redirects yet." : "No redirect matches this search."}
        columns={[
          {
            key: "source",
            header: "Old address",
            rowHeader: true,
            render: (row) =>
              editing === row.id ? (
                <RedirectForm
                  idPrefix={`redirect-${row.id}`}
                  label={`Edit the redirect from ${row.source}`}
                  initial={{ source: row.source, target: row.target, status: row.status }}
                  method="put"
                  url={redirectUrl(row.id)}
                  submitLabel="Save"
                  statuses={statuses}
                  canExternal={can_external}
                  cancellable
                  onDone={() => {
                    setEditing(null);
                  }}
                />
              ) : (
                <code>{row.source}</code>
              ),
          },
          { key: "target", header: "Goes to", render: (row) => <code>{row.target}</code> },
          { key: "kind", header: "Kind", render: (row) => row.target_kind },
          { key: "status", header: "Status", render: (row) => row.status },
          {
            key: "origin",
            header: "Made",
            render: (row) => <Badge tone={row.automatic ? "neutral" : "info"}>{row.automatic ? "Automatic" : "By hand"}</Badge>,
          },
          { key: "hits", header: "Hits", render: (row) => row.hits },
          {
            key: "last",
            header: "Last used",
            render: (row) => (row.last_used_at === null ? "Never" : <Time value={row.last_used_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Button
                  aria-label={`Edit the redirect from ${row.source}`}
                  disabled={editing === row.id}
                  onClick={() => {
                    setEditing(row.id);
                  }}
                >
                  Edit
                </Button>
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete the redirect from ${row.source}`}
                  title={`Delete the redirect from ${row.source}?`}
                  message="Visitors who use the old address will get a not found page."
                  onConfirm={() => {
                    router.delete(redirectUrl(row.id), { preserveScroll: true });
                  }}
                />
              </>
            ),
          },
        ]}
      />
      <Pagination total={redirects.total} limit={redirects.limit} offset={redirects.offset} path={REDIRECTS_URL} query={{ q: filters.q }} />
      <h2>Clean up</h2>
      <PruneForm />
    </>
  );
}
