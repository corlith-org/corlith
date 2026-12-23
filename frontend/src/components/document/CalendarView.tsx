import { useMessages } from "../../hooks/useMessages";
import { UTC } from "../../lib/format";
import { useClock } from "../display";
import { useDocument, useWord } from "./context";
import { destination, records, text, type Untrusted } from "./values";
import { writeDate } from "../../lib/written";

export const DAY = 86_400_000;
export const at = (day: string): number => Date.parse(`${day}T00:00:00Z`);
export const dayOf = (time: number): string => new Date(time).toISOString().slice(0, 10);

/** The days shown: a month from `from` on. */
export function monthFrom(from: string): string[] {
  const start = at(from);
  if (Number.isNaN(start)) {
    return [];
  }
  const end = new Date(start);
  const day = end.getUTCDate();
  end.setUTCMonth(end.getUTCMonth() + 1);
  if (end.getUTCDate() !== day) {
    // No such day in the next month: up to its last.
    end.setUTCDate(0);
    end.setUTCDate(end.getUTCDate() + 1);
  }
  return Array.from({ length: Math.round((end.getTime() - start) / DAY) }, (_, index) => dayOf(start + index * DAY));
}

interface Entry {
  title: string;
  starts: string;
  ends: string;
  timed: boolean;
  href: string | null;
}

const inUtc = (shown: string): string => `${shown} UTC`;

/** A day, or a time on the site's clock, as every time on the site. */
export function When({ value, long }: { value: string; long: boolean }) {
  const { lang } = useMessages();
  const clock = useClock();
  const timed = value.includes("T");
  const zone = timed ? clock : UTC;
  const options: Intl.DateTimeFormatOptions = long
    ? { weekday: "short", day: "numeric", month: "long", ...(timed ? { hour: "2-digit", minute: "2-digit" } : {}) }
    : { hour: "2-digit", minute: "2-digit" };
  const shown = writeDate(new Date(timed ? value : at(value)), lang, { ...options, timeZone: zone });
  return <time dateTime={value}>{timed && zone === UTC ? inUtc(shown) : shown}</time>;
}

function EntryTitle({ entry }: { entry: Entry }) {
  return entry.href === null ? <>{entry.title}</> : <a href={entry.href}>{entry.title}</a>;
}

/** A month: a grid where there is room, a list of the entries where there is not. */
export function CalendarView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { lang } = useMessages();
  const { pluginId } = useDocument();
  const days = monthFrom(text(node.from));
  const first = days[0];
  const last = days.at(-1);
  if (first === undefined || last === undefined) {
    return null;
  }
  const entries: Entry[] = records(node.entries)
    .map((entry) => {
      const starts = text(entry.starts);
      const target = destination(pluginId, entry.href);
      return { title: text(entry.title), starts, ends: text(entry.ends) || starts, timed: starts.includes("T"), href: entry.href === undefined ? null : (target?.href ?? null) };
    })
    .filter((entry) => !Number.isNaN(Date.parse(entry.starts)) && entry.starts.slice(0, 10) <= last && entry.ends.slice(0, 10) >= first)
    .sort((a, b) => a.starts.localeCompare(b.starts));
  const format = (options: Intl.DateTimeFormatOptions, day: string) => writeDate(new Date(at(day)), lang, { ...options, timeZone: "UTC" });
  // Weeks begin on Monday.
  const before = (new Date(at(first)).getUTCDay() + 6) % 7;
  const cells: (string | null)[] = [...Array.from({ length: before }, () => null), ...days];
  while (cells.length % 7 !== 0) {
    cells.push(null);
  }
  const weeks = Array.from({ length: cells.length / 7 }, (_, index) => cells.slice(index * 7, index * 7 + 7));
  const name = word("calendar", { day: format({ dateStyle: "long" }, first) });
  return (
    <div className="ui-calendar">
      <table className="ui-calendar__grid">
        <caption>{name}</caption>
        <thead>
          <tr>
            {Array.from({ length: 7 }, (_, index) => (
              // 1 January 2024 was a Monday.
              <th key={index} scope="col">
                {format({ weekday: "short" }, dayOf(at("2024-01-01") + index * DAY))}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {weeks.map((week, index) => (
            <tr key={index}>
              {week.map((day, place) =>
                day === null ? (
                  <td key={place} className="ui-calendar__outside" />
                ) : (
                  <td key={place}>
                    <time dateTime={day} className="ui-calendar__day">
                      {day === first || day.endsWith("-01") ? format({ day: "numeric", month: "short" }, day) : format({ day: "numeric" }, day)}
                    </time>
                    <ul>
                      {entries
                        .filter((entry) => entry.starts.slice(0, 10) <= day && entry.ends.slice(0, 10) >= day)
                        .map((entry, at) => (
                          <li key={at}>
                            {entry.timed && entry.starts.startsWith(day) && (
                              <>
                                <When value={entry.starts} long={false} />{" "}
                              </>
                            )}
                            <EntryTitle entry={entry} />
                          </li>
                        ))}
                    </ul>
                  </td>
                ),
              )}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="ui-calendar__list">
        <p className="ui-calendar__name">{name}</p>
        {entries.length === 0 ? (
          <p className="empty-state">{word("calendar-empty")}</p>
        ) : (
          <ul>
            {entries.map((entry, index) => (
              <li key={index}>
                <span className="ui-calendar__when">
                  <When value={entry.starts} long />
                  {entry.ends !== entry.starts && (
                    <>
                      {" – "}
                      <When value={entry.ends} long />
                    </>
                  )}
                </span>{" "}
                <EntryTitle entry={entry} />
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
