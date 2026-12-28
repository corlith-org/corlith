import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT, type Translate } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { errorList } from "../../../lib/errors";
import { messageId } from "../../../lib/messages";
import { MEDIA_URL, NEW_RENDITION_URL, renditionUrl } from "../../../lib/routes";
import type { MediaRenditionsProps, RenditionStep, RenditionUse } from "../../../types/contract";

export const OPERATION_LABELS: Record<RenditionStep["op"], string> = {
  scale: messageId("admin-renditions-op-scale"),
  resize: messageId("admin-renditions-op-resize"),
  scale_and_crop: messageId("admin-renditions-op-scale-and-crop"),
  crop: messageId("admin-renditions-op-crop"),
};

/** One step in words: what it does, and its width × height (a side left free is a dash). */
function described(step: RenditionStep, t: Translate): string {
  return `${t(OPERATION_LABELS[step.op])}: ${step.width ?? "–"} × ${step.height ?? "–"}`;
}

export default function MediaRenditions({ renditions, sample_file, fixed, can_add }: MediaRenditionsProps) {
  const t = useT();
  const { errors } = useShared();
  const refused = errorList(errors, "rendition");
  const use = (used: RenditionUse) => {
    const text = t("admin-renditions-use", { type: used.entity_type, subtype: used.subtype, name: used.name, field: used.field });
    return used.url === null ? text : <Link href={used.url}>{text}</Link>;
  };
  return (
    <>
      <PageHeader
        title={t("admin-renditions-title")}
        description={t("admin-renditions-description")}
        actions={
          <>
            <Link href={MEDIA_URL}>{t("admin-renditions-back")}</Link>
            {can_add && <Link href={NEW_RENDITION_URL}>{t("admin-renditions-add")}</Link>}
          </>
        }
      />
      {fixed && (
        <Notice title={t("admin-renditions-fixed-title")}>
          <p>{t("admin-renditions-fixed")}</p>
        </Notice>
      )}
      {refused.length > 0 && (
        <div role="alert" className="field__errors">
          {refused.map((message) => (
            <p key={message}>{message}</p>
          ))}
        </div>
      )}
      {sample_file === null && renditions.length > 0 && <p>{t("admin-renditions-no-sample")}</p>}
      <DataTable
        caption={t("admin-renditions-table")}
        rows={renditions}
        rowKey={(row) => row.name}
        empty={t("admin-renditions-none")}
        columns={[
          {
            key: "name",
            header: t("admin-renditions-name"),
            rowHeader: true,
            render: (row) => (
              <>
                {fixed ? row.name : <Link href={renditionUrl(row.name)} aria-label={t("admin-renditions-change", { name: row.name })}>{row.name}</Link>}
                {row.label !== "" && row.label !== row.name && <p className="field__description">{row.label}</p>}
              </>
            ),
          },
          {
            key: "steps",
            header: t("admin-renditions-steps"),
            render: (row) => (
              <ul>
                {row.operations.map((step, index) => (
                  <li key={index}>{described(step, t)}</li>
                ))}
              </ul>
            ),
          },
          {
            key: "format",
            header: t("admin-renditions-format"),
            render: (row) => (row.format === null ? t("admin-renditions-format-keep") : row.format.toUpperCase()),
          },
          {
            key: "sample",
            header: t("admin-renditions-sample"),
            render: (row) =>
              row.sample === null || sample_file === null ? (
                "–"
              ) : (
                <figure>
                  <img
                    className="media-preview"
                    src={row.sample.url}
                    width={row.sample.width}
                    height={row.sample.height}
                    loading="lazy"
                    alt={t("admin-renditions-sample-alt", { file: sample_file, rendition: row.name })}
                  />
                  <figcaption>{t("admin-renditions-sample-size", { width: row.sample.width, height: row.sample.height })}</figcaption>
                </figure>
              ),
          },
          {
            key: "used",
            header: t("admin-renditions-used"),
            render: (row) =>
              row.used.length === 0 ? (
                t("admin-renditions-unused")
              ) : (
                <ul>
                  {row.used.map((used) => (
                    <li key={`${used.entity_type}.${used.subtype}.${used.name}.${used.field}`}>{use(used)}</li>
                  ))}
                </ul>
              ),
          },
          {
            key: "delete",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            render: (row) =>
              fixed ? null : row.used.length > 0 ? (
                <span className="field__description">{t("admin-renditions-delete-in-use")}</span>
              ) : (
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-renditions-delete", { name: row.name })}
                  title={t("admin-renditions-delete-title")}
                  message={t("admin-renditions-delete-message", { name: row.name })}
                  onConfirm={() => {
                    router.delete(renditionUrl(row.name), { preserveScroll: true });
                  }}
                />
              ),
          },
        ]}
      />
    </>
  );
}
