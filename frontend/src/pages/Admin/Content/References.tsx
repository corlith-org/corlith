import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { PageHeader } from "../../../components/PageHeader";
import { contentUrl } from "../../../lib/routes";
import type { ContentReferencesProps, ReferrerView } from "../../../types/contract";

/** What references an item: why deleting it can be refused (`on_delete: restrict`). */
export default function ContentReferences({ entity, referrers, hidden }: ContentReferencesProps) {
  return (
    <>
      <PageHeader
        title={`What references ${entity.title}`}
        actions={<Link href={contentUrl(entity.entity_type)}>Back to the list</Link>}
      />
      <p>
        These items refer to <strong>{entity.title}</strong>. While a reference refuses deletion, remove it from the
        item (or delete the item) first.
      </p>
      <DataTable<ReferrerView>
        caption="Referencing items"
        rows={referrers}
        rowKey={(row) => `${row.id}-${row.field}`}
        empty={hidden > 0 ? "None that you can see." : "Nothing references it any more."}
        columns={[
          {
            key: "title",
            header: "Item",
            rowHeader: true,
            render: (row) => (row.edit_url === null ? row.title : <Link href={row.edit_url}>{row.title}</Link>),
          },
          { key: "bundle", header: "Type", render: (row) => `${row.entity_type} / ${row.bundle}` },
          { key: "field", header: "Field", render: (row) => <code>{row.field}</code> },
        ]}
      />
      {hidden > 0 && (
        <p role="note">
          {hidden === 1 ? "1 more item references it" : `${hidden} more items reference it`} that you do not have
          access to. Ask someone who can see {hidden === 1 ? "it" : "them"}.
        </p>
      )}
    </>
  );
}
