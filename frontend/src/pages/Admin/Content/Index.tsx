import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { Can } from "../../../components/Can";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { PublishedBadge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { humanize } from "../../../lib/format";
import { contentUrl, newContentUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { ContentIndexProps, EntitySummary } from "../../../types/contract";

const STATUS_OPTIONS = [
  { value: "published", label: messageId("common-published") },
  { value: "unpublished", label: messageId("common-unpublished") },
];

export default function ContentIndex({ entity_type, subtypes, items, filters, stages = [] }: ContentIndexProps) {
  const t = useT();
  const [draft, setDraft] = useState({ ...filters, text: filters.text ?? "" });
  const path = contentUrl(entity_type);
  const subtypeLabel = (name: string) => subtypes.find((subtype) => subtype.name === name)?.label ?? name;
  const applyFilters = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(path, draft), {}, { preserveState: true });
  };
  const hasFilters =
    filters.subtype !== "" ||
    filters.status !== "" ||
    filters.q !== "" ||
    (filters.stage ?? "") !== "" ||
    (filters.text ?? "") !== "";
  return (
    <>
      <PageHeader
        title={humanize(entity_type)}
        actions={subtypes.map((subtype) => (
          <Can key={subtype.name} permission={`${entity_type}.${subtype.name}.create`}>
            <ButtonLink variant="primary" href={newContentUrl(entity_type, subtype.name)}>
              {t("admin-content-add", { type: subtype.label })}
            </ButtonLink>
          </Can>
        ))}
      />
      <form className="filters" role="search" aria-label={t("admin-content-filter")} onSubmit={applyFilters}>
        <Field id="filter-q" label={t("admin-content-search-titles")}>
          {(control) => (
            <TextInput
              {...control}
              type="search"
              value={draft.q}
              onValueChange={(q) => {
                setDraft({ ...draft, q });
              }}
            />
          )}
        </Field>
        <Field id="filter-text" label={t("admin-content-search-text")} description={t("admin-content-search-text-description")}>
          {(control) => (
            <TextInput
              {...control}
              type="search"
              value={draft.text}
              onValueChange={(text) => {
                setDraft({ ...draft, text });
              }}
            />
          )}
        </Field>
        <Field id="filter-subtype" label={t("common-type")}>
          {(control) => (
            <Select
              {...control}
              value={draft.subtype}
              placeholder={t("admin-content-all-types")}
              options={subtypes.map((subtype) => ({ value: subtype.name, label: subtype.label }))}
              onValueChange={(subtype) => {
                setDraft({ ...draft, subtype });
              }}
            />
          )}
        </Field>
        <Field id="filter-status" label={t("common-status")}>
          {(control) => (
            <Select
              {...control}
              value={draft.status}
              placeholder={t("admin-content-any-status")}
              options={STATUS_OPTIONS.map((option) => ({ ...option, label: t(option.label) }))}
              onValueChange={(status) => {
                setDraft({ ...draft, status });
              }}
            />
          )}
        </Field>
        {stages.length > 0 && (
          <Field id="filter-stage" label={t("admin-content-stage")}>
            {(control) => (
              <Select
                {...control}
                value={draft.stage ?? ""}
                placeholder={t("admin-content-any-stage")}
                options={stages.map((stage) => ({ value: stage.name, label: stage.label }))}
                onValueChange={(stage) => {
                  setDraft({ ...draft, stage });
                }}
              />
            )}
          </Field>
        )}
        <div className="filters__actions">
          <Button type="submit">{t("common-filter")}</Button>
          {hasFilters && (
            <Link href={path} className="btn btn--ghost">
              {t("admin-content-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<EntitySummary>
        caption={t("admin-content-items-caption", { type: humanize(entity_type) })}
        rows={items.items}
        rowKey={(row) => row.id}
        empty={hasFilters ? t("admin-content-empty-filtered") : t("admin-content-empty")}
        columns={[
          {
            key: "title",
            header: t("common-title"),
            rowHeader: true,
            render: (row) => <Link href={contentUrl(entity_type, row.id, "edit")}>{row.title}</Link>,
          },
          { key: "subtype", header: t("common-type"), render: (row) => subtypeLabel(row.subtype) },
          { key: "status", header: t("common-status"), render: (row) => <PublishedBadge published={row.published} /> },
          { key: "owner", header: t("admin-content-author"), render: (row) => row.owner ?? "—" },
          { key: "updated", header: t("admin-content-updated"), render: (row) => <Time value={row.updated_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Link href={contentUrl(entity_type, row.id, "revisions")} aria-label={t("admin-content-revisions-of", { title: row.title })}>
                  {t("common-revisions")}
                </Link>
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-content-delete-aria", { title: row.title })}
                  title={t("admin-content-delete-title", { title: row.title })}
                  message={t("admin-content-delete-message")}
                  onConfirm={() => {
                    router.delete(contentUrl(entity_type, row.id), { preserveScroll: true });
                  }}
                />
              </>
            ),
          },
        ]}
      />
      <Pagination total={items.total} limit={items.limit} offset={items.offset} path={path} query={filters} />
    </>
  );
}
