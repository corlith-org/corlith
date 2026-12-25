import { Link, router } from "@inertiajs/react";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { AUDIT_URL, auditUrl } from "../../../lib/routes";
import type { AuditShowProps } from "../../../types/contract";

function State({ title, value }: { title: string; value: unknown }) {
  const t = useT();
  return (
    <>
      <h3>{title}</h3>
      {value === null ? <p>{t("admin-audit-undo-nothing")}</p> : <pre className="audit__summary">{JSON.stringify(value, null, 2)}</pre>}
    </>
  );
}

/** One record of the audit log, and what undoing it would change, or why it cannot be undone. */
export default function AuditShow({ record, undo }: AuditShowProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={record.action} />
      <p>
        <Link href={AUDIT_URL}>{t("admin-audit-back")}</Link>
      </p>
      <dl className="key-value">
        <dt>{t("admin-events-when")}</dt>
        <dd>
          <Time value={record.at} />
        </dd>
        <dt>{t("admin-audit-who")}</dt>
        <dd>
          {record.actor_name} ({record.actor_kind})
        </dd>
        <dt>{t("admin-audit-from")}</dt>
        <dd>{record.source}</dd>
        <dt>{t("admin-audit-of")}</dt>
        <dd>{record.redacted ? t("admin-audit-hidden") : record.target}</dd>
      </dl>
      <h2>{t("admin-events-details")}</h2>
      {record.redacted ? (
        <p>{t("admin-audit-hidden-detail")}</p>
      ) : (
        <pre className="audit__summary">{JSON.stringify(record.summary, null, 2)}</pre>
      )}
      <h2>{t("admin-audit-undo-heading")}</h2>
      {undo.problem !== null && (
        <Notice level="info" title={t(undo.possible ? "admin-audit-undo-blocked" : "admin-audit-undo-impossible")}>
          <p>{undo.problem}</p>
        </Notice>
      )}
      {undo.possible && (
        <>
          <State title={t("admin-audit-undo-now")} value={undo.now} />
          <State title={t("admin-audit-undo-then")} value={undo.then} />
          {undo.translations.length > 0 && <p>{t("admin-audit-undo-translations", { languages: undo.translations.join(", ") })}</p>}
          {undo.left.length > 0 && (
            <ul>
              {undo.left.map((why) => (
                <li key={why}>{why}</li>
              ))}
            </ul>
          )}
        </>
      )}
      {undo.ready && (
        <p>
          <ConfirmAction
            label={t("admin-audit-undo")}
            title={t("admin-audit-undo-title")}
            message={t("admin-audit-undo-message")}
            onConfirm={() => {
              router.post(auditUrl(record.id, "undo"), {});
            }}
          />
        </p>
      )}
    </>
  );
}
