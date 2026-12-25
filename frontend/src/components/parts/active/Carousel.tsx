/**
 * A row of slides: swiped or scrolled by the browser itself, with arrows, dots and a time to move
 * on by itself, which waits while the reader is at it and never starts for whoever wants less
 * motion. The Page Designer's slides and those of packages (`document/Slides.tsx`) are both this.
 */
import { useEffect, useRef, useState, type HTMLAttributes, type ReactNode } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { whenResized } from "../../../lib/resized";
import { onScreen } from "../../../lib/screens";
import { Icon } from "../basic/Icon";
import { SharedSheet } from "../basic/PartsSheet";
import { LESS_MOTION, Switch, useMatches } from "../basic/switch";

const NOWHERE = {};

export interface CarouselProps {
  /** Attributes of the whole. */
  root?: HTMLAttributes<HTMLElement>;
  behind?: ReactNode;
  label: string | undefined;
  total: number;
  nameOf: (index: number) => string;
  slide: (index: number) => ReactNode;
  /** Slides beside one another, and on which screens another number. */
  across?: number;
  acrossOn?: Readonly<Partial<Record<string, number>>>;
  /** After the last comes the first. */
  loops: boolean;
  /** Moves on by itself after so many milliseconds: the same for all, or for each slide its own. */
  every?: number | ((index: number) => number);
  arrows: boolean;
  dots: boolean;
  /** Something to choose a slide by in the place of its dot. */
  dot?: (index: number) => ReactNode;
  /** Classes of its areas. */
  areas?: { arrow?: string; dot?: string; slide?: string };
  /** One slide moves to the next; otherwise it is simply there. */
  smooth?: boolean;
  /** On the designer's canvas nothing moves by itself, and a press is the editor's. */
  canvas?: { opened: number | undefined };
}

export function Carousel({ root = {}, behind, label, total, nameOf, slide, across = 1, acrossOn = NOWHERE, loops, every, arrows, dots, dot, areas, smooth = true, canvas }: CarouselProps) {
  const t = useT();
  const frame = useRef<HTMLElement>(null);
  const track = useRef<HTMLDivElement>(null);
  const less = useMatches(frame, LESS_MOTION);
  const [now, setNow] = useState(0);
  /** What was pressed; until then the reader's settings decide. */
  const [pressed, setPressed] = useState<boolean | null>(null);
  /** Pointed at, or with the focus in it: it waits. */
  const [held, setHeld] = useState(false);
  const [said, setSaid] = useState("");
  /** Slides beside one another in this window: the stylesheet decides, so it is read from the page. */
  const [fits, setFits] = useState(across);
  // The one the row can begin with last.
  const last = Math.max(0, total - fits);
  const plays = every !== undefined && last > 0;
  const goes = plays && canvas === undefined && less !== null && (pressed ?? !less);

  const show = (index: number, moves = smooth && less === false) => {
    const row = track.current;
    const [first, slide] = [row?.children[0], row?.children[index]] as (HTMLElement | undefined)[];
    if (row && first && slide) {
      // To the left of the first one where the page is read from right to left.
      row.scrollTo({ left: slide.offsetLeft - first.offsetLeft, behavior: moves ? "smooth" : "instant" });
    }
  };
  /** From one slide to the next, in pixels. */
  const pace = (row: HTMLElement) => {
    const [first, second] = Array.from(row.children) as (HTMLElement | undefined)[];
    return Math.max(1, first && second ? Math.abs(second.offsetLeft - first.offsetLeft) : row.clientWidth);
  };
  useEffect(() => {
    const row = track.current;
    const view = row?.ownerDocument.defaultView;
    if (!row || !view || row.children.length < 2) {
      return;
    }
    const read = () => {
      const [first, second] = Array.from(row.children) as (HTMLElement | undefined)[];
      // Without a layout there is nothing to read, nor before the stylesheet puts the slides beside one another.
      if (row.clientWidth > 0 && first?.offsetLeft !== second?.offsetLeft) {
        setFits(Math.max(1, Math.round(row.clientWidth / pace(row))));
      }
    };
    read();
    view.addEventListener("resize", read);
    // Its stylesheet may come after it.
    const end = whenResized(row, read);
    return () => {
      end();
      view.removeEventListener("resize", read);
    };
  }, [across, acrossOn]);
  const step = (by: number) => {
    const next = now + by;
    return next < 0 ? (loops ? last : 0) : next > last ? (loops ? 0 : last) : next;
  };
  const press = (index: number) => {
    setPressed(false);
    show(index);
    setSaid(nameOf(index));
  };
  const advance = useRef<() => void>(() => undefined);
  useEffect(() => {
    advance.current = () => {
      if (step(1) === now) {
        setPressed(false);
      } else {
        show(step(1));
      }
    };
  });
  const stands = typeof every === "function" ? every(now) : every;
  useEffect(() => {
    const view = frame.current?.ownerDocument.defaultView;
    if (!goes || held || !view) {
      return;
    }
    const timer = view.setInterval(() => {
      advance.current();
    }, stands);
    return () => {
      view.clearInterval(timer);
    };
  }, [goes, held, stands, now]);
  const opened = canvas?.opened;
  useEffect(() => {
    if (opened !== undefined && opened >= 0) {
      show(opened, false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- when another one is chosen on the canvas.
  }, [opened]);

  const opensAt = (index: number) => (canvas === undefined ? undefined : { "data-opens": index });
  const arrow = (by: 1 | -1) => (
    <button
      type="button"
      className={cx("part-tool part-carousel__arrow", `part-carousel__arrow--${by === 1 ? "next" : "previous"}`, areas?.arrow)}
      aria-label={t(by === 1 ? "common-next" : "common-previous")}
      aria-disabled={step(by) === now || undefined}
      {...opensAt(step(by))}
      onClick={() => {
        press(step(by));
      }}
    >
      <Icon icon={{ name: by === 1 ? "chevron-right" : "chevron-left" }} />
    </button>
  );
  return (
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- it only waits while it is pointed at or used
    <section
      {...root}
      ref={frame}
      className={cx(root.className, across > 1 && `part-carousel--across-${across}`, ...Object.entries(acrossOn).map(([device, number]) => `${onScreen("part-carousel", device)}-${number}`))}
      aria-roledescription={t("parts-carousel")}
      aria-label={label}
      onPointerEnter={() => { setHeld(true); }}
      onPointerLeave={() => { setHeld(false); }}
      onFocus={() => { setHeld(true); }}
      onBlur={() => { setHeld(false); }}
    >
      <SharedSheet />
      {behind}
      <div className="part-carousel__frame">
        {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- the row is scrolled with the arrow keys, by the browser itself */}
        <div ref={track} role="group" aria-label={label} tabIndex={0} className={cx("part-carousel__row", !arrows && !dots && "part-carousel__row--bar")}
          onScroll={({ currentTarget: row }) => {
            setNow(Math.min(last, Math.round(Math.abs(row.scrollLeft) / pace(row))));
          }}
        >
          {Array.from({ length: total }, (_, index) => (
            <div key={index} role="group" aria-roledescription={t("parts-slide")} aria-label={nameOf(index)} data-now={index === now || undefined} className={cx("part-carousel__slide", areas?.slide)}>
              {slide(index)}
            </div>
          ))}
        </div>
        {arrows && last > 0 && (
          <>
            {arrow(-1)}
            {arrow(1)}
          </>
        )}
      </div>
      {((dots && last > 0) || plays) && (
        <div className="part-carousel__bar">
          {plays && <Switch moves={goes} className="part-carousel__switch" onPress={() => { setPressed(!goes); }} />}
          {dots &&
            Array.from({ length: total }, (_, index) => (
              <button key={index} type="button" className={cx(dot === undefined ? "part-carousel__dot" : "part-carousel__picture", areas?.dot)} aria-label={nameOf(index)} aria-pressed={index === now} hidden={index > last} {...opensAt(index)} onClick={() => { press(index); }}>{dot?.(index)}</button>
            ))}
        </div>
      )}
      <p role="status" className="visually-hidden">{said}</p>
    </section>
  );
}
