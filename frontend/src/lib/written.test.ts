import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { noted, pluralOf, recall, WRITTEN, writeDate, writeNumber, writtenTag } from "./written";

const NOON = new Date("2026-12-22T12:00:00Z");
const DAY = { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" } as const;

/** A document whose head has `tag`, parsed as a browser does. */
function documentWith(tag: string): Document {
  return new DOMParser().parseFromString(`<html><head>${tag}</head><body></body></html>`, "text/html");
}

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(dir, entry.name);
    return entry.isDirectory() ? sources(file) : /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) ? [file] : [];
  });
}

afterEach(() => {
  recall(documentWith(""));
  vi.restoreAllMocks();
});

describe("dates and numbers of a page", () => {
  it("are written in the browser as the server wrote them, whatever its language data", () => {
    const { drawn, written } = noted(() => [writeDate(NOON, "en", DAY), writeNumber(1234.5, "fr"), pluralOf(1, "en")]);
    expect(Object.keys(written)).toHaveLength(3);
    // A browser with other language data.
    const other = JSON.parse(JSON.stringify(written).replaceAll("12:00", "\u202f<12:00> & \\\"noon\\\"")) as typeof written;
    recall(documentWith(writtenTag(other) ?? ""));
    expect(writeDate(NOON, "en", DAY)).toBe(drawn[0]?.replace("12:00", '\u202f<12:00> & "noon"'));
    expect(writeNumber(1234.5, "fr")).toBe(drawn[1]);
    expect(pluralOf(1, "en")).toBe("one");
    // What the server did not write is the browser's own: another time zone, language or value.
    expect(writeDate(NOON, "en", { ...DAY, timeZone: "Asia/Tokyo" })).toContain("9:00");
    expect(writeNumber(2, "fr")).toBe("2");
  });

  it("are noted for one page only, also when drawing it fails", () => {
    expect(() => noted(() => { writeNumber(1, "en"); throw new Error("no"); })).toThrow("no");
    writeNumber(2, "en");
    expect(noted(() => writeNumber(3, "en")).written).toEqual({ "n|en|{}": { "3": "3" } });
    expect(writtenTag(noted(() => null).written)).toBeNull();
  });

  it("are the browser's own when what came along is malformed", () => {
    for (const content of ["", "{", "null", "[1]", '{"n|en|{}":null}', '{"n|en|{}":{"5":7}}']) {
      recall(documentWith(`<meta name="${WRITTEN}" content='${content}'>`));
      expect(writeNumber(5, "en"), content).toBe("5");
    }
  });

  it("are written nowhere else", () => {
    const root = path.resolve(import.meta.dirname, "..");
    const found = sources(root).filter((file) => /new Intl\.(?!Collator)|\.toLocale(Date|Time)?String\(/.test(readFileSync(file, "utf8")));
    expect(found.map((file) => path.relative(root, file).replaceAll(path.sep, "/")).sort()).toEqual([
      // How many digits a currency has.
      "components/document/answers.ts",
      // "3 days ago": only once the page is hydrated.
      "lib/format.ts",
      "lib/written.ts",
    ]);
  });
});
