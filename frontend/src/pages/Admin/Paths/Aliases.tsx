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
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { PATHS_REGENERATE_URL, PATHS_URL, REDIRECTS_URL, pathAliasUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { AliasRow, CollisionRow, LanguageRef, PathsAliasesProps, RegenerateStatus } from "../../../types/contract";

/** Milliseconds between two progress checks while a regeneration runs. */
export const POLL_INTERVAL = 2000;

const STATE_LABELS: Record<RegenerateStatus["state"], string> = {
  queued: messageId("admin-paths-state-queued"),
  running: messageId("admin-paths-state-running"),
  done: messageId("admin-paths-state-done"),
  failed: messageId("admin-paths-state-failed"),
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

/** The value of one subtype in the regeneration's choice: `<entity type>:<subtype>`. */
export function scopeValue(subtype: { entity_type: string; name: string }): string {
  return `${subtype.entity_type}:${subtype.name}`;
}

/** The regeneration's request for a choice (`""`: everything). */
export function scopePayload(value: string): { entity_type: string; subtype: string } {
  const at = value.indexOf(":");
  return at < 0 ? { entity_type: "", subtype: "" } : { entity_type: value.slice(0, at), subtype: value.slice(at + 1) };
}

function Progress({ regenerate, subtypes }: { regenerate: RegenerateStatus; subtypes: PathsAliasesProps["subtypes"] }) {
  const t = useT();
  const entityType = regenerate.entity_type ?? "content";
  const scope =
    regenerate.subtype === null
      ? t("admin-paths-all-types")
      : (subtypes.find((subtype) => subtype.entity_type === entityType && subtype.name === regenerate.subtype)?.label ?? regenerate.subtype);
  return (
    <section className="card" aria-labelledby="regenerate-progress-title">
      <h3 id="regenerate-progress-title">{t("admin-paths-regeneration", { scope })}</h3>
      <p role="status">
        {t("admin-paths-progress", { state: t(STATE_LABELS[regenerate.state]), done: regenerate.done, total: regenerate.total, changed: regenerate.changed })}
      </p>
      <progress aria-label={t("admin-paths-progress-label")} max={Math.max(regenerate.total, 1)} value={regenerate.state === "done" ? Math.max(regenerate.total, 1) : regenerate.done} />
      {regenerate.error !== null && <p className="field__error">{regenerate.error}</p>}
    </section>
  );
}

function RegenerateForm({ subtypes, busy }: { subtypes: PathsAliasesProps["subtypes"]; busy: boolean }) {
  const t = useT();
  const form = useAppForm<{ subtype: string }>({ subtype: "" });
  form.transform((data) => scopePayload(data.subtype));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", PATHS_REGENERATE_URL);
  };
  return (
    <form className="filters" aria-label={t("admin-paths-regenerate")} onSubmit={onSubmit}>
      <Field
        id="regenerate-subtype"
        label={t("admin-paths-regenerate-of")}
        description={t("admin-paths-regenerate-help")}
        errors={form.error("subtype")}
      >
        {(control) => (
          <Select
            {...control}
            value={form.data.subtype}
            onValueChange={(subtype) => {
              form.set("subtype", subtype);
            }}
            placeholder={t("admin-paths-all-types-option")}
            options={subtypes.map((subtype) => ({
              value: scopeValue(subtype),
              label: subtype.entity_type === "term" ? t("admin-paths-term-set-option", { label: subtype.label }) : subtype.label,
            }))}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" disabled={form.processing || busy}>
          {t("admin-paths-regenerate")}
        </Button>
      </div>
    </form>
  );
}

function PathEditor({ row, onDone }: { row: AliasRow; onDone: () => void }) {
  const t = useT();
  const form = useAppForm<{ path: string }>({ path: row.path });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", pathAliasUrl(row.id), { preserveState: "errors", onSuccess: onDone });
  };
  return (
    <form className="filters" aria-label={t("admin-paths-edit-address", { path: row.path })} onSubmit={onSubmit}>
      <Field id={`alias-${row.id}`} label={t("admin-paths-address")} errors={form.error("path")}>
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
          {t("common-save")}
        </Button>
        <Button onClick={onDone}>{t("common-cancel")}</Button>
      </div>
    </form>
  );
}

/** The title of an item at an address, in its language, with a link where the user may edit it. */
function ItemName({ title, editUrl, language }: { title: string | null; editUrl: string | null; language: LanguageRef | null }) {
  const t = useT();
  const name =
    title === null ? (
      t("admin-paths-unseen-item")
    ) : (
      <span lang={language?.code} dir={language?.dir}>
        {title}
      </span>
    );
  return (
    <>
      {editUrl === null ? name : <Link href={editUrl}>{name}</Link>}
      {language !== null && (
        <>
          {" "}
          <Badge tone="neutral">{language.name}</Badge>
        </>
      )}
    </>
  );
}

/** Addresses that name more than one item: each with what holds it, to give one another address. */
function Collisions({ collisions, canRedirect }: { collisions: CollisionRow[]; canRedirect: boolean }) {
  const t = useT();
  return (
    <section className="card" aria-labelledby="path-collisions-title">
      <h3 id="path-collisions-title">{t("admin-paths-collisions")}</h3>
      <p>{t("admin-paths-collisions-help")}</p>
      <ul>
        {collisions.map((collision) => (
          <li key={collision.path}>
            <Link href={buildUrl(PATHS_URL, { q: collision.path })}>
              <code>{collision.path}</code>
            </Link>
            <ul>
              {collision.held.map((held, index) => (
                <li key={index}>
                  {held.entity_type === null ? (
                    canRedirect ? (
                      <Link href={buildUrl(REDIRECTS_URL, { q: collision.path })}>{t("admin-paths-collision-redirect")}</Link>
                    ) : (
                      t("admin-paths-collision-redirect")
                    )
                  ) : (
                    <ItemName title={held.title} editUrl={held.edit_url} language={held.language} />
                  )}
                </li>
              ))}
            </ul>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** The addresses of content items: search, edit by hand, delete, and regenerate from the patterns. */
export default function PathsAliases({ aliases, filters, subtypes, regenerate, collisions, can_redirect }: PathsAliasesProps) {
  const t = useT();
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
      <PageHeader title={t("admin-paths-title")} description={t("admin-paths-description")} />
      <PathsNav current={PATHS_URL} />
      {collisions.length > 0 && <Collisions collisions={collisions} canRedirect={can_redirect} />}
      <RegenerateForm subtypes={subtypes} busy={busy} />
      {regenerate !== null && <Progress regenerate={regenerate} subtypes={subtypes} />}
      <form className="filters" role="search" aria-label={t("admin-paths-search")} onSubmit={onSearch}>
        <Field id="aliases-q" label={t("admin-paths-search-label")}>
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-search")}</Button>
          {filters.q !== "" && (
            <Link href={PATHS_URL} className="btn btn--ghost">
              {t("admin-paths-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<AliasRow>
        caption={t("admin-paths-title")}
        rows={aliases.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? t("admin-paths-empty") : t("admin-paths-empty-search")}
        columns={[
          {
            key: "path",
            header: t("admin-paths-address"),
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
            header: t("admin-paths-content"),
            render: (row) => <ItemName title={row.title} editUrl={row.edit_url} language={row.language} />,
          },
          {
            key: "kind",
            header: t("admin-paths-set"),
            render: (row) => <Badge tone={row.manual ? "info" : "neutral"}>{row.manual ? t("admin-paths-manual") : t("admin-paths-generated")}</Badge>,
          },
          { key: "updated", header: t("admin-paths-changed"), render: (row) => <Time value={row.updated_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Button
                  aria-label={t("admin-paths-edit-address", { path: row.path })}
                  disabled={editing === row.id}
                  onClick={() => {
                    setEditing(row.id);
                  }}
                >
                  {t("common-edit")}
                </Button>
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-paths-delete", { path: row.path })}
                  title={t("admin-paths-delete-title", { path: row.path })}
                  message={t("admin-paths-delete-message")}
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
