import { describe, expect, it } from "vitest";
import { BAKERY, designProps } from "../../test/design";
import { ENGLISH } from "../../test/messages";
import type { DesignedComposition, DesignedPart, PartDesign, ShownLive } from "../../types/design";
import { openDocument } from "../store/document";
import { contrastProblems, over, ratio, readColour } from "./contrast";
import { placeOfFix } from "./fix";
import { messagesOf, overBudget, problemsOf, weightOf } from "./rules";

const { site_styles: site, offered: kinds } = designProps();
const offered = [...kinds, { kind: "piece", plugin: "menus", name: "dish" } as (typeof kinds)[number]];
const words = (text: string, link?: string) => [link === undefined ? { text } : { text, link }];
const find = (value: DesignedComposition) => problemsOf(openDocument(value, null), { site, offered });
const of = (parts: DesignedPart[], design: Record<string, PartDesign> = {}) => find({ parts, design: { version: 1, parts: design } }).map(({ rule, part }) => `${rule} ${part ?? "page"}`);
const file = "0190a000-0000-7000-8000-0000000000aa";

describe("problemsOf", () => {
  it("has nothing to say of a page that is right", () => {
    expect(find(BAKERY)).toEqual([]);
  });

  it("lets one part be the main heading where the page's own title is hidden, and no second one", () => {
    const parts = ["a", "b"].map((id): DesignedPart => ({ kind: "heading", id, level: 1, text: words(id) }));
    expect(find({ parts, design: { version: 1, page: { hide_title: true } } }).map(({ rule, part }) => [rule, part])).toEqual([["heading_main", "b"]]);
  });

  it.each<[string, DesignedPart, Record<string, PartDesign>, string[]]>([
    ["a picture without words", { kind: "image", id: "a", file, alt: " " }, {}, ["picture_words a"]],
    ["a file name for words", { kind: "image", id: "a", file, alt: "IMG_2041.jpg" }, {}, ["picture_name a"]],
    ["an icon that is a link", { kind: "icon", id: "a", icon: { name: "star" }, link: { path: "/x" } }, {}, ["icon_link a"]],
    ["an empty heading", { kind: "heading", id: "a", level: 2, text: [] }, {}, ["heading_empty a"]],
    ["a second main heading", { kind: "heading", id: "a", level: 1, text: words("x") }, {}, ["heading_main a"]],
    ["a first heading too deep", { kind: "heading", id: "a", level: 4, text: words("x") }, {}, ["heading_first a"]],
    ["a button to nowhere", { kind: "button", id: "a", text: "Go" }, {}, ["link_nowhere a"]],
    ["a button without words", { kind: "button", id: "a", text: " ", link: { path: "/x" } }, {}, ["link_wordless a"]],
    ["a link without words", { kind: "paragraph", id: "a", text: [...words("x"), ...words(" ", "/x")] }, {}, ["link_wordless a"]],
    ["a link to an anchor that is not there", { kind: "button", id: "a", text: "Go", link: { anchor: "prices" } }, {}, ["link_anchor a"]],
    ["an empty text", { kind: "paragraph", id: "a", text: [] }, {}, ["empty_words a"]],
    ["an empty box", { kind: "box", id: "a", parts: [] }, {}, ["empty_box a"]],
    ["an empty panel", { kind: "tabs", id: "a", label: "T", items: [{ id: "i", title: "One", parts: [{ kind: "spacer", id: "s" }] }, { id: "j", title: "Two", parts: [] }] }, {}, ["empty_panel a"]],
    ["a piece of a removed package", { kind: "piece", id: "a", plugin: "gone", name: "x", settings: {} }, {}, ["piece_gone a"]],
    ["a table without a heading row", { kind: "table", id: "a", header: false, rows: [[words("x")], [words("y")]] }, {}, ["table_head a"]],
    ["a video without captions", { kind: "video", id: "a", title: "V", source: { file } }, {}, ["captions a"]],
    ["a second picture for a screen that is gone", { kind: "image", id: "a", file, alt: "Rye", small: { file, on: "kiosk" } }, {}, ["small_gone a"]],
    ["a second picture for a phone", { kind: "image", id: "a", file, alt: "Rye", small: { file, on: "phone" } }, {}, []],
    ["a film with nothing to show in its place", { kind: "box", id: "a", parts: [{ kind: "spacer", id: "s" }] }, { a: { styles: { self: { base: { background: [{ film: { file } }] } } } } }, ["film_picture a"]],
    ["a film with a picture", { kind: "box", id: "a", parts: [{ kind: "spacer", id: "s" }] }, { a: { styles: { self: { base: { background: [{ film: { file, picture: file } }] } } } } }, []],
    ["a refused look", { kind: "box", id: "a", parts: [{ kind: "spacer", id: "s" }] }, { a: { styles: { self: { base: { padding: "wrong" as never } } } } }, ["look_refused a"]],
    ["hidden on a phone", { kind: "spacer", id: "a" }, { a: { hide_on: ["phone"] } }, ["hidden_device a"]],
    ["hidden everywhere", { kind: "spacer", id: "a" }, { a: { hide_on: ["wide", ...site.devices.map(({ name }) => name)] } }, ["hidden_everywhere a"]],
    ["pictures of a gallery and their captions", { kind: "gallery", id: "a", items: [{ id: "i", file, alt: "" }, { id: "j", file, alt: "A", caption: words("x", "#") }] }, {}, ["picture_words a", "link_nowhere a"]],
    ["one of two compared pictures", { kind: "compare", id: "a", before: { file, alt: "Old", label: "B" }, after: { file, alt: "photo 3", label: "A" } }, {}, ["picture_name a"]],
    ["words that lead to an anchor that is not there", { kind: "list", id: "a", ordered: false, items: [words("x", "#prices")] }, {}, ["link_anchor a"]],
    ["an empty point of a list", { kind: "list", id: "a", ordered: false, items: [words("x"), []] }, {}, ["empty_words a"]],
    ["an empty entry of an icon list, and a link of another to nowhere", { kind: "icon_list", id: "a", items: [{ id: "i", text: [] }, { id: "j", text: words("x", "#") }] }, {}, ["link_nowhere a", "empty_words a"]],
    ["a divider that is only a line", { kind: "separator", id: "a" }, { a: { pattern: { name: "wave", height: 16, weight: 2 } } }, []],
    ["a piece the site still has", { kind: "piece", id: "a", plugin: "menus", name: "dish", settings: {} }, {}, []],
    ["another piece of a package that is there", { kind: "piece", id: "a", plugin: "menus", name: "gone", settings: {} }, {}, ["piece_gone a"]],
    ["an icon that is a link and has words", { kind: "icon", id: "a", icon: { name: "star" }, link: { path: "/x" }, alt: "Best" }, {}, []],
    ["a heading that is only large words", { kind: "heading", id: "a", level: 0, text: words("x") }, {}, []],
    ["a list of questions that are no headings", { kind: "accordion", id: "a", level: null, items: [{ id: "i", title: "Q", parts: [{ kind: "spacer", id: "s" }] }] }, {}, []],
    ["a table of one row", { kind: "table", id: "a", header: false, rows: [[words("x"), words("y")]] }, {}, []],
    ["empty code", { kind: "code", id: "a", text: "\n " }, {}, ["empty_words a"]],
    ["an empty table, of which no heading row is asked", { kind: "table", id: "a", header: false, rows: [[[]], [[]]] }, {}, ["empty_words a"]],
    ["a caption with an empty link", { kind: "image", id: "a", file, alt: "A", caption: [...words("x"), ...words("", "/x")] }, {}, ["link_wordless a"]],
    ["a silent video, which needs no captions", { kind: "video", id: "a", title: "V", source: { file }, muted: true }, {}, []],
    ["the heading of a list of questions", { kind: "accordion", id: "a", level: 4, items: [{ id: "i", title: "Q", parts: [{ kind: "spacer", id: "s" }] }] }, {}, ["heading_first a"]],
    ["an order that is not the one that is read", { kind: "box", id: "a", parts: [{ kind: "spacer", id: "s" }] }, { a: { styles: { self: { base: { layout: "row_reverse" } } } } }, ["order a"]],
    ["another order on a phone alone", { kind: "spacer", id: "a" }, { a: { styles: { self: { at: { phone: { order: -1 } } } } } }, ["order a"]],
  ])("%s", (_name, part, design, expected) => {
    expect(of([part], design)).toEqual(expected);
  });

  it("sees skipped levels in the order of the page, and one anchor given twice", () => {
    const heading = (id: string, level: 2 | 3 | 4): DesignedPart => ({ kind: "heading", id, level, text: words(id) });
    expect(of([heading("a", 2), heading("b", 4), heading("c", 3), heading("d", 4), heading("e", 2)])).toEqual(["heading_skipped b"]);
    expect(of([heading("a", 2), heading("b", 2)], { a: { anchor: "x" }, b: { anchor: "x" } })).toEqual(["anchor_twice b"]);
  });

  it("warns before a page is too large to be saved", () => {
    const spacers = (count: number) => Array.from({ length: count }, (_, index): DesignedPart => ({ kind: "spacer", id: `s${index}` }));
    expect(of(spacers(850))).toEqual(["nearly_large page"]);
    expect(of(spacers(1001))).toEqual(["too_large page"]);
  });

  it("finds a refused look on a device only this site has", () => {
    const devices = [{ name: "kiosk", title: "Kiosk", max: 1000 }] as unknown as typeof site.devices;
    const doc = openDocument({ parts: [{ kind: "spacer", id: "a" }], design: { version: 1, parts: { a: { styles: { self: { at: { kiosk: { opacity: "half" as never } } } } } } } }, null);
    expect(problemsOf(doc, { site: { devices }, offered }).map(({ rule }) => rule)).toEqual(["look_refused"]);
  });

  it("asks for few pictures to be loaded before others", () => {
    const parts = ["a", "b", "c", "d"].map((id): DesignedPart => ({ kind: "image", id, file, alt: "Rye" }));
    const design = { version: 1 as const, parts: Object.fromEntries(["a", "c", "d"].map((id) => [id, { loads: "first" as const }])) };
    const [problem, ...others] = find({ parts, design });
    expect([problem, ...others]).toEqual([{ rule: "loads_first", part: "d" }]);
    expect(placeOfFix(problem!, parts[3]!)).toEqual({ tab: "more", field: "loads" });
  });

  it("a translation is not measured by the looks of its original", () => {
    const doc = openDocument({ parts: [{ kind: "spacer", id: "a" }], design: { version: 1, follow: true } }, { version: 1, parts: { a: { hide_on: ["phone"] } } });
    expect(problemsOf(doc, { site, offered }).map(({ rule }) => rule)).toEqual(["hidden_device"]);
  });

  it("puts the gravest first, and says of each what it is and how it is put right", () => {
    const found = find({ parts: [{ kind: "spacer", id: "s" }, { kind: "paragraph", id: "p", text: [] }, { kind: "button", id: "b", text: "Go" }], design: { version: 1, parts: { s: { hide_on: ["phone"] } } } });
    expect(found.map(weightOf)).toEqual(["error", "warning", "note"]);
    for (const problem of found) {
      const { what, how } = messagesOf(problem);
      expect(ENGLISH.format(what, problem.args)).toMatch(/\.$/);
      expect(ENGLISH.format(how, problem.args)).toMatch(/\.$/);
    }
  });
});

describe("contrast", () => {
  it("reads the colours browsers write, and no others", () => {
    expect(readColour("rgb(255, 0, 0)")).toEqual([1, 0, 0, 1]);
    expect(readColour("rgba(0, 0, 0, 0.5)")).toEqual([0, 0, 0, 0.5]);
    expect(readColour("color(srgb 0.5 0 1 / 0.25)")).toEqual([0.5, 0, 1, 0.25]);
    expect(readColour("transparent")).toEqual([0, 0, 0, 0]);
    expect(readColour("oklch(0.5 0.1 20)")).toBeNull();
    expect(readColour("color(display-p3 1 0 0)")).toBeNull();
  });
  it("is the ratio of WCAG", () => {
    expect(ratio([0, 0, 0, 1], [1, 1, 1, 1])).toBeCloseTo(21);
    expect(ratio(readColour("rgb(118, 118, 118)")!, [1, 1, 1, 1])).toBeCloseTo(4.54, 2);
    expect(over([1, 0, 0, 0], [0, 1, 0, 0])).toEqual([0, 0, 0, 0]);
    expect(over([0, 0, 0, 0.5], [1, 1, 1, 1])).toEqual([0.5, 0.5, 0.5, 1]);
  });
  it("reads shares and absent numbers, and nothing that is short of one", () => {
    expect(readColour("rgb(100% 0% none / 50%)")).toEqual([1, 0, 0, 0.5]);
    expect(readColour("rgb(1, 2)")).toBeNull();
    expect(readColour("rgb(a, b, c)")).toBeNull();
  });

  const draw = (html: string) => {
    document.body.replaceChildren(document.createRange().createContextualFragment(`<main style="background-color: rgb(255, 255, 255)">${html}</main>`));
    return document.body;
  };
  const rulesOf = (html: string) => contrastProblems(draw(html)).map(({ rule, part, args }) => [rule, part, args?.ratio, args?.needed].filter((one) => one !== undefined).join(" "));
  const GREY = "color: rgb(140, 140, 140); font-size: 16px";

  it.each<[string, string, string[]]>([
    ["words that can be read", `<p data-part="a" style="color: rgb(0, 0, 0)">Rye</p>`, []],
    ["pale words", `<p data-part="a" style="${GREY}">Rye</p>`, ["contrast a 3.3 4.5"]],
    ["the same, large", `<p data-part="a" style="color: rgb(140, 140, 140); font-size: 24px">Rye</p>`, []],
    ["the same, bold and nearly large", `<p data-part="a" style="color: rgb(140, 140, 140); font-size: 19px; font-weight: 700">Rye</p>`, []],
    ["dark words made faint around them", `<div style="opacity: 0.3"><p data-part="a" style="color: rgb(0, 0, 0); font-size: 16px">Rye</p></div>`, ["contrast a 2.1 4.5"]],
    ["the worst of several, once", `<div data-part="a"><p style="${GREY}">Rye</p><p style="color: rgb(200, 200, 200); font-size: 16px">Wheat</p></div>`, ["contrast a 1.6 4.5"]],
    ["words over a gradient, at its worse end", `<p data-part="a" style="color: rgb(0, 0, 0); font-size: 16px; background-image: linear-gradient(rgb(255, 255, 255), rgb(0, 0, 0))">Rye</p>`, ["contrast a 1 4.5"]],
    ["words over a picture", `<p data-part="a" style="color: rgb(0, 0, 0); background-image: url(https://bakery.example/a.png)">Rye</p>`, ["contrast_unknown a"]],
    ["words over what is behind a part", `<div style="background-color: rgb(255, 255, 255)"><span class="part-behind"></span><p data-part="a" style="color: rgb(0, 0, 0)">Rye</p></div>`, ["contrast_unknown a"]],
    ["words under a filter", `<div style="filter: invert(1)"><p data-part="a" style="color: rgb(0, 0, 0)">Rye</p></div>`, ["contrast_unknown a"]],
    ["words in a colour of a notation that is not read", `<p data-part="a" style="color: oklch(0.5 0.1 20)">Rye</p>`, ["contrast_unknown a"]],
    ["words that lie over something else", `<p data-part="a" style="color: rgb(0, 0, 0); position: absolute">Rye</p>`, ["contrast_unknown a"]],
    ["those with a ground of their own", `<p data-part="a" style="color: rgb(0, 0, 0); position: absolute; background-color: rgb(255, 255, 255)">Rye</p>`, []],
    ["the part inside, not the one around it", `<div data-part="a"><p data-part="b" style="${GREY}">Rye</p></div>`, ["contrast b 3.3 4.5"]],
    ["what only the designer draws", `<div data-part="a"><span data-canvas-control style="${GREY}">Add</span></div>`, []],
  ])("%s", (_name, html, expected) => {
    expect(rulesOf(html)).toEqual(expected);
  });

  it("passes over parts that are put out of sight, and a page that is not shown", () => {
    expect(contrastProblems(draw(`<p data-part="a" style="${GREY}">Rye</p>`), (id) => id === "a")).toEqual([]);
    expect(contrastProblems(new DOMParser().parseFromString(`<p data-part="a">x</p>`, "text/html").body)).toEqual([]);
  });
});

describe("where a problem is put right", () => {
  const picture = (alt: string) => ({ file, alt, label: "L" });
  const compare = (before: string, after: string) => ({ kind: "compare", id: "a", before: picture(before), after: picture(after) }) as DesignedPart;
  it.each<[string, DesignedPart, Record<string, PartDesign>, string | null]>([
    ["picture_words", { kind: "image", id: "a", file, alt: "" }, {}, "content alt"],
    ["picture_words", { kind: "gallery", id: "a", items: [{ id: "i", file, alt: "" }] }, {}, "content items"],
    ["picture_words", compare("", "New"), {}, "content before"],
    ["picture_words", compare("Old", ""), {}, "content after"],
    ["picture_name", compare("a.jpg", "New"), {}, "content before"],
    ["picture_name", compare("Old", "b.jpg"), {}, "content after"],
    ["icon_link", { kind: "icon", id: "a", icon: { name: "star" }, link: { path: "/x" } }, {}, "content alt"],
    ["heading_first", { kind: "heading", id: "a", level: 4, text: words("x") }, {}, "content level"],
    ["heading_skipped", { kind: "group", id: "a", parts: [{ kind: "heading", id: "h", level: 2, text: words("x") }, { kind: "heading", id: "i", level: 4, text: words("y") }] }, {}, "content level"],
    ["heading_main", { kind: "heading", id: "a", level: 1, text: words("x") }, {}, "content level"],
    ["link_nowhere", { kind: "button", id: "a", text: "Go" }, {}, "content link"],
    ["link_nowhere", { kind: "paragraph", id: "a", text: words("x", "#") }, {}, null],
    ["link_wordless", { kind: "button", id: "a", text: "", link: { path: "/x" } }, {}, "content text"],
    ["link_wordless", { kind: "paragraph", id: "a", text: [...words("x"), ...words("", "/x")] }, {}, null],
    ["link_anchor", { kind: "button", id: "a", text: "Go", link: { anchor: "gone" } }, {}, "content link"],
    ["link_anchor", { kind: "heading", id: "a", level: 2, text: words("x", "#gone"), link: { path: "/x" } }, {}, null],
    ["table_head", { kind: "table", id: "a", header: false, rows: [[words("x")], [words("y")]] }, {}, "content header"],
    ["small_gone", { kind: "image", id: "a", file, alt: "Rye", small: { file, on: "kiosk" } }, {}, "content small"],
    ["film_picture", { kind: "box", id: "a", parts: [{ kind: "spacer", id: "s" }] }, { a: { styles: { self: { base: { background: [{ film: { file } }] } } } } }, "style background"],
    ["captions", { kind: "video", id: "a", title: "V", source: { file } }, {}, "content captions"],
    ["hidden_device", { kind: "spacer", id: "a" }, { a: { hide_on: ["phone"] } }, "more hide_on"],
    ["look_refused", { kind: "spacer", id: "a" }, { a: { styles: { self: { base: { padding: "wrong" as never } } } } }, "more look"],
    ["empty_words", { kind: "paragraph", id: "a", text: [] }, {}, null],
  ])("%s of %j", (rule, part, design, expected) => {
    const problem = find({ parts: [part], design: { version: 1, parts: design } }).find((one) => one.rule === rule);
    expect(problem).toBeDefined();
    const place = placeOfFix(problem!, part);
    expect(place === null ? null : `${place.tab} ${place.field}`).toBe(expected);
  });
  it("colours and anchors have their fields too", () => {
    const part: DesignedPart = { kind: "spacer", id: "a" };
    expect(placeOfFix({ rule: "contrast", part: "a" }, part)).toEqual({ tab: "style", field: "text_colour" });
    expect(placeOfFix({ rule: "anchor_twice", part: "a" }, part)).toEqual({ tab: "more", field: "anchor" });
  });
});

describe("overBudget", () => {
  const listing = (id: string, limit: number): DesignedPart => ({ kind: "listing", id, listing: "news", limit });
  const terms = (id: string, vocabulary: string, counts = true): DesignedPart => ({ kind: "terms", id, vocabulary, counts });
  /** As many entries as were asked for; 60 topics with 90 below them, and 60 places. */
  const shown = (key: string) => {
    const part = JSON.parse(key) as { kind: string; limit: number; vocabulary: string };
    const some = (length: number, below: object[] = []) => Array.from({ length }, (_, at) => ({ title: "x", href: "/x", ...(at === 0 ? { terms: below } : {}) }));
    return (part.kind === "listing" ? { part: "listing", found: { items: some(part.limit) } } : { part: "terms", terms: some(60, part.vocabulary === "topics" ? some(90) : []) }) as unknown as ShownLive;
  };
  const over = (parts: DesignedPart[], known: (key: string) => ShownLive | null | undefined = shown) => overBudget(openDocument({ parts, design: { version: 1 } }, null), known).map(({ rule, part, args }) => [rule, part, args]);

  it("names the listings of which visitors see fewer entries, wherever they stand", () => {
    const some = ["a", "b", "c", "d"].map((id) => listing(id, 45));
    expect(over(some)).toEqual([]);
    expect(over([...some.slice(0, 3), { kind: "box", id: "box", parts: [some[3]!, listing("e", 30)] }, listing("f", 1)])).toEqual([
      ["too_many_entries", "e", { most: 200, shown: 20, all: 30 }],
      ["too_many_entries", "f", { most: 200, shown: 0, all: 1 }],
    ]);
    expect(over([...some, listing("e", 30)], () => undefined)).toEqual([]);
  });

  it("names the terms that go uncounted, and counts one vocabulary once", () => {
    expect(over([terms("a", "topics"), terms("b", "topics"), terms("c", "places", false), terms("d", "places"), terms("e", "topics")])).toEqual([["too_many_counts", "d", { most: 200 }]]);
  });
});
