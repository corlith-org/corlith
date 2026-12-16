import { Link } from "@inertiajs/react";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import type { EventShowProps } from "../../../types/contract";
import { EVENTS_URL, SEVERITY_TONES, severityLabel } from "./Index";

/** One operational event with every detail, all shown as text. */
export default function EventShow({ event, audit_url }: EventShowProps) {
  const t = useT();
  const details = Object.entries(event.detail);
  return (
    <>
      <PageHeader title={t("admin-events-show-title", { code: event.code })} />
      <p>
        <Link href={EVENTS_URL}>{t("admin-events-all")}</Link> · <Link href={audit_url}>{t("admin-events-audit-log")}</Link> {t("admin-events-audit-note")}
      </p>
      <dl className="details">
        <dt>{t("admin-events-when")}</dt>
        <dd>
          <Time value={event.at} />
        </dd>
        <dt>{t("admin-events-severity")}</dt>
        <dd>
          <Badge tone={SEVERITY_TONES[event.severity]}>{severityLabel(t, event.severity)}</Badge>
        </dd>
        <dt>{t("admin-events-source")}</dt>
        <dd>{event.source}</dd>
        <dt>{t("admin-events-what")}</dt>
        <dd>
          <code>{event.code}</code>
        </dd>
        <dt>{t("admin-events-message")}</dt>
        <dd className="prewrap">{event.message}</dd>
      </dl>
      <h2>{t("admin-events-details")}</h2>
      {details.length === 0 ? (
        <p>{t("admin-events-no-details")}</p>
      ) : (
        <dl className="details">
          {details.map(([key, value]) => (
            <div key={key}>
              <dt>{key}</dt>
              <dd className="prewrap">{value}</dd>
            </div>
          ))}
        </dl>
      )}
    </>
  );
}
