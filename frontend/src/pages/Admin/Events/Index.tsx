import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time, type Tone } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { buildUrl } from "../../../lib/url";
import type { EventSeverity, EventsIndexProps, StoredEvent } from "../../../types/contract";

export const EVENTS_URL = "/admin/events";
/** Characters of a message the table shows (the detail page shows all of it). */
export const SHOWN_CHARS = 160;

export const SEVERITY_TONES: Record<EventSeverity, Tone> = {
  info: "info",
  warning: "warning",
  error: "danger",
};

const RANGE_LABELS: Record<string, string> = {
  "1h": "The last hour",
  "24h": "The last day",
  "7d": "The last week",
  "30d": "The last 30 days",
};

/** `text` cut to {@link SHOWN_CHARS} characters. */
export function shortened(text: string): string {
  const chars = Array.from(text);
  return chars.length > SHOWN_CHARS ? `${chars.slice(0, SHOWN_CHARS).join("")}…` : text;
}

export function eventUrl(id: string): string {
  return `${EVENTS_URL}/${encodeURIComponent(id)}`;
}

/** Operational events: warnings, errors, failed jobs and mail, plugin faults, throttled sign-ins. */
export default function EventsIndex({ events, filters, severities, sources, ranges, audit_url }: EventsIndexProps) {
  const [draft, setDraft] = useState(filters);
  const filtered = filters.severity !== "" || filters.source !== "" || filters.since !== "" || filters.q !== "";
  const onFilter = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(EVENTS_URL, draft), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title="Events" description="What the site reported while it ran, newest first. Kept for 30 days at most." />
      <Notice level="info">
        <p>
          Changes of who may do what (accounts, roles, plugins, configuration) are in the <Link href={audit_url}>audit log</Link>, not here.
        </p>
      </Notice>
      <form className="filters" role="search" aria-label="Filter the events" onSubmit={onFilter}>
        <Field id="events-severity" label="Severity">
          {(control) => (
            <Select
              {...control}
              value={draft.severity}
              placeholder="Any severity"
              options={severities.map((value) => ({ value, label: value }))}
              onValueChange={(severity) => {
                setDraft({ ...draft, severity });
              }}
            />
          )}
        </Field>
        <Field id="events-source" label="Source">
          {(control) => (
            <Select
              {...control}
              value={draft.source}
              placeholder="Any source"
              options={sources.map((value) => ({ value, label: value }))}
              onValueChange={(source) => {
                setDraft({ ...draft, source });
              }}
            />
          )}
        </Field>
        <Field id="events-since" label="When">
          {(control) => (
            <Select
              {...control}
              value={draft.since}
              placeholder="Any time"
              options={ranges.map((value) => ({ value, label: RANGE_LABELS[value] ?? value }))}
              onValueChange={(since) => {
                setDraft({ ...draft, since });
              }}
            />
          )}
        </Field>
        <Field id="events-q" label="Text">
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
        <div className="filters__actions">
          <Button type="submit">Filter</Button>
          {filtered && (
            <Link href={EVENTS_URL} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<StoredEvent>
        caption="Events"
        rows={events.items}
        rowKey={(row) => row.id}
        empty={filtered ? "No event matches these filters." : "No events recorded."}
        columns={[
          {
            key: "at",
            header: "When",
            rowHeader: true,
            render: (row) => (
              <Link href={eventUrl(row.id)}>
                <Time value={row.at} />
              </Link>
            ),
          },
          { key: "severity", header: "Severity", render: (row) => <Badge tone={SEVERITY_TONES[row.severity]}>{row.severity}</Badge> },
          { key: "source", header: "Source", render: (row) => row.source },
          { key: "code", header: "What", render: (row) => <code>{row.code}</code> },
          { key: "message", header: "Message", render: (row) => shortened(row.message) },
        ]}
      />
      <Pagination total={events.total} limit={events.limit} offset={events.offset} path={EVENTS_URL} query={filters} />
    </>
  );
}
