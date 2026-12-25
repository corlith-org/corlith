/** No page is forgotten by the accessibility checks (`e2e/accessible-pages.ts`). */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PAGES, PARTS, UNCHECKED } from "../e2e/accessible-pages";

const files = Object.keys(import.meta.glob(["./pages/**/*.tsx", "!./pages/**/*.test.tsx"]))
  .map((file) => file.replace("./pages/", "").replace(".tsx", ""))
  .toSorted();

const documented = new Set(
  [...readFileSync("../docs/PAGES.md", "utf8").matchAll(/`((?:Admin|Auth|Setup|Site)(?:\/[A-Z][A-Za-z]*)+)`/g)].map((match) => match[1] ?? ""),
);

describe("the accessibility checks", () => {
  it("have every page", () => {
    const listed = [...Object.keys(PAGES), ...Object.keys(UNCHECKED)];
    expect(files.filter((page) => !listed.includes(page) && !PARTS.includes(page))).toEqual([]);
    expect([...documented].filter((page) => !listed.includes(page))).toEqual([]);
  });

  it("have no page that is gone", () => {
    expect([...Object.keys(PAGES), ...Object.keys(UNCHECKED), ...PARTS].filter((page) => !files.includes(page))).toEqual([]);
  });

  it("leave out no page but the two a plugin's gate shows", () => {
    expect(Object.keys(UNCHECKED)).toEqual(["Auth/Pass", "Site/Closed"]);
    expect(Object.keys(UNCHECKED).filter((page) => page in PAGES)).toEqual([]);
  });

  it("are where they are said to be", () => {
    const missing = Object.entries(PAGES).flatMap(([page, check]) =>
      "spec" in check && !readFileSync(`e2e/${check.spec}`, "utf8").includes(check.check) ? [`${page}: ${check.check} in ${check.spec}`] : [],
    );
    expect(missing).toEqual([]);
    expect(Object.entries(PAGES).filter(([, check]) => "at" in check && check.at.length === 0)).toEqual([]);
  });
});
