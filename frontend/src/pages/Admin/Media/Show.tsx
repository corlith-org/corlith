import { Link, router } from "@inertiajs/react";
import { Badge, Time } from "../../../components/display";
import { ConfirmAction } from "../../../components/Dialog";
import { PageHeader } from "../../../components/PageHeader";
import { formatBytes, humanize } from "../../../lib/format";
import { MEDIA_URL, contentUrl, mediaUrl } from "../../../lib/routes";
import type { MediaShowProps } from "../../../types/contract";

/** One file of the library: what is known about it, where it is used, and deleting it. */
export default function MediaShow({ file, owner, status, sha256, usage, can_delete }: MediaShowProps) {
  const dimensions = file.width !== null && file.height !== null ? `${String(file.width)} × ${String(file.height)} pixels` : null;
  return (
    <>
      <PageHeader
        title={file.filename}
        description={<Link href={MEDIA_URL}>Back to the media library</Link>}
        actions={
          <ConfirmAction
            label="Delete"
            ariaLabel={`Delete ${file.filename}`}
            title={`Delete “${file.filename}”?`}
            message="The file is deleted permanently."
            disabled={!can_delete}
            onConfirm={() => {
              router.delete(mediaUrl(file.id));
            }}
          />
        }
      />
      {!can_delete && (
        <p className="empty-state" role="note">
          This file cannot be deleted while content uses it. Remove it from the items listed below first.
        </p>
      )}
      {file.image && <img className="media-preview" src={file.url} alt={`Preview of ${file.filename}`} />}
      <dl className="entity-fields">
        <div className="entity-fields__item">
          <dt>File</dt>
          <dd>
            <a href={file.url}>{file.filename}</a>
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>Type</dt>
          <dd>{file.mime}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>Size</dt>
          <dd>{formatBytes(file.size)}</dd>
        </div>
        {dimensions !== null && (
          <div className="entity-fields__item">
            <dt>Dimensions</dt>
            <dd>{dimensions}</dd>
          </div>
        )}
        <div className="entity-fields__item">
          <dt>Visibility</dt>
          <dd>
            <Badge tone={file.visibility === "private" ? "warning" : "neutral"}>{file.visibility}</Badge>
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>Status</dt>
          <dd>{status === "temporary" ? "Temporary: not used by any content yet" : "Permanent"}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>Owner</dt>
          <dd>{owner ?? "—"}</dd>
        </div>
        <div className="entity-fields__item">
          <dt>Uploaded</dt>
          <dd>
            <Time value={file.created_at} />
          </dd>
        </div>
        <div className="entity-fields__item">
          <dt>SHA-256</dt>
          <dd>
            <code>{sha256}</code>
          </dd>
        </div>
      </dl>
      <section aria-labelledby="media-usage">
        <h2 id="media-usage">Where it is used</h2>
        {usage.length === 0 ? (
          <p className="empty-state">Nothing uses this file.</p>
        ) : (
          <ul>
            {usage.map((use, index) => (
              // A reference has no identity of its own; the list is read-only, so position is it.
              <li key={index}>
                {use.entity === null ? (
                  <>An item you may not view ({humanize(use.entity_type)}, field {use.field})</>
                ) : (
                  <>
                    <Link href={contentUrl(use.entity.entity_type, use.entity.id, "edit")}>{use.entity.title}</Link> (field {use.field})
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </>
  );
}
