/**
 * Dates and numbers as text, the same on the server and in the browser.
 *
 * `Intl` writes by the language data it was built with, and that differs: Safari has
 * "22 Dec 2026 at 16:22" where Node has "22 Dec 2026, 16:22". React then finds another text
 * than the server's and draws the whole page again. So the render service notes what it wrote
 * ({@link noted}) and sends it along in the page's head, and the browser writes the same
 * ({@link recall}). Everything a public page shows goes through here (`written.test.ts` checks
 * that nothing else calls `Intl`).
 */

/** By format (kind, language, options), then by value: the text. */
export type Written = Record<string, Record<string, string>>;

/** The head's `<meta>` that carries what the server wrote. */
export const WRITTEN = "corlith-written";

/** Formatters kept for reuse; options may come from a package (a currency), so not without end. */
const KEPT = 300;
const formats = new Map<string, (value: number) => string>();

let notes: Map<string, Map<string, string>> | null = null;
let sent = new Map<string, Map<string, string>>();

function write(key: string, value: number, make: () => (value: number) => string): string {
  const name = String(value);
  const known = sent.get(key)?.get(name);
  if (known !== undefined) {
    return known;
  }
  let format = formats.get(key);
  if (format === undefined) {
    format = make();
    if (formats.size >= KEPT) {
      formats.clear();
    }
    formats.set(key, format);
  }
  const text = format(value);
  if (notes !== null) {
    const same = notes.get(key) ?? new Map<string, string>();
    notes.set(key, same.set(name, text));
  }
  return text;
}

const keyOf = (kind: string, lang: string | undefined, options: object): string => `${kind}|${lang ?? ""}|${JSON.stringify(options)}`;

/** `value` in `lang` (the browser's language when `undefined`). */
export function writeNumber(value: number, lang: string | undefined, options: Intl.NumberFormatOptions = {}): string {
  return write(keyOf("n", lang, options), value, () => {
    const format = new Intl.NumberFormat(lang, options);
    return (each) => format.format(each);
  });
}

/** `date` in `lang`; in the reader's time zone unless `options` name one. Throws on an invalid date. */
export function writeDate(date: Date, lang: string | undefined, options: Intl.DateTimeFormatOptions): string {
  return write(keyOf("d", lang, options), date.getTime(), () => {
    const format = new Intl.DateTimeFormat(lang, options);
    return (each) => format.format(each);
  });
}

/** Which plural form `value` takes in `lang`. */
export function pluralOf(value: number, lang: string): string {
  return write(keyOf("p", lang, {}), value, () => {
    const rules = new Intl.PluralRules(lang);
    return (each) => rules.select(each);
  });
}

/**
 * What `draw` returns, and every text written meanwhile. `draw` must not wait for anything:
 * the notes of two pages would mix.
 */
export function noted<T>(draw: () => T): { drawn: T; written: Written } {
  const mine = new Map<string, Map<string, string>>();
  notes = mine;
  try {
    const drawn = draw();
    return { drawn, written: Object.fromEntries([...mine].map(([key, texts]) => [key, Object.fromEntries(texts)])) };
  } finally {
    notes = null;
  }
}

/** The head element that carries `written`; `null` when nothing was. */
export function writtenTag(written: Written): string | null {
  if (Object.keys(written).length === 0) {
    return null;
  }
  const content = JSON.stringify(written).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return `<meta name="${WRITTEN}" content="${content}">`;
}

/** From here on, write what the server wrote in `doc` as it did. Anything malformed is ignored. */
export function recall(doc: Document): void {
  sent = new Map();
  const content = doc.head.querySelector(`meta[name="${WRITTEN}"]`)?.getAttribute("content");
  if (!content) {
    return;
  }
  try {
    for (const [key, texts] of Object.entries(JSON.parse(content) as Record<string, unknown>)) {
      if (typeof texts === "object" && texts !== null) {
        sent.set(key, new Map(Object.entries(texts).filter((each): each is [string, string] => typeof each[1] === "string")));
      }
    }
  } catch {
    // The browser's own texts, as without the server's.
  }
}
