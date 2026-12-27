import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { oneLayer } from "../../../e2e/design-proofs/layers";
import type { CatalogueData } from "../../lib/messages";
import { trimmed } from "./catalogue";
import { canvasSheets, withHead } from "./plugin";
import { demoPolicy } from "./policy";

const read = (path: string) => readFileSync(join(import.meta.dirname, path), "utf8");

const CATALOGUE: CatalogueData = {
  lang: "en",
  rtl: false,
  m: {
    "admin-used": "Used",
    "admin-single": "Single quotes",
    "admin-back": "Backticks",
    "admin-outer": [{ m: "admin-inner" }, { t: "-term", a: "short", x: { m: { s: "m" } } }],
    "admin-inner": [{ sel: { v: "n" }, k: [["one", [{ m: "admin-deep", a: "title" }]], ["other", "x"]], d: 1 }],
    "admin-deep.title": [{ f: "NUMBER", p: [{ m: "admin-argument" }] }],
    "admin-argument": [{ m: "admin-outer" }],
    "-term.short": "Term",
    "admin-unused": "Unused",
    "admin-used-more": "Unused too",
  },
};

describe("the demo's catalogue", () => {
  it("keeps the messages the code names and everything they refer to, and no others", () => {
    const code = ['t("admin-used");f(`admin-back`)', "x={a:'admin-single',b:\"admin-outer\",c:\"admin-absent\"}"];
    const cut = trimmed(CATALOGUE, code);
    expect(Object.keys(cut.m)).toEqual(["admin-used", "admin-single", "admin-back", "admin-outer", "admin-inner", "admin-deep.title", "admin-argument", "-term.short"]);
    expect(cut.m["admin-outer"]).toBe(CATALOGUE.m["admin-outer"]);
  });

  it("keeps the language and the direction, and finds ids that stand side by side", () => {
    const cut = trimmed({ ...CATALOGUE, lang: "ar", rtl: true }, new Set(['["admin-used","admin-single"]']));
    expect(cut).toEqual({ lang: "ar", rtl: true, m: { "admin-used": "Used", "admin-single": "Single quotes" } });
  });
});

describe("what the build adds", () => {
  it("serves Harbour's sheets in Corlith's layer, as a site does", () => {
    const harbour = JSON.parse(read("../../../../crates/corlith-design/samples/themes/harbour.json")) as { tokens: string; stylesheet: string };
    const layered = oneLayer({ app: "", tokens: harbour.tokens, theme: harbour.stylesheet });
    expect(canvasSheets()).toEqual({ tokens: layered.tokens, theme: layered.theme });
    expect(canvasSheets().theme).toContain("@layer corlith-look{");
  });

  it("puts the policy before every link and script, and the addresses where the page reads them", () => {
    const html = withHead('<html><head><meta charset="utf-8"><link rel="icon" href="data:,"><script type="module" src="./a.js"></script></head></html>', {
      messages: "./assets/m.json",
      tokens: "./assets/t.css",
      theme: "./assets/h.css",
    });
    const page = new DOMParser().parseFromString(html, "text/html");
    const policy = page.querySelector('meta[http-equiv="Content-Security-Policy"]');
    expect(policy?.getAttribute("content")).toBe(demoPolicy());
    expect(policy?.nextElementSibling?.matches("link[data-messages][href='./assets/m.json'][crossorigin]")).toBe(true);
    expect(page.querySelector('link[data-canvas-sheet="tokens"]')?.getAttribute("href")).toBe("./assets/t.css");
    expect(page.querySelector('link[data-canvas-sheet="theme"]')?.getAttribute("href")).toBe("./assets/h.css");
    expect(() => withHead("<html></html>", { messages: "", tokens: "", theme: "" })).toThrow("policy");
  });
});

describe("the demo's page", () => {
  // Parsed without scripts, so that the noscript's contents are elements.
  const page = new DOMParser().parseFromString(read("index.html"), "text/html");

  it("has no inline script or style", () => {
    expect(page.querySelectorAll("style, [style], script:not([src])")).toHaveLength(0);
    expect([...page.querySelectorAll("*")].flatMap((element) => element.getAttributeNames()).filter((name) => name.startsWith("on"))).toEqual([]);
  });

  it("says without JavaScript why, and where to go instead", () => {
    const part = page.querySelector("noscript");
    expect(part?.querySelectorAll("h1")).toHaveLength(1);
    expect([...(part?.querySelectorAll("a") ?? [])].map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
      ["Start your own site", "https://try.sites.corlith.org/"],
      ["See what the Page Designer does", "https://corlith.org/page-designer"],
    ]);
  });
});
