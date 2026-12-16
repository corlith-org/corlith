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
import { useT } from "../../../hooks/useMessages";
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
  const t = useT();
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
      <Field id={`${idPrefix}-source`} label={t("admin-redirects-old")} description={t("admin-redirects-old-help")} errors={errors("source")} required>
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
        label={t("admin-redirects-goes-to")}
        description={canExternal ? t("admin-redirects-goes-to-external") : t("admin-redirects-goes-to-local")}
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
      <Field id={`${idPrefix}-status`} label={t("common-status")} errors={errors("status")}>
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
        {cancellable && <Button onClick={onDone}>{t("common-cancel")}</Button>}
      </div>
    </form>
  );
}

function PruneForm() {
  const t = useT();
  const form = useAppForm<{ unused_days: number }>({ unused_days: DEFAULT_UNUSED_DAYS });
  return (
    <form
      className="filters"
      aria-label={t("admin-redirects-prune")}
      onSubmit={(event) => {
        event.preventDefault();
      }}
    >
      <Field
        id="prune-days"
        label={t("admin-redirects-unused")}
        description={t("admin-redirects-unused-help")}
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
          label={t("admin-redirects-prune-button")}
          ariaLabel={t("admin-redirects-prune")}
          title={t("admin-redirects-prune-title")}
          message={t("admin-redirects-prune-message", { days: form.data.unused_days })}
          confirmLabel={t("common-delete")}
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
  const t = useT();
  const [q, setQ] = useState(filters.q);
  const [editing, setEditing] = useState<string | null>(null);
  const onSearch = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(REDIRECTS_URL, { q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title={t("admin-redirects-title")} description={t("admin-redirects-description")} />
      <PathsNav current={REDIRECTS_URL} />
      <h2>{t("admin-redirects-add")}</h2>
      <RedirectForm
        idPrefix="new-redirect"
        label={t("admin-redirects-add")}
        initial={{ source: "", target: "", status: statuses.includes(DEFAULT_STATUS) ? DEFAULT_STATUS : (statuses[0] ?? DEFAULT_STATUS) }}
        method="post"
        url={REDIRECTS_URL}
        submitLabel={t("admin-redirects-add-button")}
        statuses={statuses}
        canExternal={can_external}
      />
      <h2>{t("admin-redirects-title")}</h2>
      <form className="filters" role="search" aria-label={t("admin-redirects-search")} onSubmit={onSearch}>
        <Field id="redirects-q" label={t("admin-redirects-search-label")}>
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-search")}</Button>
          {filters.q !== "" && (
            <Link href={REDIRECTS_URL} className="btn btn--ghost">
              {t("admin-redirects-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<RedirectRow>
        caption={t("admin-redirects-title")}
        rows={redirects.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? t("admin-redirects-empty") : t("admin-redirects-empty-search")}
        columns={[
          {
            key: "source",
            header: t("admin-redirects-old"),
            rowHeader: true,
            render: (row) =>
              editing === row.id ? (
                <RedirectForm
                  idPrefix={`redirect-${row.id}`}
                  label={t("admin-redirects-edit", { source: row.source })}
                  initial={{ source: row.source, target: row.target, status: row.status }}
                  method="put"
                  url={redirectUrl(row.id)}
                  submitLabel={t("common-save")}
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
          { key: "target", header: t("admin-redirects-goes-to"), render: (row) => <code>{row.target}</code> },
          { key: "kind", header: t("admin-redirects-kind"), render: (row) => row.target_kind },
          { key: "status", header: t("common-status"), render: (row) => row.status },
          {
            key: "origin",
            header: t("admin-redirects-made"),
            render: (row) => <Badge tone={row.automatic ? "neutral" : "info"}>{row.automatic ? t("admin-redirects-automatic") : t("admin-redirects-by-hand")}</Badge>,
          },
          { key: "hits", header: t("admin-redirects-hits"), render: (row) => row.hits },
          {
            key: "last",
            header: t("admin-redirects-last-used"),
            render: (row) => (row.last_used_at === null ? t("admin-redirects-never") : <Time value={row.last_used_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Button
                  aria-label={t("admin-redirects-edit", { source: row.source })}
                  disabled={editing === row.id}
                  onClick={() => {
                    setEditing(row.id);
                  }}
                >
                  {t("common-edit")}
                </Button>
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-redirects-delete", { source: row.source })}
                  title={t("admin-redirects-delete-title", { source: row.source })}
                  message={t("admin-redirects-delete-message")}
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
      <h2>{t("admin-redirects-clean-up")}</h2>
      <PruneForm />
    </>
  );
}
