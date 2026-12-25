import { useRef, useState } from "react";
import { Time } from "../display";
import { Clock, useLeft, type Unit } from "../parts/active/Clock";
import { Switch } from "../parts/basic/switch";
import { useWord } from "./context";
import { text, type Untrusted } from "./values";

const ALL: readonly Unit[] = ["days", "hours", "minutes", "seconds"];

/** The time left in the Page Designer's boxes, with the moment itself in words below them, where scripts run or not. */
export function CountdownView({ node }: { node: Untrusted }) {
  const word = useWord();
  const frame = useRef<HTMLDivElement>(null);
  const until = text(node.until);
  const end = Date.parse(until);
  const [stopped, setStopped] = useState(false);
  const left = useLeft(frame, end, { stopped });
  if (Number.isNaN(end)) {
    return null;
  }
  if (left === 0) {
    return <p className="ui-countdown">{text(node.after)}</p>;
  }
  return (
    <div ref={frame} className="ui-parts ui-countdown">
      <div role="timer" className="part-countdown">
        <Clock left={left} until={until} units={ALL} />
        <Switch moves={!stopped} onPress={() => { setStopped(!stopped); }} />
      </div>
      <p className="ui-muted">
        {word("until")} <Time value={until} />
      </p>
    </div>
  );
}
