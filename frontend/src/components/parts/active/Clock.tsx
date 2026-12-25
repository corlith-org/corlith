/** The time left to a moment, in boxes: of the Page Designer's countdown and of that of packages. */
import { useEffect, useState, type RefObject } from "react";
import { useMessages, useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { messageId } from "../../../lib/messages";
import { writeDate, writeNumber } from "../../../lib/written";
import { SharedSheet } from "../basic/PartsSheet";

const UNITS = [
  ["days", 86_400, messageId("parts-days")],
  ["hours", 3600, messageId("parts-hours")],
  ["minutes", 60, messageId("parts-minutes")],
  ["seconds", 1, messageId("parts-seconds")],
] as const;
export type Unit = (typeof UNITS)[number][0];

/** `left` seconds in the chosen units: the largest takes what no larger one is there for. */
function inUnits(left: number, units: readonly Unit[]) {
  let rest = left;
  return UNITS.filter(([unit]) => units.includes(unit)).map(([unit, seconds, name]) => {
    const count = Math.floor(rest / seconds);
    rest -= count * seconds;
    return { unit, name, count };
  });
}

/** Seconds that are left until `end`; `null` until scripts run: the server draws the same boxes with a line in each. */
export function useLeft(anchor: RefObject<Element | null>, end: number, { still = false, stopped = false } = {}): number | null {
  const [left, setLeft] = useState<number | null>(null);
  useEffect(() => {
    const view = anchor.current?.ownerDocument.defaultView;
    if (!view || stopped) {
      return;
    }
    let timer = 0;
    const tick = () => {
      const rest = end - Date.now();
      setLeft(Math.max(0, Math.ceil(rest / 1000)));
      if (rest > 0 && !still) {
        // Just after the next whole second.
        timer = view.setTimeout(tick, (rest % 1000) + 5);
      }
    };
    tick();
    return () => {
      view.clearTimeout(timer);
    };
  }, [anchor, end, still, stopped]);
  return left;
}

export function Clock({ left, until, units, areas }: { left: number | null; until: string; units: readonly Unit[]; areas?: { number?: string; label?: string } }) {
  const t = useT();
  const { lang } = useMessages();
  // The day and the time each for itself: browsers join the two differently.
  const moment = (options: Intl.DateTimeFormatOptions) => writeDate(new Date(until), lang, { ...options, timeZone: "UTC" });
  return (
    <>
      <SharedSheet />
      {/* Where no scripts run: the moment itself. */}
      <time dateTime={until} className="part-countdown__moment">
        {[moment({ day: "numeric", month: "long", year: "numeric" }), moment({ hour: "2-digit", minute: "2-digit", hourCycle: "h23", timeZoneName: "short" })].join(", ")}
      </time>
      {inUnits(left ?? 0, units).map(({ unit, name, count }) => (
        <span key={unit} className="part-countdown__unit">
          <span className={cx("part-countdown__number", areas?.number)}>{left === null ? "–" : writeNumber(count, lang, { minimumIntegerDigits: unit === "days" ? 1 : 2 })}</span>{" "}
          <span className={cx("part-countdown__label", areas?.label)}>{t(name, { count: left === null ? 2 : count })}</span>
        </span>
      ))}
    </>
  );
}
