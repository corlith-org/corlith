/** The bounds of single values, as `crates/corlith-composition/src/check.rs` has them, held here so that a paste is one the server takes. */
import type { DesignedRun } from "../../types/design";
import { linkProblem } from "../../lib/composition";
import { TABLE } from "../compile/compile";

export const RUN_CHARS = 10_000;
export const RUNS = 500;
export const CODE_BYTES = 64 * 1024;
export const SHORT_CHARS = 512;
export const NAME_CHARS = 128;
/** The usual settings of a field; one with narrower ones says so when the page is saved. */
export const LIST_ITEMS = 200;
export const TABLE_ROWS = 50;
export const TABLE_COLUMNS = 8;
export const COLUMNS = 3;
/** A limit of the table, which has every one that is asked for (`src/types/design.test.ts`). */
export const tableLimit = (name: string): number => TABLE.limits[name] ?? 0;
/** Titles of tabs on a ring. */
export const ON_RING = 8;
export const ITEMS = tableLimit("items");
/** More than this is not read at all: a working copy holds 1 MiB, and markup is mostly not words. */
export const MOST_PASTED = 8 * 1024 * 1024;

/** Whether a text may lead to `href`: also the host has to be there, as `is_web_address` of the server asks. */
export function mayLink(href: string, rules: Parameters<typeof linkProblem>[1]): boolean {
  return linkProblem(href, rules, () => "no") === null && !/^https?:\/\/(?:[^/?#]*@)?(?:[:/?#]|$)/i.test(href.trim());
}

/** `runs` as texts that are each within the limits, broken at a space where there is one. */
export function withinLimits(runs: readonly DesignedRun[]): DesignedRun[][] {
  const out: DesignedRun[][] = [];
  let now: DesignedRun[] = [];
  const flush = () => {
    if (now.length > 0) {
      out.push(now);
      now = [];
    }
  };
  for (const run of runs) {
    let { text } = run;
    while (text.length > RUN_CHARS) {
      const space = text.lastIndexOf(" ", RUN_CHARS);
      const half = /[\uD800-\uDBFF]/.test(text.charAt(RUN_CHARS - 1)) ? 1 : 0;
      const at = space > 0 ? space : RUN_CHARS - half;
      now.push({ ...run, text: text.slice(0, at) });
      flush();
      text = text.slice(at).trimStart();
    }
    if (text !== "") {
      now.push({ ...run, text });
    }
    if (now.length === RUNS) {
      flush();
    }
  }
  flush();
  return out;
}

/** As much of `text` as fits in `most` bytes, never half a character. */
export function cutBytes(text: string, most: number): string {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= most) {
    return text;
  }
  let end = most;
  while (((bytes[end] ?? 0) & 0xc0) === 0x80) {
    end -= 1;
  }
  return new TextDecoder().decode(bytes.subarray(0, end));
}

/** Names no anchor may take (`check_design.rs`, held equal by a test): an element's id becomes a global name. */
const RESERVED = new Set(("about alert all anchors app body caches children close closed config confirm console content cookie crypto customElements data design document domain embeds event external fetch find focus forms frames global head history images inertia length links location main module name navigation navigator open opener origin page parent performance plugins print process prompt react referrer require root screen scripts scroll self status stop title top undefined url vite window").split(" "));
const RESERVED_STARTS = ["corlith-", "corlith_", "design-", "part-", "result-", "step-up"];

export function isReservedAnchor(name: string): boolean {
  return RESERVED.has(name) || RESERVED_STARTS.some((start) => name.startsWith(start));
}

/** The most a designed page may take when it is saved (`MAX_DESIGNED_BYTES` of the model). */
export const MOST_DESIGNED_BYTES = 768 * 1024;

/** The first `most` characters of `text`, counted as the server does. */
export function cutChars(text: string, most: number): string {
  const chars = Array.from(text);
  return chars.length <= most ? text : chars.slice(0, most).join("");
}
