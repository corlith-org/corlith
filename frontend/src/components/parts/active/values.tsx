/**
 * Values: counters, bars and rings, ratings. The end
 * value is in the page from the beginning, read once, and never moved about by what plays over it.
 */
import { useEffect, useRef, useState, type RefObject } from "react";
import { useMessages, useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { writeNumber } from "../../../lib/written";
import { Icon, written, type Of, type PartProps } from "../basic";
import { whenItArrives } from "./arrive";

/** Classes that say how full something is, to a tenth of a per cent (`--filled`): markup may have no `style`. */
function filled(value: number, of: number): string {
  const tenths = of <= 0 ? 0 : Math.round(Math.min(1, Math.max(0, value / of)) * 1000);
  return `part-filled part-filled-a${Math.floor(tenths / 100)} part-filled-b${Math.floor(tenths / 10) % 10} part-filled-c${tenths % 10}`;
}

/** Whether the part is still below the window, and waits to be seen; `null` when nothing is to play. */
function useArrival(frame: RefObject<Element | null>, plays: boolean, edge?: string): "waits" | "comes" | null {
  const [state, setState] = useState<"waits" | "comes" | null>(null);
  useEffect(() => {
    if (!plays || frame.current === null) {
      return;
    }
    return whenItArrives(
      frame.current,
      () => { setState("waits"); },
      () => { setState("comes"); },
      edge,
    );
  }, [frame, plays, edge]);
  return state;
}

// Counter ------------------------------------------------------------------------------------

const COUNT_TIME = 2000;
/** How long after its time a counter is at its end, whether or not frames are drawn. */
const LATE = 500;

function Counter({ part, drawing, root, behind }: PartProps<Of<"counter">>) {
  const { lang } = useMessages();
  const frame = useRef<HTMLDivElement>(null);
  const { from, to, decimals = 0, time = COUNT_TIME } = part;
  // From the edge on: nobody has read the end when it begins.
  const arrival = useArrival(frame, drawing.canvas === undefined && time > 0 && from !== to, "0px");
  /** How much of the way it has gone. It stands at its end until the first frame of its way is drawn: a wrong number is worse than a still one. */
  const [gone, setGone] = useState(1);
  useEffect(() => {
    const view = frame.current?.ownerDocument.defaultView;
    if (arrival !== "comes" || !view) {
      return;
    }
    let request = 0;
    let began: number | undefined;
    const draw = (now: number) => {
      began ??= now;
      const share = Math.min(1, (now - began) / time);
      setGone(share);
      if (share < 1) {
        request = view.requestAnimationFrame(draw);
      }
    };
    request = view.requestAnimationFrame(draw);
    // A page that is put in the background on the way draws no more frames; its clock goes on.
    const end = view.setTimeout(() => {
      view.cancelAnimationFrame(request);
      setGone(1);
    }, time + LATE);
    return () => {
      view.cancelAnimationFrame(request);
      view.clearTimeout(end);
    };
  }, [arrival, time]);
  const text = (value: number) => `${part.before ?? ""}${written(value, lang, decimals, decimals)}${part.after ?? ""}`;
  const plays = gone < 1;
  const areas = part.look?.areas;
  return (
    <div {...root} ref={frame}>
      {behind}
      <span className={cx("part-counter__number", areas?.number)}>
        <span className={cx(plays && "part-counter__end")}>{text(to)}</span>
        {/* Quick at first, slow at the end. */}
        {plays && <span aria-hidden="true">{text(from + (to - from) * (1 - (1 - gone) ** 3))}</span>}
      </span>
      {part.label !== undefined && part.label !== "" && (
        <>
          {" "}
          <span className={cx("part-counter__label", areas?.label)}>{part.label}</span>
        </>
      )}
    </div>
  );
}

// Progress -----------------------------------------------------------------------------------

const WHOLE = 100_000;

function Progress({ part, drawing, root, behind }: PartProps<Of<"progress">>) {
  const { lang } = useMessages();
  const frame = useRef<HTMLDivElement>(null);
  const arrival = useArrival(frame, drawing.canvas === undefined);
  const areas = part.look?.areas;
  const text = writeNumber(part.value / WHOLE, lang, { style: "percent", maximumFractionDigits: 1 });
  return (
    <div {...root} ref={frame} className={cx(root.className, `part-progress--${part.form}`, arrival === "waits" && "part-progress--waits")}>
      {behind}
      <p className={cx("part-progress__label", areas?.label)}>
        <span>{part.label}</span> <span className="part-progress__value">{text}</span>
      </p>
      {/* Its words say it all: the drawing is for the eye. */}
      <span className={cx("part-progress__drawing", filled(part.value, WHOLE))} aria-hidden="true">
        <span className={cx("part-progress__track", areas?.track)} />
        <span className={cx("part-progress__bar", areas?.bar)} />
      </span>
    </div>
  );
}

// Rating -------------------------------------------------------------------------------------

function Rating({ part, root, behind }: PartProps<Of<"rating">>) {
  const t = useT();
  const { lang } = useMessages();
  const marks = Math.max(1, Math.ceil(part.of / 1000));
  const row = (name: string) => (
    <span className={name} aria-hidden="true">
      {Array.from({ length: marks }, (_, index) => (
        <Icon key={index} icon={part.icon ?? { name: "star" }} className={cx("part-rating__mark", part.look?.areas?.mark)} />
      ))}
    </span>
  );
  return (
    <div {...root}>
      {behind}
      <span className={cx("part-rating__marks", filled(part.value, marks * 1000))}>
        {row("part-rating__row")}
        {row("part-rating__row part-rating__row--full")}
      </span>
      <span className="visually-hidden">{t("parts-rating", { value: written(part.value, lang), of: written(part.of, lang) })}</span>
      {part.label !== undefined && part.label !== "" && <span className="part-rating__label">{part.label}</span>}
    </div>
  );
}

export const parts = { counter: Counter, progress: Progress, rating: Rating };
