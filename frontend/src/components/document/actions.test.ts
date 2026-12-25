import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// Read as text: the test environment does not lay anything out.
const css = readFileSync(resolve(process.cwd(), "src/components/document/document.css"), "utf8");

function rule(selector: string): string {
  const at = css.indexOf(`\n${selector} {`);
  return at === -1 ? "" : css.slice(at, css.indexOf("}", at));
}

describe("buttons that follow one another", () => {
  it("stand on one line, also where the first of them opens the document", () => {
    // The first node of a document has no margin above it and the next ones do.
    expect(rule(".ui-document > :first-child:where(:not(dialog))")).toMatch(/margin-block-start: 0;/u);
    expect(rule(".ui-document .ui-action")).toMatch(/display: inline-block;/u);
    expect(rule(".ui-document .ui-action")).toMatch(/vertical-align: bottom;/u);
  });

  it('have room beside "More" in a row of a narrow table', () => {
    expect(rule(".ui-actions:has(> .ui-more)")).toMatch(/min-inline-size: 10\.5rem;/u);
  });

  it("have one line, not two, between the sections and how something stands", () => {
    expect(rule(".ui-sections + .ui-accordion")).toMatch(/border-block-start: 0;/u);
    expect(rule(".ui-accordion + .ui-accordion")).toMatch(/border-block-start: 0;/u);
  });
});
