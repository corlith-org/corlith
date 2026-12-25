/**
 * The strict reader, kind by kind: what a copy brings back on the same site, what is left of it
 * when something in it is wrong, and what is said about that. A part without what it needs is left
 * out whole; anything it can do without is dropped alone.
 */
import { beforeEach, describe, expect, it } from "vitest";
import type { PieceSettingField } from "../../types/contract";
import type { DesignedKind, OfferedPart, SiteStyles } from "../../types/design";
import { designProps } from "../../test/design";
import { ENGLISH } from "../../test/messages";
import { CODE_BYTES, cutBytes, NAME_CHARS, RUN_CHARS, RUNS, SHORT_CHARS, withinLimits } from "./limits";
import { PartReader, type PartRules } from "./parts";
import { Report } from "./report";

const HERE = "https://bakery.example";
const FILE = "0190a000-0000-7000-8000-0000000000aa";
const props = designProps();
const words = (text: string) => [{ text }];
let report: Report;
let next = 0;
beforeEach(() => {
  report = new Report();
  next = 0;
});

interface Given {
  design?: unknown;
  site?: string;
  offered?: readonly OfferedPart[];
  styles?: Partial<SiteStyles>;
}
function read(part: unknown, { design = {}, site = HERE, offered = props.offered, styles = {} }: Given = {}) {
  const rules: PartRules = {
    text: { ...props.text, links: { schemes: ["https", "http", "mailto"], relative: true } },
    newId: () => `n${(next += 1)}`,
    report,
    origin: HERE,
    offered,
    site: { ...props.site_styles, ...styles },
    mayOverlay: false,
    anchors: new Set(),
    placeName: (kind, about) => `${kind}:${about}`,
  };
  const reader = new PartReader(rules, design, site);
  return { parts: reader.part(part), design: reader.design };
}
const left = () => report.words((id, args) => ENGLISH.format(id, args)).join(", ");
/** Without ids, which are always new. */
const bare = (value: unknown): unknown => JSON.parse(JSON.stringify(value, (key, one: unknown) => (key === "id" && typeof one === "string" && !one.includes("-") ? undefined : one)));
const item = (title: string, more: object = {}) => ({ id: `i${title}`, title, parts: [], ...more });

/** For each kind a full one, and changes after which it cannot be a part any more. */
const KINDS: Partial<Record<DesignedKind, [full: object, unusable: object[]]>> = {
  heading: [{ level: 2, text: words("a"), link: { path: "/x", new_tab: true, rel: ["nofollow"] } }, [{ level: "2" }, { text: "a" }]],
  list: [{ ordered: true, items: [words("a"), words("b")], icon: { name: "star" } }, [{ items: [] }, { items: "a" }, { items: Array.from({ length: 201 }, () => []) }]],
  quote: [{ text: words("a"), citation: "Ada" }, [{ text: null }]],
  code: [{ text: "a\tb", language: "rust", file_name: "main.rs", numbers: true, copies: true }, [{ text: 3 }]],
  icon_list: [{ items: [{ icon: { set: "own", name: "loaf" }, text: words("a") }, { text: words("b") }] }, [{ items: [] }, { items: "a" }, { items: [{ icon: { name: "star" } }] }, { items: [null] }, { items: Array.from({ length: 51 }, () => ({ text: [] })) }]],
  separator: [{ text: "Our breads", icon: { name: "star" } }, []],
  image: [{ file: FILE, alt: "A loaf", caption: words("c"), opens_large: true }, [{ file: "../etc/passwd" }]],
  file: [{ file: FILE, description: "The menu" }, [{ file: null }]],
  embed: [{ entity_type: "content", item: FILE }, [{ entity_type: "No Type" }, { item: 1 }]],
  table: [{ header: true, rows: [[words("a"), words("b")]] }, [{ rows: [] }, { rows: ["a"] }, { rows: [[]] }, { rows: [Array.from({ length: 9 }, () => [])] }]],
  columns: [{ columns: [{ parts: [] }, { parts: [] }] }, [{ columns: [{ parts: [] }] }, { columns: "two" }, { columns: [{ parts: [] }, null] }]],
  group: [{ label: "Prices", parts: [] }, []],
  box: [{ parts: [], link: { item: { entity_type: "content", id: FILE } } }, []],
  button: [{ text: "Go", link: { web: "https://example.org/a" }, icon: { set: "own", name: "arrow" }, icon_after: true, second_text: "now" }, [{ text: "  " }]],
  icon: [{ icon: { name: "star" }, alt: "Best", link: { email: "ada@example.org" } }, [{ icon: { name: "Not A Name" } }, { icon: "star" }, { icon: { set: "/", name: "star" } }]],
  video: [{ source: { file: FILE }, title: "Oven", picture: FILE, captions: FILE, loop: true, muted: true, plays_itself: true, opens_large: false, start: 2, end: 5 }, [{ source: null }, { source: { outside: "elsewhere", code: "a" } }, { title: "" }]],
  audio: [{ file: FILE, title: "Bell" }, [{ title: undefined }]],
  shape_text: [{ text: "Round", line: "circle", start: 5000, reversed: true, link: { phone: "+49 30 123456" } }, [{ line: "square" }]],
  notice: [{ tone: "warning", title: "Closed", text: words("a"), closes: true }, [{ tone: "loud" }]],
  tabs: [{ label: "Prices", items: [item("One", { icon: { name: "star" } })], at_side: true, folds_on: "phone" }, [{ items: [] }, { items: {} }, { items: [{ parts: [] }] }]],
  accordion: [{ items: [item("One", { open: true })], level: 3, one_open: true, questions: true }, [{ items: [] }]],
  slides: [{ label: "News", items: [item("One")], arrows: true, dots: false, loop: true, plays_every: 5000 }, [{ label: "" }]],
  flip: [{ items: [item("Front"), item("Back")], turns: "upwards" }, [{ items: [item("Front")] }, { turns: "round" }]],
  side_panel: [{ button: "More", icon: { name: "menu" }, side: "end", label: "More", parts: [] }, [{ side: "left" }]],
  hint: [{ text: "Why", parts: [] }, [{ text: null }]],
  counter: [{ from: 0, to: 1500, decimals: 1, before: "€", after: "each", label: "Loaves", time: 800 }, [{ to: 1.5 }]],
  progress: [{ value: 50_000, label: "Done", form: "ring" }, [{ value: -1 }]],
  rating: [{ value: 4000, of: 5000, icon: { name: "star" }, label: "Stars" }, [{ value: 6000 }]],
  countdown: [{ until: "2027-05-01T10:00:00+02:00", units: ["days", "hours"], then: { text: words("Open") } }, [{ until: "tomorrow" }, { until: "2027-99-99T10:00:00Z" }, { units: [] }, { units: ["days", "days"] }]],
  chart: [{ form: "bars", title: "Bread", rows: [{ label: "Rye", value: 3, colour: { hex: "#112233" } }] }, [{ rows: [] }, { rows: [{ label: "Rye", value: -3 }] }]],
  gallery: [{ items: [{ file: FILE, alt: "A", caption: words("c"), groups: ["rye"] }], opens_large: true, at_first: 6 }, [{ items: [] }, { items: [{ alt: "A" }] }]],
  compare: [{ before: { file: FILE, alt: "A", label: "Before" }, after: { file: FILE, alt: "B", label: "After" }, start: 40_000 }, [{ after: null }]],
  map: [{ places: [{ name: "Shop", latitude: 52_500_000, longitude: 13_400_000, text: "Here" }], zoom: 14 }, [{ places: [] }, { zoom: 99 }, { places: [{ name: "Shop", latitude: 91_000_000, longitude: 0 }] }]],
  listing: [{ listing: "news", limit: 5, layout: "cards", across: 3, shows: ["title", "picture"], pages: "more", empty: "Nothing yet" }, [{ listing: "../news" }]],
  menu: [{ menu: "main", down: true, button_on: "phone", marked: "line" }, [{ menu: null }]],
  terms: [{ vocabulary: "tags", counts: true }, [{ vocabulary: 1 }]],
  search: [{ label: "Find", behind_icon: true }, []],
  site: [{ shows: "logo", links_home: true }, [{ shows: "password" }]],
  item: [{ field: "title", level: 2 }, [{ field: "" }]],
  changing_text: [{ before: "We", words: ["bake", "sell"], after: "bread", how: "slid", level: 3, loop: true }, [{ words: [] }, { how: "blinked" }]],
};

describe("each kind", () => {
  it.each(Object.entries(KINDS))("%s comes back as it was, and without what it needs not at all", (kind, [full, unusable]) => {
    const part = { kind, id: "a", ...full };
    expect(bare(read(part).parts)).toEqual([bare(part)]);
    expect(left()).toBe("");
    for (const change of unusable) {
      report = new Report();
      expect(read({ ...part, ...change }).parts, JSON.stringify(change).slice(0, 100)).toEqual([]);
      expect(left()).toContain("1 part this page cannot have");
    }
  });

  it("what a part can do without is dropped alone, and counted", () => {
    const { parts } = read({ kind: "slides", id: "a", label: "News", items: [item("One", { icon: 3, colour: "red" })], arrows: "yes", plays_every: 1, onload: "x" });
    expect(bare(parts)).toEqual([{ kind: "slides", label: "News", items: [{ title: "One", parts: [] }] }]);
    expect(left()).toBe("5 settings that do not exist here");
  });

  it("code keeps its name, numbers and button only as what they are", () => {
    const { parts } = read({ kind: "code", id: "a", text: "x", file_name: ["../../etc"], numbers: "yes", copies: { onclick: "alert(1)" } });
    expect(bare(parts)).toEqual([{ kind: "code", text: "x" }]);
    expect(left()).toBe("3 settings that do not exist here");
    const long = bare(read({ kind: "code", id: "a", text: "x", file_name: `<b>\u0007${"é".repeat(600)}` }).parts) as [{ file_name: string }];
    expect(long[0].file_name).toMatch(/^<b>é+$/);
    expect(long[0].file_name.length).toBeLessThanOrEqual(SHORT_CHARS);
  });

  it("an outside video never plays by itself, and one's end comes after its start", () => {
    const { parts } = read({ kind: "video", id: "a", title: "V", source: { outside: "vimeo", code: "12" }, plays_itself: true, start: 9, end: 4 });
    expect(bare(parts)).toEqual([{ kind: "video", source: { outside: "vimeo", code: "12" }, title: "V", start: 9 }]);
    expect(left()).toContain("2 settings");
  });

  it.each<[unknown, unknown, string]>([
    [{ hide: true }, { hide: true }, ""],
    [{ link: { path: "/open" } }, { link: { path: "/open" } }, ""],
    [{ link: { web: "javascript:alert(1)" } }, { hide: true }, "1 link"],
    [{ hide: true, text: [] }, { hide: true }, ""],
    ["nothing", { hide: true }, ""],
  ])("after a countdown: %j is %j", (then, kept, said) => {
    const { parts } = read({ kind: "countdown", id: "a", until: "2027-01-01T00:00:00Z", units: ["days"], then });
    expect(bare(parts)).toMatchObject([{ then: kept }]);
    expect(left()).toContain(said);
  });
});

describe("links", () => {
  const target = (link: unknown, site = HERE) => (bare(read({ kind: "button", id: "a", text: "Go", link }, { site }).parts) as [{ link?: unknown }])[0].link;
  it("keeps every kind of target the model has", () => {
    for (const link of [{ path: "/a?b=1#c" }, { web: "http://example.org" }, { email: "a@example.org" }, { phone: "030 1234" }, { anchor: "prices" }, { file: FILE }, { item: { entity_type: "content", id: FILE } }]) {
      expect(target(link)).toEqual(link);
    }
    expect(left()).toBe("");
  });
  it.each<[unknown]>([
    [{ path: "//evil.example" }], [{ path: "shop" }], [{ web: "ftp://example.org" }], [{ web: "https://user:pass@" }], [{ web: "https://user@:80/x" }], [{ email: "a@example.org?bcc=b@example.org" }], [{ email: 1 }],
    [{ phone: "12" }], [{ phone: "+49 ext 5" }], [{ phone: 49 }], [{ anchor: "Not One" }], [{ file: "x" }], [{ item: "x" }], [{ item: { entity_type: "content" } }],
    [{ path: "/a", web: "https://example.org" }], [{}], ["/a"],
  ])("leaves %j out, and says so", (link) => {
    expect(target(link)).toBeUndefined();
    expect(left()).toBe("1 link that cannot be used here");
  });
  it("an item of another site is none of this one's; words and new windows go along", () => {
    expect(target({ item: { entity_type: "content", id: FILE } }, "https://other.example")).toBeUndefined();
    expect(target({ web: "https://example.org", new_tab: "yes", rel: ["me"] })).toEqual({ web: "https://example.org" });
  });
});

describe("texts", () => {
  it("runs that are none, and colours and marks the page has not, are dropped and counted", () => {
    const { parts } = read({ kind: "paragraph", id: "a", text: ["x", { text: 1 }, { text: "a", colour: "accent", marks: ["underline"], size: 3 }] });
    expect(bare(parts)).toEqual([{ kind: "paragraph", text: [{ text: "a" }] }]);
    expect(left()).toContain("3 settings");
    expect(left()).toContain("2 text styles");
  });

  it("a text that is too long is shortened, and that is said", () => {
    const long = "a ".repeat(RUN_CHARS);
    const { parts, design } = read({ kind: "notice", id: "a", tone: "error", title: "b".repeat(SHORT_CHARS + 1), text: words(long) }, { design: { a: { name: "c".repeat(NAME_CHARS + 1) } } });
    expect(parts[0]).toMatchObject({ title: "b".repeat(SHORT_CHARS) });
    expect(design.n1?.name).toHaveLength(NAME_CHARS);
    expect(left()).toBe("3 texts shortened, because they were too long");
    report = new Report();
    const [code] = read({ kind: "code", id: "a", text: "é".repeat(CODE_BYTES) }).parts;
    expect(code?.kind === "code" && new TextEncoder().encode(code.text).length).toBe(CODE_BYTES);
    expect(left()).toBe("1 text shortened, because it was too long");
  });
});

describe("limits", () => {
  it("bytes are cut between characters, also where nothing but unreadable ones stand", () => {
    expect(cutBytes("aé", 2)).toBe("a");
    expect(cutBytes("a🍞b", 4)).toBe("a");
    expect(cutBytes("a🍞b", 5)).toBe("a🍞");
    // Taking these for halves of characters would leave nothing, and a loop that goes on for ever.
    expect(cutBytes("\uFFFD".repeat(5), 9)).toBe("\uFFFD".repeat(3));
  });
  it("a long text is broken at a space, or at least not inside a character", () => {
    const [first, second] = withinLimits(words(`${"a".repeat(RUN_CHARS - 1)} b`));
    expect([first?.[0]?.text.length, second]).toEqual([RUN_CHARS - 1, words("b")]);
    const [half] = withinLimits(words(`${"a".repeat(RUN_CHARS - 1)}🍞`));
    expect(half?.[0]?.text).toBe("a".repeat(RUN_CHARS - 1));
    const many = withinLimits(Array.from({ length: RUNS + 1 }, () => ({ text: "a" })));
    expect(many.map((runs) => runs.length)).toEqual([RUNS, 1]);
    expect(withinLimits(words(""))).toEqual([]);
  });
});

describe("parts of packages", () => {
  const setting = (type: PieceSettingField["type"], options?: string[]): PieceSettingField => ({ type, title: type, description: "", ...(options === undefined ? {} : { options }) });
  const settings = { name: setting("string"), count: setting("number"), whole: setting("integer"), on: setting("boolean"), way: setting("choice", ["a"]), words: setting("text"), rows: setting("list"), key: setting("secret") };
  const offered: OfferedPart[] = [{ kind: "piece", plugin: "menus", plugin_name: "Menus", name: "dish", title: "Dish", description: "", settings }];
  const piece = (values: unknown) => ({ kind: "piece", id: "a", plugin: "menus", name: "dish", settings: values });

  it("take the settings they declare, each by its type", () => {
    const good = { name: "Soup", count: 2.5, whole: 2, on: false, way: "a", words: "Hot", rows: ["one", "two"] };
    expect(bare(read(piece(good), { offered }).parts)).toEqual([bare(piece(good))]);
    expect(left()).toBe("");
  });
  it("and nothing else: not another type, not what is undeclared, not a secret", () => {
    const { parts } = read(piece({ name: 1, count: "2", whole: 1.5, on: "yes", way: "z", words: ["x"], rows: [{ html: "<script>" }], key: "hunter2", evil: 1 }), { offered, site: "https://other.example" });
    expect(bare(parts)).toEqual([piece({})].map(bare));
    expect(left()).toContain("9 settings");
    expect(read(piece("all of them"), { offered }).parts).toHaveLength(1);
  });
  it("one with too much in it is left out, as is one that cannot hold a place for a file", () => {
    expect(read(piece({ name: "x".repeat(20_000) }), { offered }).parts).toEqual([]);
    report = new Report();
    // Without boxes on this page there is nothing to hold the place of a picture.
    expect(read({ kind: "image", id: "a", file: FILE, alt: "" }, { site: "https://other.example", offered: [{ kind: "image" }] }).parts).toEqual([]);
    expect(left()).toContain("1 part");
  });
});

describe("parts of another site", () => {
  const site = "https://other.example";
  it("a video keeps its place but not its pictures; a box keeps who may see it", () => {
    const { parts, design } = read({ kind: "video", id: "a", title: "Oven", source: { file: FILE } }, { site, design: { a: { conditions: { roles: ["baker"] } } } });
    expect(parts).toEqual([{ kind: "box", id: "n1", parts: [] }]);
    expect(design.n1).toEqual({ name: "video:Oven", conditions: { roles: ["baker"] } });
    report = new Report();
    const outside = read({ kind: "video", id: "a", title: "Oven", source: { outside: "youtube", code: "x" }, picture: FILE }, { site });
    expect(outside.parts[0]).not.toHaveProperty("picture");
    expect(left()).toContain("1 picture");
  });
  it("when a holder cannot be had, nothing of the looks inside it stays behind", () => {
    const { parts, design } = read({ kind: "tabs", id: "a", label: "", items: [item("One", { parts: [{ kind: "spacer", id: "s" }] })] }, { design: { s: { name: "Gap" } } });
    expect(parts).toEqual([]);
    expect(design).toEqual({});
  });
  it("pictures behind a part go, colours behind it stay", () => {
    const colour = { colour: { hex: "#102030" } };
    const picture = { picture: { file: FILE } };
    const looks = (background: unknown) => read({ kind: "box", id: "a", parts: [] }, { site, design: { a: { styles: { self: { base: { background } } } } } }).design;
    expect(Object.values(looks([picture, colour]))).toEqual([{ styles: { self: { base: { background: [colour] } } } }]);
    expect(JSON.stringify(looks([picture]))).not.toContain(FILE);
    expect(left()).toContain("2 pictures");
  });
});

describe("a picture's second one and its turn", () => {
  const image = (small: unknown, entry: object = {}, site = HERE) => read({ kind: "image", id: "a", file: FILE, alt: "A", small }, { design: { a: entry }, site });
  it("come back on the same site", () => {
    const { parts, design } = image({ file: FILE, on: "phone" }, { loads: "late" });
    expect(parts).toMatchObject([{ small: { file: FILE, on: "phone" } }]);
    expect(Object.values(design)).toEqual([{ loads: "late" }]);
    expect(left()).toBe("");
  });
  it.each([[{ file: FILE, on: "watch" }], [{ file: FILE, on: "wide" }], [{ file: "../a.png", on: "phone" }], [{ on: "phone" }], ["phone"], [{ file: FILE, on: "phone) and (x" }]])("%j is left out alone", (small) => {
    const { parts, design } = image(small, { loads: "at once" });
    expect(bare(parts)).toEqual([{ kind: "image", file: FILE, alt: "A" }]);
    expect(Object.values(design)).toEqual([]);
    expect(left()).toContain("2 settings");
  });
  it("a turn is a picture's alone", () => {
    expect(JSON.stringify(read({ kind: "spacer", id: "a" }, { design: { a: { loads: "first" } } }).design)).not.toContain("loads");
    expect(left()).toContain("1 setting");
  });
});

describe("what moves behind a part", () => {
  const film = { film: { file: FILE, picture: FILE, start: 2, end: 9, not_on: ["phone"] } };
  const slideshow = { slideshow: { files: [FILE, FILE], every: 4000, how: "slide" } };
  const colour = { colour: { token: "accent" } };
  const kept = (background: unknown, { kind = "box", site = HERE, styles = { self: { base: { background } } } } = {}) =>
    (Object.values(read({ kind, id: "a", ...(kind === "button" ? { text: "Go" } : { parts: [] }) }, { site, design: { a: { styles } } }).design)[0]?.styles?.self?.base?.background ?? null) as unknown;

  it("comes back on the same site, behind a part that can hold its button", () => {
    expect(kept([film, colour])).toEqual([film, colour]);
    expect(kept([slideshow], { kind: "group" })).toEqual([slideshow]);
    expect(left()).toBe("");
  });
  it.each<[string, unknown, unknown, object]>([
    ["of another site", [film, slideshow, colour], [colour], { site: "https://other.example" }],
    ["behind a button", [film, colour], [colour], { kind: "button" }],
    ["a second one", [film, slideshow, colour], [film, colour], {}],
    ["that ends before it begins", [{ film: { file: FILE, start: 9, end: 9 } }], null, {}],
    ["with an address for a file", [{ film: { file: "https://evil.example/a.mp4" } }], null, {}],
    ["with more than it has", [{ film: { file: FILE, onplay: "alert(1)" } }], null, {}],
    ["of one picture", [{ slideshow: { files: [FILE], every: 4000 } }], null, {}],
    ["faster than can be seen", [{ slideshow: { files: [FILE, FILE], every: 10 } }], null, {}],
  ])("%s is left out", (_, given, expected, how) => {
    expect(kept(given, how)).toEqual(expected);
    expect(left()).not.toBe("");
  });
  it("is not kept for one screen or state", () => {
    const { design } = read({ kind: "box", id: "a", parts: [] }, { design: { a: { styles: { self: { at: { phone: { background: [film] } }, hover: { background: [slideshow, colour] } } } } } });
    expect(Object.values(design)).toEqual([{ styles: { self: { at: { phone: {} }, hover: { background: [colour] } } } }]);
  });
});

describe("looks", () => {
  const box = { kind: "box", id: "a", parts: [] };
  const looks = (entry: unknown, styles: Partial<SiteStyles> = {}) => Object.values(read(box, { design: { a: entry }, styles }).design)[0];
  const padding = [{ length: 8000, unit: "px" }];

  it("keep each state and device the page has", () => {
    const styles = { self: { base: { padding }, at: { phone: { padding } }, hover: { opacity: 500, at: { phone: { opacity: 400 } } } } };
    expect(looks({ styles })).toEqual({ styles });
    expect(left()).toBe("");
  });
  it("of a first letter are for a paragraph's, with what a letter takes", () => {
    const styles = { first_letter: { base: { drop: "yes", font_size: { length: 3000, unit: "em" } } } };
    const paragraph = (given: unknown) => Object.values(read({ kind: "paragraph", id: "a", text: words("Bread") }, { design: { a: { styles: given } } }).design)[0];
    expect(paragraph(styles)).toEqual({ styles });
    expect(left()).toBe("");
    expect(looks({ styles })).toBeUndefined();
    expect(looks({ styles: { self: { base: { drop: "yes" } } } })).toEqual({ styles: { self: { base: {} } } });
    expect(paragraph({ first_letter: { base: { drop: "yes;position:fixed", width: { length: 1000, unit: "px" } }, hover: { drop: "yes" } } })).toEqual({ styles: { first_letter: { base: {}, hover: {} } } });
    expect(left()).toBe("5 settings that do not exist here");
  });
  it("drop other states, devices and shapes, and what a state cannot change", () => {
    expect(looks({ styles: { self: { base: 3, at: { watch: { padding } }, hover: { padding }, pressed: {} } } })).not.toHaveProperty("styles.self.at.watch");
    expect(looks({ styles: { self: "red" } })).toBeDefined();
    expect(left()).toContain("5 settings");
  });
  it("name only colours, sizes, type styles and shared styles that this site has", () => {
    const entry = { shared: ["card", "gone", "card"], styles: { self: { base: { text_colour: { site: "crust" }, type: "menu_title", padding: [{ size: "wide_gap" }] } } } };
    const known: Partial<SiteStyles> = {
      colours: [{ name: "crust", title: "Crust", colour: { hex: "#aa7733" } }],
      sizes: [{ name: "wide_gap", title: "Wide", scale: "size", length: { length: 40_000, unit: "px" } }],
      type_styles: [{ name: "menu_title", title: "Menu", font: { font: "heading" } as never, look: {} }],
      shared: [{ name: "card", title: "Card", styles: {} }],
    };
    expect(looks(entry, known)).toEqual({ shared: ["card"], styles: entry.styles });
    expect(left()).toContain("1 setting");
    report = new Report();
    const elsewhere = JSON.stringify(looks(entry));
    expect(elsewhere).not.toMatch(/crust|wide_gap|menu_title|card/);
    expect(left()).toContain("5 settings");
  });
  it("keep motion, elements, labels and hiding by the model's words alone", () => {
    const good = { element: "section", label: "Opening", hide_on: ["phone"], motion: { name: "rise", when: "seen", time: 500, delay: 10, each: 50, not_on: ["phone"] } };
    expect(looks(good)).toEqual(good);
    expect(left()).toBe("");
    expect(looks({ element: "script", hide_on: ["phone", "phone"], motion: { name: "rise", when: "never" }, anchor: "window" })).toBeUndefined();
    expect(looks({ motion: "fast" })).toBeUndefined();
    expect(left()).toContain("4 settings");
  });
  it("keep movement with the scrolling by the names of the core's own alone", () => {
    const good = { scroll: { follows: "slower", leaves: "fade", strength: 3, not_on: ["phone"] } };
    expect(looks(good)).toEqual(good);
    expect(left()).toBe("");
    expect(looks({ scroll: { follows: "url(x)", leaves: "blur", strength: 9 } })).toEqual({ scroll: { leaves: "blur" } });
    expect(looks({ scroll: { strength: 1 } })).toBeUndefined();
    expect(left()).toContain("setting");
  });
  it("keep how icons are drawn, strips and slides beside one another, and no pages of what moves past", () => {
    const part = (given: object) => bare(read({ id: "x", ...given }).parts[0]);
    const icon = { kind: "icon", icon: { name: "star" }, draws: { when: "seen", time: 900, again: true, filled: "after" } };
    expect(part(icon)).toEqual(icon);
    expect(part({ ...icon, draws: { when: "always" } })).toEqual({ kind: "icon", icon: { name: "star" } });
    const strips = { kind: "accordion", level: null, strips: true, items: [{ title: "a", picture: FILE, parts: [] }] };
    expect(part(strips)).toEqual(strips);
    const slides = { kind: "slides", label: "S", items: [{ title: "a", parts: [] }], across: 3, across_on: { phone: 1 } };
    expect(part(slides)).toEqual(slides);
    expect(part({ ...slides, across: 7, across_on: { phone: 9, "x;}": 1 } })).toEqual({ kind: "slides", label: "S", items: slides.items });
    expect(left()).toContain("setting");
    expect(part({ kind: "listing", listing: "news", layout: "ticker", pages: "more" })).toEqual({ kind: "listing", listing: "news", layout: "ticker" });
  });
  it("keep a divider's pattern and a box's edges by the names of the core's drawings alone", () => {
    const on = (kind: string, entry: unknown) => {
      report = new Report();
      return Object.values(read({ kind, id: "a", ...(kind === "box" || kind === "group" ? { parts: [] } : {}) }, { design: { a: entry } }).design)[0];
    };
    const pattern = { name: "wave", height: 16, weight: 2 };
    const edges = { top: { shape: "slope", turned: true, inverted: true, in_front: true }, bottom: { shape: "steps" } };
    expect(on("separator", { pattern })).toEqual({ pattern });
    expect(on("box", { edges })).toEqual({ edges });
    expect(on("group", { edges })).toEqual({ edges });
    expect(left()).toBe("");
    for (const wrong of ["wave", null, { ...pattern, name: "constructor" }, { ...pattern, name: "M0 0" }, { ...pattern, height: 3 }, { ...pattern, height: 65 }, { ...pattern, weight: 0 }, { ...pattern, weight: 13 }, { ...pattern, weight: 1.5 }, { name: "wave" }]) {
      expect(on("separator", { pattern: wrong }), JSON.stringify(wrong)).toBeUndefined();
    }
    for (const wrong of ["wave", {}, { top: "wave" }, { top: { shape: "url(x)" }, bottom: {} }, { left: { shape: "wave" } }]) {
      expect(on("box", { edges: wrong }), JSON.stringify(wrong)).toBeUndefined();
      expect(left()).not.toBe("");
    }
    // What is right beside it stays; markup among the keys does not.
    expect(on("box", { edges: { top: { shape: "wave", turned: false, onload: "alert(1)" }, bottom: { shape: "none" } } })).toEqual({ edges: { top: { shape: "wave" } } });
    expect(left()).toBe("3 settings that do not exist here");
    expect(on("spacer", { pattern, edges })).toBeUndefined();
    expect(left()).toBe("2 settings that do not exist here");
  });
  it("an icon that is no name is left out of a list and a divider, which stay", () => {
    expect(bare(read({ kind: "separator", id: "a", text: 3, icon: { name: "<svg onload=alert(1)>" } }).parts)).toEqual([{ kind: "separator" }]);
    expect(bare(read({ kind: "list", id: "a", ordered: false, items: [words("a")], icon: "star" }).parts)).toEqual([{ kind: "list", ordered: false, items: [words("a")] }]);
    expect(bare(read({ kind: "icon_list", id: "a", items: [{ id: "constructor", icon: { set: "../x", name: "star" }, text: [{ text: "a", link: "javascript:alert(1)" }], style: "x" }] }).parts)).toEqual([{ kind: "icon_list", items: [{ text: words("a") }] }]);
    expect(left()).toContain("5 settings");
    expect(left()).toContain("1 link");
  });
  it("a design that is none, and entries of no part, change nothing", () => {
    expect(read(box, { design: "none" }).design).toEqual({});
    expect(read({ kind: "box", id: 7, parts: "x" }, { design: { 7: { name: "Seven" } } })).toMatchObject({ parts: [{ kind: "box", parts: [] }] });
  });
  it("conditions with languages and times stay as they were given", () => {
    const conditions = { languages: ["en", "pt-BR"], from: "2027-01-01T00:00:00Z", until: "2027-02-01T00:00:00Z" };
    expect(looks({ conditions })).toEqual({ conditions });
    expect(read(box, { design: { a: { conditions: { roles: ["a", "a"] } } } }).parts).toEqual([]);
  });
});
