import type { ReactNode } from "react";
import type { Mark } from "../../../types/contract";
import type { DesignedMark, DesignedRun } from "../../../types/design";
import { RunView } from "../../CompositionView";
import { addressKind } from "./drawing";
import { PartsSheet } from "./PartsSheet";

/** The marks only designed fields have; the others are {@link RunView}'s. */
const ELEMENTS: Partial<Record<DesignedMark, "u" | "s" | "sup" | "sub">> = { underline: "u", strike: "s", raised: "sup", lowered: "sub" };

function DesignedRunView({ run: { link, colour, marks, text } }: { run: DesignedRun }) {
  let content: ReactNode = text;
  for (const mark of marks ?? []) {
    const Element = ELEMENTS[mark];
    content = Element === undefined ? content : <Element>{content}</Element>;
  }
  if (colour !== undefined) {
    content = (
      <span className={`run-${colour}`}>
        <PartsSheet />
        {content}
      </span>
    );
  }
  const run = { text, marks: marks?.filter((mark): mark is Mark => ELEMENTS[mark] === undefined) };
  // A telephone number or a place on the page, which other fields may not lead to.
  return link !== undefined && /^(tel:|#)/.test(link) && addressKind(link) === "plain" ? (
    <a href={link}>
      <RunView run={run}>{content}</RunView>
    </a>
  ) : (
    <RunView run={{ ...run, link }}>{content}</RunView>
  );
}

/** Runs as inline content (line breaks kept). */
export function Runs({ runs }: { runs: readonly DesignedRun[] }) {
  return (
    <>
      {runs.map((run, index) => (
        <DesignedRunView key={index} run={run} />
      ))}
    </>
  );
}
