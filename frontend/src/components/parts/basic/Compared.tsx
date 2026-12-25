/** Two pictures of one thing, one over the other, with a line between them to draw across: the Page Designer's part and the node of packages. */
import { useEffect, useRef, useState, type HTMLAttributes, type ReactNode } from "react";
import { cx } from "../../../lib/cx";
import { SharedSheet } from "./PartsSheet";

interface Side {
  picture: ReactNode;
  label: string;
}

export interface ComparedProps {
  root?: HTMLAttributes<HTMLElement>;
  before: Side;
  after: Side;
  /** How much of the first is shown, in per cent. */
  start: number;
  /** What the line changes, for who cannot see it. */
  label: string;
  /** The line lies across and is drawn up and down. */
  upright?: boolean;
  handle?: string;
}

export function Compared({ root = {}, before, after, start, label, upright = false, handle }: ComparedProps) {
  const [at, setAt] = useState(start);
  const frame = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // Through the object model: a `style` attribute in markup is against the site's policy.
    frame.current?.style.setProperty("--at", `${at}%`);
  }, [at]);
  return (
    <div {...root} ref={frame} className={cx(root.className, upright && "part-compare--upright")}>
      <SharedSheet />
      {[before, after].map((side, index) => (
        <figure key={index}>
          {side.picture}
          {side.label !== "" && <figcaption>{side.label}</figcaption>}
        </figure>
      ))}
      <span className={cx("part-compare__handle", handle)} aria-hidden="true" />
      {/* It covers the pictures and is not seen: a finger, a mouse and the arrow keys all move it. */}
      <input
        type="range"
        min={0}
        max={100}
        value={at}
        aria-label={label}
        onChange={(event) => {
          setAt(event.target.valueAsNumber);
        }}
      />
    </div>
  );
}
