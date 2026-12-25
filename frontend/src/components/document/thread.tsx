import type { ReactNode } from "react";
import { Badge, Time } from "../display";
import { PluginLink } from "./PluginLink";
import { isRecord, list, records, sitePath, text, type Untrusted } from "./values";

/** Deepest answers drawn (`MAX_ANSWER_LEVELS`). */
const MAX_LEVELS = 8;

type Draw = (nodes: unknown) => ReactNode;

const styleOf = (value: unknown) => (value === "date" || value === "relative" ? value : "date_time");

function EntryView({ entry, draw, level }: { entry: Untrusted; draw: Draw; level: number }) {
  const picture = isRecord(entry.picture) ? entry.picture : undefined;
  const src = picture === undefined ? null : sitePath(picture.src);
  const time = isRecord(entry.time) ? entry.time : undefined;
  const shown = time === undefined ? null : <Time value={text(time.at)} style={styleOf(time.show)} />;
  const answers = level < MAX_LEVELS ? records(entry.answers) : [];
  const name = text(entry.name);
  return (
    <li className="ui-post">
      <div className="ui-post__who">
        {src !== null && <img src={src} alt={text(picture?.alt)} width={40} height={40} loading="lazy" decoding="async" />}
        <p>
          {name !== "" && <strong dir="auto">{entry.href === undefined ? name : <PluginLink href={entry.href} byVisitor>{name}</PluginLink>}</strong>}
          {text(entry.mark) !== "" && <Badge>{text(entry.mark)}</Badge>}
          {shown !== null && <span className="ui-post__about">{time?.href === undefined ? shown : <PluginLink href={time.href}>{shown}</PluginLink>}</span>}
          {text(entry.detail) !== "" && (
            <span className="ui-post__about" dir="auto">
              {text(entry.detail)}
            </span>
          )}
        </p>
      </div>
      <div className="ui-post__said" dir="auto">
        {draw(entry.children)}
      </div>
      {list(entry.actions).length > 0 && <div className="ui-post__actions">{draw(entry.actions)}</div>}
      {list(entry.opened).length > 0 && <div className="ui-post__opened">{draw(entry.opened)}</div>}
      {answers.length > 0 && <Entries entries={answers} draw={draw} level={level + 1} />}
      {isRecord(entry.rest) && (
        <p className="ui-post__actions">
          <PluginLink href={entry.rest.href} className="btn btn--secondary">
            {text(entry.rest.text)}
          </PluginLink>
        </p>
      )}
    </li>
  );
}

function Entries({ entries, draw, level, label }: { entries: Untrusted[]; draw: Draw; level: number; label?: string }) {
  return (
    <ul className={level === 0 ? "ui-thread" : "ui-post__answers"} aria-label={label === "" ? undefined : label}>
      {entries.map((entry, index) => (
        <EntryView key={index} entry={entry} draw={draw} level={level} />
      ))}
    </ul>
  );
}

/** What people wrote to each other: a list of entries, with a list of answers in each. */
export function ThreadView({ node, draw }: { node: Untrusted; draw: Draw }) {
  return <Entries entries={records(node.entries)} draw={draw} level={0} label={text(node.label)} />;
}
