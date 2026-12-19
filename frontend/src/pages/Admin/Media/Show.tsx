import { Link, router } from "@inertiajs/react";
import { Badge, Time } from "../../../components/display";
import { ConfirmAction } from "../../../components/Dialog";
import { PageHeader } from "../../../components/PageHeader";
import { formatBytes } from "../../../lib/format";
import { MEDIA_URL, contentUrl, mediaPurgeUrl, mediaUrl } from "../../../lib/routes";
import type { MediaShowProps, MediaUsage } from "../../../types/contract";
import { type Translate, useT } from "../../../hooks/useMessages";

/** What an item's use of the file is, after the item's link. */
function itemUse(use: MediaUsage, t: Translate): string {
  switch (use.kind) {
    case "field":
      return t("admin-media-field-use", { field: use.field ?? "" });
    case "revision":
      return t("admin-media-revision-use");
    case "working_copy":
      return t("admin-media-working-copy-use");
    default:
      return use.live ? t("admin-media-text-use") : t("admin-media-cited-use");
  }
}

/** A place that is no item the user may open. */
function placeUse(use: MediaUsage, t: Translate): string {
  switch (use.kind) {
    case "working_copy":
      return t("admin-media-new-working-copy-use");
    case "configuration":
      return use.name === null ? t("admin-media-configuration-use") : t("admin-media-configuration-named-use", { name: use.name });
    case "key_value":
      return t("admin-media-key-value-use");
    case "redirect":
      return use.name === null ? t("admin-media-redirect-use") : t("admin-media-redirect-named-use", { name: use.name });
    default:
      return use.live ? t("admin-media-hidden-live-use") : t("admin-media-hidden-kept-use");
  }
}

/**
 * One file of the library: what is known about it, where it is used, deleting it while nothing
 * uses it, and erasing it whatever names it (for those who may, after confirming who they are).
 */
export default function MediaShow({ file, owner, status, sha256, usage, usage_more, can_delete, can_purge, cache_minutes, same_content }: MediaShowProps) {
  const t = useT();
  // Places the user may not see are left without the file too: said before deleting it. Those
  // past the listed ones (`usage_more`) are not described, so they are counted among them.
  const unseen = usage.filter((use) => use.kind === "hidden").length + usage_more;
  const deleteMessage = unseen === 0 ? t("admin-media-delete-message") : `${t("admin-media-delete-message")} ${t("admin-media-delete-unseen", { count: unseen })}`;
  const dimensions = file.width !== null && file.height !== null ? t("admin-media-dimensions-value", { width: file.width, height: file.height }) : null;
  return (
    <>
      <PageHeader
        title={file.filename}
        description={<Link href={MEDIA_URL}>{t("admin-media-back")}</Link>}
        actions={
          <>
            <ConfirmAction
              label={t("common-delete")}
              ariaLabel={t("admin-media-delete-aria", { name: file.filename })}
              title={t("admin-media-delete-title", { name: file.filename })}
              message={deleteMessage}
              disabled={!can_delete}
              onConfirm={() => {
                router.delete(mediaUrl(file.id));
              }}
            />
            {can_purge && (
              <ConfirmAction
                label={t("admin-media-purge")}
                ariaLabel={t("admin-media-purge-aria", { name: file.filename })}
                title={t("admin-media-purge-title", { name: file.filename })}
                message={t("admin-media-purge-message", { count: usage.length + usage_more, minutes: cache_minutes })}
                onConfirm={() => {
                  router.post(mediaPurgeUrl(file.id));
                }}
              />
            )}
          </>
        }
      />
      {!can_delete && (
        <p className="empty-state" role="note">
          {t("admin-media-in-use")}
        </p>
      )}
      {file.image && <img className="media-preview" src={file.url} alt={t("admin-media-preview-alt", { name: file.filename })} />}
      <dl className="entity-fields">
        <div className="entity-fields__item">
          <dt>{t("admin-media-file")}</dt>
          <dd>
            <a href={file.url}>{file.filename}</a>
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("common-type")}</dt>
          <dd>{file.mime}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("admin-media-size")}</dt>
          <dd>{formatBytes(file.size, t)}</dd>
        </div>
        {dimensions !== null && (
          <div className="entity-fields__item">
            <dt>{t("admin-media-dimensions")}</dt>
            <dd>{dimensions}</dd>
          </div>
        )}
        <div className="entity-fields__item">
          <dt>{t("admin-media-visibility")}</dt>
          <dd>
            <Badge tone={file.visibility === "private" ? "warning" : "neutral"}>{file.visibility === "private" ? t("admin-media-private") : t("admin-media-public")}</Badge>
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("common-status")}</dt>
          <dd>{status === "temporary" ? t("admin-media-temporary") : t("admin-media-permanent")}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("common-owner")}</dt>
          <dd>{owner ?? "—"}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("admin-media-uploaded-at")}</dt>
          <dd>
            <Time value={file.created_at} />
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>{t("admin-media-sha")}</dt>
          <dd>
            <code>{sha256}</code>
          </dd>
        </div>
      </dl>
      {same_content.length > 0 && (
        <section aria-labelledby="media-same-content">
          <h2 id="media-same-content">{t("admin-media-same-content")}</h2>
          <p>{t("admin-media-same-content-description")}</p>
          <ul>
            {same_content.map((other) => (
              <li key={other.id}>
                <Link href={mediaUrl(other.id)}>{other.filename}</Link>
                {other.owner !== null && <> ({other.owner})</>}
              </li>
            ))}
          </ul>
        </section>
      )}
      <section aria-labelledby="media-usage">
        <h2 id="media-usage">{t("admin-media-usage")}</h2>
        {usage.length === 0 ? (
          <p className="empty-state">{t("admin-media-unused")}</p>
        ) : (
          <ul>
            {usage.map((use, index) => (
              // A reference has no identity of its own; the list is read-only, so position is it.
              <li key={index}>
                {use.entity === null ? (
                  <>{placeUse(use, t)}</>
                ) : (
                  <>
                    <Link href={contentUrl(use.entity.entity_type, use.entity.id, "edit")}>{use.entity.title}</Link> {itemUse(use, t)}
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
        {usage_more > 0 && <p>{t("admin-media-usage-more", { count: usage_more })}</p>}
      </section>
    </>
  );
}
