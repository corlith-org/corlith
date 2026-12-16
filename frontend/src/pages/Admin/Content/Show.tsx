import { Link, router } from "@inertiajs/react";
import { PublishedBadge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { RenderTreeView } from "../../../components/RenderTree";
import { useT } from "../../../hooks/useMessages";
import { humanize } from "../../../lib/format";
import { contentUrl } from "../../../lib/routes";
import type { ContentShowProps } from "../../../types/contract";

/** An item as one of its presentations shows it to the user, with a switch between them. */
export default function ContentShow({ entity, subtype, presentation, presentations, display, markup, urls, media, editable }: ContentShowProps) {
  const t = useT();
  const base = contentUrl(entity.entity_type, entity.id);
  return (
    <>
      <PageHeader
        title={entity.title}
        description={t("admin-content-show-description", { type: subtype.label, presentation: humanize(presentation) })}
        actions={
          <>
            <PublishedBadge published={entity.published} />
            {editable && <Link href={contentUrl(entity.entity_type, entity.id, "edit")}>{t("common-edit")}</Link>}
            <Link href={contentUrl(entity.entity_type, entity.id, "revisions")}>{t("common-revisions")}</Link>
          </>
        }
      />
      {presentations.length > 1 && (
        <Field id="presentation" label={t("admin-content-presentation")}>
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
        <p className="empty-state">{t("admin-content-show-empty")}</p>
      ) : (
        <RenderTreeView tree={display} context={{ markup, urls, media }} />
      )}
    </>
  );
}
