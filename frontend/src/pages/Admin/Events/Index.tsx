import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time, type Tone } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { useT, type Translate } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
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

/** The message ids of the severities' names. */
export const SEVERITY_LABELS: Record<EventSeverity, string> = {
  info: messageId("admin-events-severity-info"),
  warning: messageId("admin-events-severity-warning"),
  error: messageId("admin-events-severity-error"),
};

/** The name of an event severity (the value itself when it is not one this build knows). */
export function severityLabel(t: Translate, severity: string): string {
  return Object.hasOwn(SEVERITY_LABELS, severity) ? t(SEVERITY_LABELS[severity as EventSeverity]) : severity;
}

const RANGE_LABELS: Record<string, string> = {
  "1h": messageId("admin-events-range-1h"),
  "24h": messageId("admin-events-range-24h"),
  "7d": messageId("admin-events-range-7d"),
  "30d": messageId("admin-events-range-30d"),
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
  const t = useT();
  const [draft, setDraft] = useState(filters);
  const filtered = filters.severity !== "" || filters.source !== "" || filters.since !== "" || filters.q !== "";
  const rangeLabel = (value: string) => {
    const id = RANGE_LABELS[value];
    return id === undefined ? value : t(id);
  };
  const onFilter = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(EVENTS_URL, draft), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader title={t("admin-events-title")} description={t("admin-events-description")} />
      <Notice level="info">
        <p>
          {t("admin-events-audit-before")} <Link href={audit_url}>{t("admin-events-audit-link")}</Link>
          {t("admin-events-audit-after")}
        </p>
        <p>{t("admin-events-not-security-record")}</p>
      </Notice>
      <form className="filters" role="search" aria-label={t("admin-events-filter-label")} onSubmit={onFilter}>
        <Field id="events-severity" label={t("admin-events-severity")}>
          {(control) => (
            <Select
              {...control}
              value={draft.severity}
              placeholder={t("admin-events-any-severity")}
              options={severities.map((value) => ({ value, label: severityLabel(t, value) }))}
              onValueChange={(severity) => {
                setDraft({ ...draft, severity });
              }}
            />
          )}
        </Field>
        <Field id="events-source" label={t("admin-events-source")}>
          {(control) => (
            <Select
              {...control}
              value={draft.source}
              placeholder={t("admin-events-any-source")}
              options={sources.map((value) => ({ value, label: value }))}
              onValueChange={(source) => {
                setDraft({ ...draft, source });
              }}
            />
          )}
        </Field>
        <Field id="events-since" label={t("admin-events-when")}>
          {(control) => (
            <Select
              {...control}
              value={draft.since}
              placeholder={t("admin-events-any-time")}
              options={ranges.map((value) => ({ value, label: rangeLabel(value) }))}
              onValueChange={(since) => {
                setDraft({ ...draft, since });
              }}
            />
          )}
        </Field>
        <Field id="events-q" label={t("admin-events-text")}>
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
          <Button type="submit">{t("common-filter")}</Button>
          {filtered && (
            <Link href={EVENTS_URL} className="btn btn--ghost">
              {t("admin-jobs-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<StoredEvent>
        caption={t("admin-events-title")}
        rows={events.items}
        rowKey={(row) => row.id}
        empty={filtered ? t("admin-events-no-match") : t("admin-events-empty")}
        columns={[
          {
            key: "at",
            header: t("admin-events-when"),
            rowHeader: true,
            render: (row) => (
              <Link href={eventUrl(row.id)}>
                <Time value={row.at} />
              </Link>
            ),
          },
          { key: "severity", header: t("admin-events-severity"), render: (row) => <Badge tone={SEVERITY_TONES[row.severity]}>{severityLabel(t, row.severity)}</Badge> },
          { key: "source", header: t("admin-events-source"), render: (row) => row.source },
          { key: "code", header: t("admin-events-what"), render: (row) => <code>{row.code}</code> },
          { key: "message", header: t("admin-events-message"), render: (row) => shortened(row.message) },
        ]}
      />
      <Pagination total={events.total} limit={events.limit} offset={events.offset} path={EVENTS_URL} query={filters} />
    </>
  );
}
