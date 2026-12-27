/**
 * The demo's copy of the interface catalogue: only what its code can show. The admin catalogue
 * holds every screen's text, and the demo is one screen.
 */
import type { CatalogueData, Pattern } from "../../lib/messages.ts";

/**
 * A quoted word, as a minified script writes a message id. The closing quote is not consumed, so
 * that it can open the next match: keeping a message too many costs bytes, one too few shows its id.
 */
const QUOTED = /["'`](-?[A-Za-z][A-Za-z0-9_.-]*)(?=["'`])/g;

/** The keys of the messages and terms `value` (a pattern, or a part of one) refers to. */
function references(value: unknown): string[] {
  if (typeof value !== "object" || value === null) {
    return [];
  }
  const inner = Object.values(value).flatMap(references);
  const { m, t, a } = value as Record<string, unknown>;
  const name = typeof m === "string" ? m : typeof t === "string" ? t : null;
  return name === null ? inner : [typeof a === "string" ? `${name}.${a}` : name, ...inner];
}

/**
 * `catalogue` with the messages whose ids are string literals in `code`, and everything those
 * refer to. Ids are always literals, never built at run time (`src/i18n.test.ts`).
 */
export function trimmed(catalogue: CatalogueData, code: Iterable<string>): CatalogueData {
  const has = (key: string) => Object.hasOwn(catalogue.m, key);
  const wanted: string[] = [];
  for (const source of code) {
    for (const match of source.matchAll(QUOTED)) {
      wanted.push(match[1] ?? "");
    }
  }
  const kept = new Set<string>();
  while (wanted.length > 0) {
    const key = wanted.pop() ?? "";
    if (!kept.has(key) && has(key)) {
      kept.add(key);
      wanted.push(...references(catalogue.m[key]));
    }
  }
  const m: Record<string, Pattern> = Object.fromEntries(Object.entries(catalogue.m).filter(([key]) => kept.has(key)));
  return { lang: catalogue.lang, rtl: catalogue.rtl, m };
}
