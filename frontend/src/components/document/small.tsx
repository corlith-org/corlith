import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useMessages } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import { Button } from "../Button";
import { Time, useHydrated } from "../display";
import { useWord } from "./context";
import { number, text, whole, type Untrusted } from "./values";
import { writeNumber } from "../../lib/written";

const STAR = "M12 2l3 6.6 7.2.8-5.4 4.9 1.5 7.1L12 17.8 5.7 21.4l1.5-7.1L1.8 9.4 9 8.6z";

/** Stars, filled as far as the rating goes, with the rating in words. */
export function RatingView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { lang } = useMessages();
  const max = whole(node.max ?? 5, 1, 10);
  const value = Math.min(max, Math.max(0, number(node.value) ?? 0));
  const count = number(node.count);
  const stars = Array.from({ length: max }, (_, index) => <path key={index} d={STAR} transform={`translate(${String(index * 24)} 0)`} />);
  const width = max * 24;
  return (
    <p className="ui-rating">
      <svg viewBox={`0 0 ${String(width)} 24`} width={width} height={24} aria-hidden="true" focusable="false">
        <g className="ui-rating__empty">{stars}</g>
        <svg width={value * 24} height={24} viewBox={`0 0 ${String(value * 24)} 24`} overflow="hidden">
          <g className="ui-rating__full">{stars}</g>
        </svg>
      </svg>
      <span>{word("stars", { value: writeNumber(value, lang, { maximumFractionDigits: 1 }), max })}</span>
      {count !== undefined && <span className="ui-muted">{word("reviews", { count })}</span>}
    </p>
  );
}

export function ProgressView({ node }: { node: Untrusted }) {
  const { lang } = useMessages();
  const id = useId();
  const max = Math.max(number(node.max) ?? 1, Number.MIN_VALUE);
  const value = Math.min(max, Math.max(0, number(node.value) ?? 0));
  const percent = writeNumber(value / max, lang, { style: "percent", maximumFractionDigits: 0 });
  return (
    <div className="ui-progress">
      <label htmlFor={id}>{text(node.label)}</label>
      <span className="ui-progress__value" aria-hidden="true">
        {percent}
      </span>
      <progress id={id} max={max} value={value}>
        {percent}
      </progress>
    </div>
  );
}

const pad = (value: number) => String(value).padStart(2, "0");

/** The date without scripts; the time left with them. Not announced as it changes. */
export function CountdownView({ node }: { node: Untrusted }) {
  const word = useWord();
  const hydrated = useHydrated();
  const until = Date.parse(text(node.until));
  const [now, setNow] = useState(() => Date.now());
  const over = now >= until;
  useEffect(() => {
    if (over || Number.isNaN(until)) {
      return undefined;
    }
    const timer = setInterval(() => {
      setNow(Date.now());
    }, 1000);
    return () => {
      clearInterval(timer);
    };
  }, [over, until]);
  if (Number.isNaN(until)) {
    return null;
  }
  if (hydrated && over) {
    return <p className="ui-countdown">{text(node.after)}</p>;
  }
  const seconds = Math.max(0, Math.floor((until - now) / 1000));
  return (
    <p className="ui-countdown">
      {hydrated && (
        <span role="timer" className="ui-countdown__left">
          {word("countdown", {
            days: Math.floor(seconds / 86_400),
            hours: pad(Math.floor(seconds / 3600) % 24),
            minutes: pad(Math.floor(seconds / 60) % 60),
            seconds: pad(seconds % 60),
          })}
        </span>
      )}{" "}
      <span className="ui-muted">
        {word("until")} <Time value={text(node.until)} />
      </span>
    </p>
  );
}

/** Text to copy: always there to be selected, with a button where the browser can copy. */
export function CopyView({ node }: { node: Untrusted }) {
  const word = useWord();
  const hydrated = useHydrated();
  const id = useId();
  const [said, setSaid] = useState("");
  const value = text(node.text);
  return (
    <div className="ui-copy">
      <label htmlFor={id} className="field__label">
        {text(node.label)}
      </label>
      <div className="ui-copy__row">
        <input
          id={id}
          className="input input--code"
          readOnly
          value={value}
          onFocus={(event) => {
            event.target.select();
          }}
        />
        {hydrated && (
          <Button
            onClick={() => {
              const copied = (navigator.clipboard as Clipboard | undefined)?.writeText(value) ?? Promise.reject(new Error("no clipboard"));
              copied.then(
                () => {
                  setSaid(word("copied"));
                },
                () => {
                  setSaid(word("copy-failed"));
                },
              );
            }}
          >
            {word("copy")}
          </Button>
        )}
      </div>
      <p role="status" className="field__description">
        {said}
      </p>
    </div>
  );
}

export interface Panel {
  title: string;
  content: ReactNode;
}

/** Without scripts, every panel under its title; with them, one at a time. */
export function TabsView({ panels, heading: Heading }: { panels: Panel[]; heading: "h2" | "h3" | "h4" | "h5" | "h6" }) {
  const hydrated = useHydrated();
  const id = useId();
  const [chosen, setChosen] = useState(0);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  if (!hydrated) {
    return (
      <div className="ui-tabs">
        {panels.map((panel, index) => (
          <section key={index}>
            <Heading>{panel.title}</Heading>
            {panel.content}
          </section>
        ))}
      </div>
    );
  }
  const onKeyDown = (event: KeyboardEvent) => {
    const rtl = document.documentElement.dir === "rtl";
    const steps: Record<string, number> = { ArrowRight: rtl ? -1 : 1, ArrowLeft: rtl ? 1 : -1 };
    const by = steps[event.key];
    const to = event.key === "Home" ? 0 : event.key === "End" ? panels.length - 1 : by === undefined ? null : (chosen + by + panels.length) % panels.length;
    if (to !== null) {
      event.preventDefault();
      setChosen(to);
      tabs.current[to]?.focus();
    }
  };
  return (
    <div className="ui-tabs">
      <div role="tablist" className="ui-tabs__list">
        {panels.map((panel, index) => (
          <button
            key={index}
            ref={(element) => {
              tabs.current[index] = element;
            }}
            type="button"
            role="tab"
            id={`${id}-tab-${String(index)}`}
            aria-controls={`${id}-panel-${String(index)}`}
            aria-selected={index === chosen}
            tabIndex={index === chosen ? 0 : -1}
            className={cx("ui-tabs__tab", index === chosen && "ui-tabs__tab--chosen")}
            onClick={() => {
              setChosen(index);
            }}
            onKeyDown={onKeyDown}
          >
            {panel.title}
          </button>
        ))}
      </div>
      {panels.map((panel, index) => (
        // Reached after its tab, also when nothing inside takes the focus.
        /* eslint-disable jsx-a11y/no-noninteractive-tabindex */
        <div
          key={index}
          role="tabpanel"
          id={`${id}-panel-${String(index)}`}
          aria-labelledby={`${id}-tab-${String(index)}`}
          tabIndex={0}
          hidden={index !== chosen}
          className="ui-tabs__panel"
        >
          {panel.content}
        </div>
        /* eslint-enable jsx-a11y/no-noninteractive-tabindex */
      ))}
    </div>
  );
}
