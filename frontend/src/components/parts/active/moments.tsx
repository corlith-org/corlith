/** A countdown, and words that change: what goes by the clock. What it says is in the page from the beginning, read once. */
import { useEffect, useRef, useState } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { LinkTo, type Of, type PartProps } from "../basic";
import { LESS_MOTION, Switch, useMatches } from "../basic/switch";
import { Clock, useLeft } from "./Clock";

function Countdown({ part, drawing, root, behind }: PartProps<Of<"countdown">>) {
  const t = useT();
  const frame = useRef<HTMLDivElement>(null);
  const still = drawing.canvas !== undefined;
  /** Seconds go by of themselves: there is a button that stops them. */
  const ticks = part.units.includes("seconds");
  const [stopped, setStopped] = useState(false);
  const left = useLeft(frame, Date.parse(part.until), { still, stopped });
  const over = !still && (left === null ? part.over === true : left <= 0);
  if (over) {
    const { then } = part;
    if ("hide" in then) {
      return null;
    }
    return (
      <div {...root} className={cx(root.className, "part-countdown--over")}>
        {behind}
        {"text" in then ? (
          <p>
            <drawing.Runs runs={then.text} />
          </p>
        ) : (
          <LinkTo link={then.link} className="part-button">
            {t("parts-go-on")}
          </LinkTo>
        )}
      </div>
    );
  }
  return (
    <div {...root} ref={frame} role="timer">
      {behind}
      <Clock left={left} until={part.until} units={part.units} areas={part.look?.areas} />
      {ticks && <Switch moves={!stopped && !still} onPress={() => { setStopped(!stopped); }} />}
    </div>
  );
}

/** How long a word stands, and how long a letter takes to type, in milliseconds. */
const WORD_TIME = 2600;
const LETTER_TIME = 70;

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function ChangingText({ part, drawing, root, behind }: PartProps<Of<"changing_text">>) {
  const frame = useRef<HTMLDivElement>(null);
  const less = useMatches(frame, LESS_MOTION);
  const [now, setNow] = useState(0);
  const [pressed, setPressed] = useState<boolean | null>(null);
  /** How many letters of the word are typed; `null`: all. */
  const [letters, setLetters] = useState<number | null>(null);
  const { words, how, level } = part;
  const last = words.length - 1;
  const can = last > 0 && drawing.canvas === undefined;
  const goes = can && less !== null && (pressed ?? !less);
  const word = Array.from(words[Math.min(now, last)] ?? "");
  // Asked for all the same, the words change without moving.
  const types = how === "typed" && less === false;
  const length = word.length;

  useEffect(() => {
    const view = frame.current?.ownerDocument.defaultView;
    if (!goes || !view) {
      return;
    }
    const typing = letters !== null && letters < length;
    const timer = view.setTimeout(
      () => {
        if (typing) {
          setLetters(letters + 1);
        } else if (now === last && part.loop !== true) {
          setPressed(false);
        } else {
          setNow(now === last ? 0 : now + 1);
          setLetters(types ? 0 : null);
        }
      },
      typing ? LETTER_TIME : WORD_TIME,
    );
    return () => {
      view.clearTimeout(timer);
    };
  }, [goes, letters, length, now, last, types, part.loop]);

  const press = () => {
    // From the beginning, when it had come to its end.
    if (!goes && now === last && part.loop !== true) {
      setNow(0);
    }
    setLetters(null);
    setPressed(!goes);
  };
  const Tag = level === undefined ? "p" : (HEADINGS[level - 1] ?? "h6");
  return (
    <div {...root} ref={frame} data-level={level}>
      {behind}
      <Tag className="part-changing_text__line">
        {part.before !== undefined && part.before !== "" && `${part.before} `}
        <span className="part-changing_text__all">{words.join(", ")}</span>
        {/* All of them, one over the other: the line is as wide as the longest, and stays so. */}
        <span className={cx("part-changing_text__words", less === false && `part-changing_text__words--${how}`, now > 0 && "part-changing_text__words--moved", part.look?.areas?.word)} aria-hidden="true">
          {words.map((text, index) => (
            <span key={index} className={cx(index === now && "part-changing_text__now")}>
              {index === now && letters !== null && letters < length ? (
                <>
                  {word.slice(0, letters).join("")}
                  <span className="part-changing_text__rest">{word.slice(letters).join("")}</span>
                </>
              ) : (
                text
              )}
            </span>
          ))}
        </span>
        {part.after !== undefined && part.after !== "" && ` ${part.after}`}
      </Tag>
      {last > 0 && <Switch moves={goes} className="part-changing_text__switch" onPress={press} />}
    </div>
  );
}

export const parts = { countdown: Countdown, changing_text: ChangingText };
