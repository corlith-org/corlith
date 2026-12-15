import { Link } from "@inertiajs/react";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import type { EventShowProps } from "../../../types/contract";
import { EVENTS_URL, SEVERITY_TONES } from "./Index";

/** One operational event with every detail, all shown as text. */
export default function EventShow({ event, audit_url }: EventShowProps) {
  const details = Object.entries(event.detail);
  return (
    <>
      <PageHeader title={`Event: ${event.code}`} />
      <p>
        <Link href={EVENTS_URL}>All events</Link> · <Link href={audit_url}>Audit log</Link> (changes of who may do what)
      </p>
      <dl className="details">
        <dt>When</dt>
        <dd>
          <Time value={event.at} />
        </dd>
        <dt>Severity</dt>
        <dd>
          <Badge tone={SEVERITY_TONES[event.severity]}>{event.severity}</Badge>
        </dd>
        <dt>Source</dt>
        <dd>{event.source}</dd>
        <dt>What</dt>
        <dd>
          <code>{event.code}</code>
        </dd>
        <dt>Message</dt>
        <dd className="prewrap">{event.message}</dd>
      </dl>
      <h2>Details</h2>
      {details.length === 0 ? (
        <p>No details were recorded.</p>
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
