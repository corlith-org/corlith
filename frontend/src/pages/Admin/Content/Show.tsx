import { Link, router } from "@inertiajs/react";
import { PublishedBadge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { RenderTreeView } from "../../../components/RenderTree";
import { humanize } from "../../../lib/format";
import { contentUrl } from "../../../lib/routes";
import type { ContentShowProps } from "../../../types/contract";

/** An item as one of its presentations shows it to the user, with a switch between them. */
export default function ContentShow({ entity, bundle, presentation, presentations, display, markup, urls, media, editable }: ContentShowProps) {
  const base = contentUrl(entity.entity_type, entity.id);
  return (
    <>
      <PageHeader
        title={entity.title}
        description={`${bundle.label}, shown as the presentation “${humanize(presentation)}”.`}
        actions={
          <>
            <PublishedBadge published={entity.published} />
            {editable && <Link href={contentUrl(entity.entity_type, entity.id, "edit")}>Edit</Link>}
            <Link href={contentUrl(entity.entity_type, entity.id, "revisions")}>Revisions</Link>
          </>
        }
      />
      {presentations.length > 1 && (
        <Field id="presentation" label="Presentation">
          {(control) => (
            <Select
              {...control}
              value={presentation}
              options={presentations.map(({ name }) => ({ value: name, label: humanize(name) }))}
              onValueChange={(name) => {
                router.get(base, { presentation: name }, { preserveScroll: true });
              }}
            />
          )}
        </Field>
      )}
      {display.items.length === 0 ? (
        <p className="empty-state">This presentation shows nothing of this item to you.</p>
      ) : (
        <RenderTreeView tree={display} context={{ markup, urls, media }} />
      )}
    </>
  );
}
