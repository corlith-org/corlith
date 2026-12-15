import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { Can } from "../../../components/Can";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { PublishedBadge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { humanize } from "../../../lib/format";
import { contentUrl, newContentUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { ContentIndexProps, EntitySummary } from "../../../types/contract";

const STATUS_OPTIONS = [
  { value: "published", label: "Published" },
  { value: "unpublished", label: "Unpublished" },
];

export default function ContentIndex({ entity_type, bundles, items, filters, stages = [] }: ContentIndexProps) {
  const [draft, setDraft] = useState({ ...filters, text: filters.text ?? "" });
  const path = contentUrl(entity_type);
  const bundleLabel = (name: string) => bundles.find((bundle) => bundle.name === name)?.label ?? name;
  const applyFilters = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(path, draft), {}, { preserveState: true });
  };
  const hasFilters =
    filters.bundle !== "" ||
    filters.status !== "" ||
    filters.q !== "" ||
    (filters.stage ?? "") !== "" ||
    (filters.text ?? "") !== "";
  return (
    <>
      <PageHeader
        title={humanize(entity_type)}
        actions={bundles.map((bundle) => (
          <Can key={bundle.name} permission={`${entity_type}.${bundle.name}.create`}>
            <ButtonLink variant="primary" href={newContentUrl(entity_type, bundle.name)}>
              Add {bundle.label}
            </ButtonLink>
          </Can>
        ))}
      />
      <form className="filters" role="search" aria-label="Filter content" onSubmit={applyFilters}>
        <Field id="filter-q" label="Search titles">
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
        <Field id="filter-text" label="Search text" description="Words found in the title or the searched fields, most relevant first.">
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
        <Field id="filter-bundle" label="Type">
          {(control) => (
            <Select
              {...control}
              value={draft.bundle}
              placeholder="All types"
              options={bundles.map((bundle) => ({ value: bundle.name, label: bundle.label }))}
              onValueChange={(bundle) => {
                setDraft({ ...draft, bundle });
              }}
            />
          )}
        </Field>
        <Field id="filter-status" label="Status">
          {(control) => (
            <Select
              {...control}
              value={draft.status}
              placeholder="Any status"
              options={STATUS_OPTIONS}
              onValueChange={(status) => {
                setDraft({ ...draft, status });
              }}
            />
          )}
        </Field>
        {stages.length > 0 && (
          <Field id="filter-stage" label="Stage">
            {(control) => (
              <Select
                {...control}
                value={draft.stage ?? ""}
                placeholder="Any stage"
                options={stages.map((stage) => ({ value: stage.name, label: stage.label }))}
                onValueChange={(stage) => {
                  setDraft({ ...draft, stage });
                }}
              />
            )}
          </Field>
        )}
        <div className="filters__actions">
          <Button type="submit">Filter</Button>
          {hasFilters && (
            <Link href={path} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<EntitySummary>
        caption={`${humanize(entity_type)} items`}
        rows={items.items}
        rowKey={(row) => row.id}
        empty={hasFilters ? "No content matches these filters." : "No content yet."}
        columns={[
          {
            key: "title",
            header: "Title",
            rowHeader: true,
            render: (row) => <Link href={contentUrl(entity_type, row.id, "edit")}>{row.title}</Link>,
          },
          { key: "bundle", header: "Type", render: (row) => bundleLabel(row.bundle) },
          { key: "status", header: "Status", render: (row) => <PublishedBadge published={row.published} /> },
          { key: "owner", header: "Author", render: (row) => row.owner ?? "—" },
          { key: "updated", header: "Updated", render: (row) => <Time value={row.updated_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <>
                <Link href={contentUrl(entity_type, row.id, "revisions")} aria-label={`Revisions of ${row.title}`}>
                  Revisions
                </Link>
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete ${row.title}`}
                  title={`Delete “${row.title}”?`}
                  message="The item and all of its revisions will be permanently deleted."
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
