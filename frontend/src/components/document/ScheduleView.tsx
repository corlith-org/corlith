import { useId, useState, type SubmitEvent } from "react";
import { cx } from "../../lib/cx";
import { useMessages } from "../../hooks/useMessages";
import { Button } from "../Button";
import { useHydrated } from "../display";
import { at, CalendarView, DAY, dayOf, When } from "./CalendarView";
import { useDocument, useWord } from "./context";
import { sendThroughApp } from "./send";
import { destination, list, records, submission, text, type Untrusted } from "./values";
import { writeDate } from "../../lib/written";

interface Entry {
  id: string;
  title: string;
  starts: string;
  ends: string;
  lane: string;
  level: string;
  href: string | null;
  ticket: string;
}

/** `value` moved by whole days, in the form an input takes. */
export function movedBy(value: string, days: number): string {
  return value === "" ? "" : `${dayOf(at(value.slice(0, 10)) + days * DAY)}${value.slice(10, 16)}`;
}

/** Moves an entry: a form of its own, so it works with the keyboard and without scripts. */
function Move({ entry, action, lanes }: { entry: Entry; action: string; lanes: string[] }) {
  const word = useWord();
  const id = useId();
  const { admin, inPlace } = useDocument();
  const kind = entry.starts.includes("T") ? "datetime-local" : "date";
  const send =
    admin && inPlace !== true
      ? (event: SubmitEvent<HTMLFormElement>) => {
          sendThroughApp(event, action, false);
        }
      : undefined;
  return (
    <details className="ui-move">
      <summary>
        {word("move")}
        <span className="visually-hidden">: {entry.title}</span>
      </summary>
      <form method="post" action={action} data-entry={entry.id} onSubmit={send}>
        <input type="hidden" name="_ticket" value={entry.ticket} />
        <input type="hidden" name="id" value={entry.id} />
        <label htmlFor={`${id}-starts`}>{word("move-starts")}</label>
        <input id={`${id}-starts`} className="input" type={kind} name="starts" required defaultValue={movedBy(entry.starts, 0)} />
        <label htmlFor={`${id}-ends`}>{word("move-ends")}</label>
        <input id={`${id}-ends`} className="input" type={kind} name="ends" defaultValue={movedBy(entry.ends, 0)} />
        {lanes.length > 0 && (
          <>
            <label htmlFor={`${id}-lane`}>{word("move-lane")}</label>
            <select id={`${id}-lane`} className="input" name="lane" defaultValue={entry.lane}>
              <option value="">{word("select")}</option>
              {lanes.map((lane) => (
                <option key={lane}>{lane}</option>
              ))}
            </select>
          </>
        )}
        <Button type="submit">{word("move")}</Button>
      </form>
    </details>
  );
}

/** Days, weeks, a list or lanes of entries. A month is the calendar's. */
export function ScheduleView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { lang } = useMessages();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const [over, setOver] = useState<string | null>(null);
  const from = text(node.from);
  const lanes = list(node.lanes).map(text);
  const action = node.moves === undefined ? null : submission(pluginId, node.moves, false);
  if (Number.isNaN(at(from))) {
    return null;
  }
  const entries: Entry[] = records(node.entries)
    .map((entry) => ({
      id: text(entry.id),
      title: text(entry.title),
      starts: text(entry.starts),
      ends: text(entry.ends),
      lane: text(entry.lane),
      level: ["info", "success", "warning", "error"].find((level) => level === entry.level) ?? "",
      href: entry.href === undefined ? null : (destination(pluginId, entry.href)?.href ?? null),
      ticket: text(entry.ticket),
    }))
    .filter((entry) => !Number.isNaN(Date.parse(entry.starts)))
    .sort((a, b) => a.starts.localeCompare(b.starts));
  const view = node.view;
  if (view === "month" && action === null) {
    return <CalendarView node={node} />;
  }
  const last = (entry: Entry) => (entry.ends || entry.starts).slice(0, 10);
  const days =
    view === "list" || view === "month"
      ? [...new Set(entries.map((entry) => entry.starts.slice(0, 10)).filter((day) => day >= from && (view === "list" || day < movedBy(from, 31))))]
      : Array.from({ length: view === "week" ? 7 : 1 }, (_, index) => movedBy(from, index));
  const on = (day: string) => entries.filter((entry) => (view === "list" || view === "month" ? entry.starts.slice(0, 10) === day : entry.starts.slice(0, 10) <= day && last(entry) >= day));
  const name = (day: string) => writeDate(new Date(at(day)), lang, { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" });
  const item = (entry: Entry, day: string) => (
    // Dragging is a second way: each entry has its own form (`Move`).
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <li
      key={entry.id}
      className={cx("ui-entry", entry.level !== "" && `ui-entry--${entry.level}`)}
      draggable={hydrated && action !== null}
      onDragStart={(event) => {
        event.dataTransfer.setData("text/plain", JSON.stringify([entry.id, day]));
      }}
    >
      {entry.starts.includes("T") && (
        <span className="ui-muted">
          <When value={entry.starts} long={false} />
          {entry.ends !== "" && (
            <>
              {" – "}
              <When value={entry.ends} long={last(entry) !== entry.starts.slice(0, 10)} />
            </>
          )}
        </span>
      )}{" "}
      {entry.level !== "" && <span className="visually-hidden">{word(`level-${entry.level}`)}: </span>}
      {entry.href === null ? entry.title : <a href={entry.href}>{entry.title}</a>}
      {action !== null && <Move entry={entry} action={action} lanes={lanes} />}
    </li>
  );
  /** Dropped on another day or lane: the entry's own form is filled in and sent. */
  const drop = (event: React.DragEvent<HTMLElement>, day: string, lane?: string) => {
    event.preventDefault();
    setOver(null);
    let dragged: unknown;
    try {
      dragged = JSON.parse(event.dataTransfer.getData("text/plain"));
    } catch {
      return;
    }
    const [id, was] = list(dragged).map(text);
    const entry = entries.find((each) => each.id === id);
    const root = event.currentTarget.closest(".ui-schedule");
    const form = [...(root?.querySelectorAll("form") ?? [])].find((each) => each.dataset.entry === id);
    if (entry === undefined || form === undefined || was === undefined || (was === day && (lane === undefined || lane === entry.lane))) {
      return;
    }
    const by = Math.round((at(day) - at(was)) / DAY);
    const set = (field: string, value: string) => {
      const control = form.elements.namedItem(field);
      if (control instanceof HTMLInputElement || control instanceof HTMLSelectElement) {
        control.value = value;
      }
    };
    set("starts", movedBy(entry.starts, by));
    set("ends", movedBy(entry.ends, by));
    if (lane !== undefined) {
      set("lane", lane);
    }
    form.requestSubmit();
  };
  const target = (key: string, day: string, lane?: string) =>
    action === null
      ? {}
      : {
          onDragOver: (event: React.DragEvent<HTMLElement>) => {
            event.preventDefault();
            setOver(key);
          },
          onDragLeave: () => {
            setOver(null);
          },
          onDrop: (event: React.DragEvent<HTMLElement>) => {
            drop(event, day, lane);
          },
        };
  if (view === "timeline") {
    const rows = [...lanes, ...(entries.some((entry) => entry.lane === "") ? [""] : [])];
    return (
      <div className="ui-schedule ui-schedule--timeline">
        <p className="ui-schedule__day">{name(from)}</p>
        <dl>
          {rows.map((lane) => (
            <div key={lane} className={cx("ui-lane", over === lane && "ui-schedule--over")} {...target(lane, from, lane)}>
              <dt>{lane || word("lane-none")}</dt>
              <dd>
                <ul>{on(from).filter((entry) => entry.lane === lane).map((entry) => item(entry, from))}</ul>
              </dd>
            </div>
          ))}
        </dl>
      </div>
    );
  }
  return (
    <div className={`ui-schedule ui-schedule--${view === "week" ? "week" : "days"}`}>
      {days.length === 0 && <p className="empty-state">{word("schedule-empty")}</p>}
      {days.map((day) => {
        const here = on(day);
        return (
          <section key={day} aria-label={name(day)} className={cx("ui-schedule__column", over === day && "ui-schedule--over")} {...target(day, day)}>
            <p className="ui-schedule__day">
              <time dateTime={day}>{name(day)}</time>
            </p>
            {here.length === 0 ? <p className="ui-muted">{word("schedule-empty")}</p> : <ul>{here.map((entry) => item(entry, day))}</ul>}
          </section>
        );
      })}
    </div>
  );
}
