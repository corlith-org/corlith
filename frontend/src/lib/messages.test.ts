import { describe, expect, it, vi } from "vitest";
import { catalogueHref, emptyMessages, fallbackMessages, isCatalogue, loadMessages, Messages, messageId, setFallbackMessages, type CatalogueData } from "./messages";

const CATALOGUE: CatalogueData = {
  lang: "en",
  rtl: false,
  m: {
    plain: "Just text",
    hello: ["Hello, ", { v: "name" }, "!"],
    count: [
      {
        sel: { v: "n" },
        k: [
          [0, "No items"],
          ["one", "One item"],
          ["other", [{ v: "n" }, " items"]],
        ],
        d: 2,
      },
    ],
    kind: [{ sel: { v: "kind" }, k: [["page", "a page"], ["other", "something"]], d: 1 }],
    fixed: [{ f: "NUMBER", p: [{ v: "n" }], o: { minimumFractionDigits: { n: 2 }, useGrouping: { s: "false" }, currency: { s: "EUR" } } }],
    percent: [{ f: "NUMBER", p: [{ v: "n" }], o: { style: { s: "percent" } } }],
    when: [{ f: "DATETIME", p: [{ v: "at" }], o: { dateStyle: { s: "long" }, timeStyle: { s: "none" } } }],
    moment: [{ v: "at" }],
    "-brand": "Corlith",
    "-brand.case": "corlith",
    "-greet": ["Hi ", { v: "who" }],
    brand: ["Made with ", { t: "-brand" }, " (", { t: "-brand", a: "case" }, ")"],
    termArgs: [{ t: "-greet", x: { who: { s: "you" } } }],
    numberArg: [{ t: "-greet", x: { who: { n: 3 } } }],
    ref: ["See: ", { m: "plain" }, " / ", { m: "other", a: "attr" }],
    "other.attr": "Attribute",
    literal: ["Pick ", { s: "{" }, " ", { n: 1.5 }],
    unknownFn: [{ f: "EXEC", p: [] }],
    wrongArg: [{ f: "NUMBER", p: [{ s: "x" }] }],
    noArg: [{ f: "DATETIME", p: [] }],
    selfish: ["Me: ", { m: "selfish" }],
    dangling: [{ m: "nowhere" }],
    empty: [{ sel: { v: "n" }, k: [], d: 0 }],
    stringNumber: [{ sel: { s: "few" }, k: [["few", "few!"], ["other", "other"]], d: 1 }],
    dateSelector: [{ sel: { v: "at" }, k: [["other", "dated"]], d: 0 }],
  },
};

const messages = new Messages(CATALOGUE);

describe("Messages", () => {
  it("formats text, variables and missing pieces", () => {
    expect(messages.lang).toBe("en");
    expect(messages.rtl).toBe(false);
    expect(messages.has("plain")).toBe(true);
    expect(messages.has("toString")).toBe(false);
    expect(messages.format("plain")).toBe("Just text");
    expect(messages.format("hello", { name: "Ada" })).toBe("Hello, Ada!");
    expect(messages.format("hello")).toBe("Hello, {$name}!");
    expect(messages.format("missing")).toBe("missing");
    expect(messages.format("constructor")).toBe("constructor");
  });

  it("chooses plural and other variants", () => {
    expect(messages.format("count", { n: 0 })).toBe("No items");
    expect(messages.format("count", { n: 1 })).toBe("One item");
    expect(messages.format("count", { n: 1234 })).toBe("1,234 items");
    expect(messages.format("kind", { kind: "page" })).toBe("a page");
    expect(messages.format("kind", { kind: "else" })).toBe("something");
    expect(messages.format("empty", { n: 1 })).toBe("");
    expect(messages.format("stringNumber")).toBe("few!");
    expect(messages.format("dateSelector", { at: new Date(0) })).toBe("dated");
  });

  it("formats numbers and dates the language's way", () => {
    expect(messages.format("fixed", { n: 1234 })).toBe("1234.00");
    expect(messages.format("percent", { n: 0.5 })).toBe("50%");
    const at = new Date(Date.UTC(2026, 0, 5, 12, 0, 0));
    expect(messages.format("when", { at })).toBe(new Intl.DateTimeFormat("en", { dateStyle: "long" }).format(at));
    expect(messages.format("moment", { at })).toBe(new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(at));
    // Formatters are kept per option set.
    expect(messages.format("fixed", { n: 1 })).toBe("1.00");
    expect(messages.format("when", { at })).toContain("2026");
    const french = new Messages({ ...CATALOGUE, lang: "fr" });
    expect(french.format("count", { n: 1234 })).toBe("1 234 items");
    expect(french.format("count", { n: 1 })).toBe("One item");
  });

  it("follows references and terms, within bounds", () => {
    expect(messages.format("brand")).toBe("Made with Corlith (corlith)");
    expect(messages.format("termArgs", { who: "ignored" })).toBe("Hi you");
    expect(messages.format("numberArg")).toBe("Hi 3");
    expect(messages.format("ref")).toBe("See: Just text / Attribute");
    expect(messages.format("literal")).toBe("Pick { 1.5");
    expect(messages.format("selfish")).toBe("Me: {selfish}");
    expect(messages.format("dangling")).toBe("{nowhere}");
    expect(messages.format("unknownFn")).toBe("EXEC()");
    expect(messages.format("wrongArg")).toBe("NUMBER()");
    expect(messages.format("noArg")).toBe("DATETIME()");
  });

  it("stops expanding at its placeable budget and reference depth", () => {
    const m: Record<string, CatalogueData["m"][string]> = { l0: "xxxxxxxxxx" };
    for (let level = 1; level <= 30; level += 1) {
      m[`l${String(level)}`] = [{ m: `l${String(level - 1)}` }, { m: `l${String(level - 1)}` }];
    }
    const bomb = new Messages({ lang: "en", rtl: false, m });
    expect(bomb.format("l30").length).toBeLessThan(5000);
    const deep: Record<string, CatalogueData["m"][string]> = { d0: "end" };
    for (let level = 1; level <= 20; level += 1) {
      deep[`d${String(level)}`] = [{ m: `d${String(level - 1)}` }];
    }
    expect(new Messages({ lang: "en", rtl: false, m: deep }).format("d20")).toMatch(/^\{d\d+\}$/);
  });

  it("isolates placeables in right-to-left languages", () => {
    const arabic = new Messages({ lang: "ar", rtl: true, m: { hi: ["مرحبا ", { v: "name" }] } });
    expect(arabic.rtl).toBe(true);
    expect(arabic.format("hi", { name: "Ada" })).toBe("مرحبا ⁨Ada⁩");
  });
});

describe("catalogue loading", () => {
  it("recognises catalogues", () => {
    expect(isCatalogue(CATALOGUE)).toBe(true);
    expect(isCatalogue(null)).toBe(false);
    expect(isCatalogue("x")).toBe(false);
    expect(isCatalogue({ lang: "en", rtl: false, m: [] })).toBe(false);
    expect(isCatalogue({ lang: "en", rtl: "no", m: {} })).toBe(false);
  });

  it("reads the address from the page head", () => {
    const doc = document.implementation.createHTMLDocument("x");
    expect(catalogueHref(doc)).toBeNull();
    const link = doc.createElement("link");
    link.setAttribute("data-messages", "");
    link.setAttribute("href", "/interface/en/public.0123456789abcdef.json");
    doc.head.append(link);
    expect(catalogueHref(doc)).toBe("/interface/en/public.0123456789abcdef.json");
  });

  it("fetches the catalogue, and falls back to an empty one", async () => {
    const ok = vi.fn(() => Promise.resolve(new Response(JSON.stringify(CATALOGUE), { status: 200 })));
    const loaded = await loadMessages("/c.json", "en", ok);
    expect(loaded.format("plain")).toBe("Just text");
    expect(ok).toHaveBeenCalledWith("/c.json", { credentials: "same-origin" });
    const missing = await loadMessages("/c.json", "fr", () => Promise.resolve(new Response("", { status: 404 })));
    expect(missing.lang).toBe("fr");
    expect(missing.format("plain")).toBe("plain");
    const junk = await loadMessages("/c.json", "en", () => Promise.resolve(new Response("[1]", { status: 200 })));
    expect(junk.format("plain")).toBe("plain");
    const failing = await loadMessages("/c.json", "en", () => Promise.reject(new Error("offline")));
    expect(failing.format("plain")).toBe("plain");
    expect((await loadMessages(null, "de")).lang).toBe("de");
  });

  it("keeps a fallback catalogue for code outside components", () => {
    const before = fallbackMessages();
    setFallbackMessages(messages);
    expect(fallbackMessages().format("plain")).toBe("Just text");
    setFallbackMessages(before);
    expect(emptyMessages().lang).toBe("en");
    expect(messageId("plain")).toBe("plain");
  });

  it("bad Intl options never throw: the plain value is shown", () => {
    const bad = new Messages({
      lang: "en",
      rtl: false,
      m: {
        digits: [{ f: "NUMBER", p: [{ v: "n" }], o: { minimumFractionDigits: { n: 999 } } }],
        crossed: [{ f: "NUMBER", p: [{ v: "n" }], o: { minimumFractionDigits: { n: 5 }, maximumFractionDigits: { n: 1 } } }],
        currency: [{ f: "NUMBER", p: [{ v: "n" }], o: { style: { s: "currency" } } }],
        style: [{ f: "DATETIME", p: [{ v: "at" }], o: { dateStyle: { s: "x" } } }],
      },
    });
    const at = new Date(Date.UTC(2026, 0, 2));
    expect(bad.format("digits", { n: 1.5 })).toBe("1.5");
    expect(bad.format("crossed", { n: 2 })).toBe("2");
    expect(bad.format("currency", { n: 3 })).toBe("3");
    expect(bad.format("style", { at })).toBe(String(at));
  });
});
