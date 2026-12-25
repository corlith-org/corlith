/**
 * What people paste: from word processors, spreadsheets, web pages, other sites, and markup made
 * to do harm. For each, what comes of it and what is said to be left out. The samples are written
 * for this test, in the shape those programs give. Whatever is read must be right by the strict
 * reader of parts too, which leaves nothing out of it.
 */
import { beforeEach, describe, expect, it } from "vitest";
import type { DesignedPart } from "../../types/design";
import { designProps } from "../../test/design";
import { ENGLISH } from "../../test/messages";
import { CODE_BYTES, isReservedAnchor, LIST_ITEMS, RUN_CHARS, SHORT_CHARS } from "./limits";
import { isFormatted, plainParts, readMarkup } from "./markup";
import { openEnvelope, PartReader, type PartRules } from "./parts";
import { Report } from "./report";
import { readText } from "./text";

const ORIGIN = "https://bakery.example";
const props = designProps();
let report: Report;
let next = 0;
const newId = () => `n${(next += 1)}`;
beforeEach(() => {
  report = new Report();
  next = 0;
});

const rules = (more: Partial<PartRules> = {}): PartRules => ({
  text: props.text,
  newId,
  report,
  origin: ORIGIN,
  offered: props.offered,
  site: props.site_styles,
  mayOverlay: false,
  anchors: new Set(),
  placeName: (kind, words) => `place ${kind} ${words}`.trim(),
  ...more,
});

/** Parts in short: `heading2 A *bold* [link](/x)`. */
function short(part: DesignedPart): string {
  const runs = (text: readonly { text: string; marks?: string[]; link?: string }[]) =>
    text.map((run) => {
      const marked = (run.marks ?? []).reduce((words, mark) => (mark === "strong" ? `*${words}*` : mark === "emphasis" ? `_${words}_` : `\`${words}\``), run.text);
      return run.link === undefined ? marked : `[${marked}](${run.link})`;
    }).join("");
  switch (part.kind) {
    case "paragraph":
      return runs(part.text);
    case "heading":
      return `h${part.level} ${runs(part.text)}`;
    case "quote":
      return `> ${runs(part.text)}`;
    case "list":
      return `${part.ordered ? "1." : "-"} ${part.items.map(runs).join(" | ")}`;
    case "table":
      return `table${part.header ? "^" : ""} ${part.rows.map((row) => row.map(runs).join(" ; ")).join(" / ")}`;
    case "code":
      return `code ${part.text}`;
    default:
      return part.kind;
  }
}

/** Read markup as a paste does, and check that the strict reader takes all of it as it is. */
function read(html: string): string[] {
  const parts = readMarkup(html, { text: props.text, newId, report, origin: ORIGIN });
  const again = new Report();
  const strict = new PartReader(rules({ report: again }), {}, ORIGIN);
  const copies = parts.flatMap((part) => strict.part(part));
  expect(again.words((id) => id)).toEqual([]);
  expect(copies.map(short)).toEqual(parts.map(short));
  return parts.map(short);
}
const left = () => report.words((id, args) => ENGLISH.format(id, args)).join(", ");

describe("from word processors", () => {
  it("Word: headings, looks as marks, list points that are paragraphs, its own markup unseen", () => {
    expect(
      read(`<html xmlns:o="urn:schemas-microsoft-com:office:office"><head><meta name=Generator content="Microsoft Word 15"><style><!-- p.MsoNormal {margin:0cm;} --></style><!--[if gte mso 9]><xml><o:x>1</o:x></xml><![endif]--></head>
<body lang=EN-GB><!--StartFragment--><h2>Our bread<o:p></o:p></h2>
<p class=MsoNormal>Baked <b style='mso-bidi-font-weight:normal'>every</b> <i>morning</i>,&nbsp;by hand.<o:p></o:p></p>
<p class=MsoListParagraphCxSpFirst style='text-indent:-18.0pt;mso-list:l0 level1 lfo1'><![if !supportLists]><span style='font-family:Symbol;mso-list:Ignore'>·<span style='font:7.0pt "Times New Roman"'>&nbsp;&nbsp; </span></span><![endif]>Rye<o:p></o:p></p>
<p class=MsoListParagraphCxSpLast style='text-indent:-18.0pt;mso-list:l0 level1 lfo1'><![if !supportLists]><span style='mso-list:Ignore'>·<span>&nbsp;&nbsp; </span></span><![endif]>Wheat<o:p></o:p></p><!--EndFragment--></body></html>`),
    ).toEqual(["h2 Our bread", "Baked *every* _morning_, by hand.", "- Rye | Wheat"]);
    expect(left()).not.toContain("script");
  });

  it("Google Docs: the bold that is round everything is none; weights are marks", () => {
    expect(
      read(`<meta charset='utf-8'><b style="font-weight:normal;" id="docs-internal-guid-1"><h1 dir="ltr"><span style="font-weight:400">Prices</span></h1><p dir="ltr"><span style="font-weight:700">Rye</span><span style="font-weight:400"> four euros</span></p><ol><li dir="ltr" style="list-style-type:decimal"><p><span style="font-weight:400">One</span></p></li></ol></b>`),
    ).toEqual(["h2 Prices", "*Rye* four euros", "1. One"]);
  });

  it("LibreOffice and Pages: fonts are left to the site's look", () => {
    expect(read(`<p style="margin-bottom: 0cm"><font face="Liberation Serif"><font size="4">A <b>loaf</b></font></font></p>`)).toEqual(["A *loaf*"]);
  });
});

describe("from spreadsheets", () => {
  it("a table of cells, from markup", () => {
    expect(read(`<table><colgroup><col width=64></colgroup><tr height=20><td>Rye</td><td align=right>4</td></tr><tr><td>Wheat</td><td>3</td></tr></table>`)).toEqual(["table Rye ; 4 / Wheat ; 3"]);
  });
  it("a table from text with tabs, quoted cells with lines and tabs in them", () => {
    expect(readText('Bread\tNote\nRye\t"dark,\n""heavy"""\n', newId, report).map(short)).toEqual(['table Bread ; Note / Rye ; dark,\n"heavy"']);
  });
  it("too many columns are said; too many rows go on in a second table", () => {
    const row = Array.from({ length: 10 }, (_, index) => `c${index}`).join("\t");
    const parts = readText(Array.from({ length: 60 }, () => row).join("\n"), newId, report);
    expect(parts.map((part) => (part.kind === "table" ? [part.rows.length, part.rows[0]?.length] : null))).toEqual([[50, 8], [10, 8]]);
    expect(left()).toContain("2 columns of tables");
  });
  it("one cell is no table", () => {
    expect(read("<table><tr><td>Only</td></tr></table>")).toEqual(["Only"]);
  });
});

describe("from web pages", () => {
  it("keeps headings, lists, quotes, code and links; pictures are said", () => {
    expect(
      read(`<article><h1>Title</h1><p>See <a href="https://example.org/a?b=1">there</a> and <a href="${ORIGIN}/shop#x">our shop</a>.</p><img src="https://x.example/a.png" alt="A"><blockquote><p>Good.</p></blockquote><pre>let a = 1;\n\tb();</pre><ul><li>One<ul><li>Inner</li></ul></li><li>Two</li></ul><hr></article>`),
    ).toEqual(["h2 Title", "See [there](https://example.org/a?b=1) and [our shop](/shop#x).", "> Good.", "code let a = 1;\n\tb();", "- One | Inner | Two", "separator"]);
    expect(left()).toContain("1 picture (add it from your computer)");
    expect(left()).toContain("1 level of a list");
  });
  it("relative links of another site would lead astray here", () => {
    expect(read(`<p><a href="about">About</a> <a href="//evil.example/x">x</a></p>`)).toEqual(["About x"]);
    expect(left()).toContain("2 links");
  });
  it("without formatting the words stay, each block a paragraph", () => {
    const parts = readMarkup("<h2>A <b>b</b></h2><ul><li>c</li></ul>", { text: props.text, newId, report, origin: ORIGIN });
    expect(isFormatted(parts)).toBe(true);
    const plain = plainParts(parts, newId);
    expect(isFormatted(plain)).toBe(false);
    expect(plain.map(short).join(" ")).toMatch(/^A b.*c$/s);
    expect(plain.every((part) => part.kind === "paragraph")).toBe(true);
  });
});

describe("structure of what is pasted", () => {
  it.each<[string, string, string[], string]>([
    ["lines in a paragraph, and spaces as a page shows them", "<p>  one   two <br> three  </p>", ["one two\nthree"], ""],
    ["a space at the end of a marked word before a line end", "<p><b>one </b><br>two</p>", ["*one*\ntwo"], ""],
    ["light words inside bold ones, straight ones inside slanted", `<p><b>a<span style="font-weight:normal"> b</span></b> <i>c<span style="font-style:normal"> d</span></i></p>`, ["*a* b _c_ d"], ""],
    ["marks made with styles", `<p><span style="font-style:italic">a</span></p>`, ["_a_"], ""],
    ["marks this site's texts do not have", `<p><u>a</u> <span style="text-decoration:line-through">b</span> H<span style="vertical-align:sub">2</span></p>`, ["a b H2"], "3 text styles"],
    ["the address of the site itself", `<p><a href="${ORIGIN}">Home</a></p>`, ["[Home](/)"], ""],
    ["a link whose host is missing", `<p><a href="https://user@">x</a></p>`, ["x"], "1 link"],
    ["a list of terms", "<dl><dt>Rye</dt><dd>Dark</dd></dl>", ["Rye", "Dark"], ""],
    ["a heading over two lines, with a table's words in it", "<h2><div>A</div><div>B</div></h2><h3> </h3>", ["h2 A\nB"], ""],
    ["a point with paragraphs, code and a line in it", "<ul><li><p>a</p><pre>b</pre><hr></li><li></li></ul>", ["- a\nb"], ""],
    ["a list straight inside a list", "<ol><li>a</li><ol><li>b</li></ol></ol>", ["1. a | b"], "1 level"],
    ["two lists after each other stay two", "<ul><li>a</li></ul><ul><li>b</li></ul>", ["- a", "- b"], ""],
    ["a quote with a list in it is worth more as its parts", "<blockquote><p>a</p><ul><li>b</li></ul></blockquote><blockquote> </blockquote>", ["a", "- b"], ""],
    ["markup inside code", "<pre>\na\n<div>b</div></pre><pre> </pre>", ["code a\nb"], ""],
    ["points a word processor numbered", `<p style="mso-list:l1 level2 lfo1"><span><span style="mso-list:Ignore">1.</span></span>One</p><p style="mso-list:l1 level1 lfo1"><span style="mso-list:Ignore">2.</span></p>`, ["1. One"], "1 level"],
  ])("%s", (_name, html, expected, said) => {
    expect(read(html)).toEqual(expected);
    expect(left()).toContain(said);
  });

  it.each<[string, string, string[], string]>([
    ["cells that reach over others", `<table><tr><td rowspan="2">a</td><td colspan="2">b</td></tr><tr><td>c</td><td>d</td></tr></table>`, ["table a ; b ;  /  ; c ; d"], ""],
    ["a heading row, and a caption before the table", "<table><caption>Prices</caption><thead><tr><td>a</td><td>b</td></tr></thead><tbody><tr><td>c</td><td>d</td></tr></tbody></table>", ["Prices", "table^ a ; b / c ; d"], ""],
    ["heading cells alone make a heading row", "<table><tr><th>a</th><th>b</th></tr><tr><th>c</th><td>d</td></tr></table>", ["table^ a ; b / c ; d"], ""],
    ["a cell nobody sees is empty", `<table><tr><td>a</td><td style="display:none">secret</td><td>b</td></tr><tr><td>c</td><td></td><td>d</td></tr></table>`, ["table a ;  ; b / c ;  ; d"], "1 hidden"],
    ["a table in a cell is its words", "<table><tr><td>a</td><td><table><tr><td>b</td><td>c</td></tr><tr><td>d</td><td>e</td></tr></table></td></tr></table>", ["table a ; b c\nd e"], ""],
    ["a table of nothing", "<table><tr><td></td><td></td></tr><tr></tr></table><table></table>", [], ""],
    ["spans without end", `<table><tr><td colspan="99999999" rowspan="-3">a</td></tr><tr><td>b</td></tr></table>`, ["table a / b"], ""],
  ])("tables: %s", (_name, html, expected, said) => {
    expect(read(html)).toEqual(expected);
    expect(left()).toContain(said);
  });

  it("a long heading, list or code goes on in further parts, with nothing lost", () => {
    const long = "bread ".repeat(2500).trim();
    const html = `<h2>${long}</h2><pre>${"x".repeat(CODE_BYTES + 5)}</pre><ul>${"<li>a</li>".repeat(LIST_ITEMS + 1)}</ul>`;
    const made = readMarkup(html, { text: props.text, newId, report, origin: ORIGIN });
    expect(made.map(({ kind }) => kind)).toEqual(["heading", "paragraph", "code", "code", "list", "list"]);
    expect(made.map((part) => (part.kind === "code" ? part.text.length : part.kind === "list" ? part.items.length : 0))).toEqual([0, 0, CODE_BYTES, 5, LIST_ITEMS, 1]);
  });

  it("without formatting: quotes, code and tables as words, lines not at all", () => {
    const made = readMarkup("<blockquote>a</blockquote><pre>b\n\n\nc</pre><hr><table><tr><td><b>d</b></td><td></td></tr><tr><td>e</td><td>f</td></tr></table>", { text: props.text, newId, report, origin: ORIGIN });
    expect(plainParts(made, newId).map(short)).toEqual(["a", "b", "c", "table d ;  / e ; f"]);
    expect(isFormatted(readMarkup("<table><tr><td>a</td><td>b</td></tr></table>", { text: props.text, newId, report, origin: ORIGIN }))).toBe(false);
  });
});

describe("words without markup", () => {
  it("empty lines part paragraphs; without them each line is one", () => {
    expect(readText("a\nb\n \n\nc\n", newId, report).map(short)).toEqual(["a\nb", "c"]);
    expect(readText("a\n b", newId, report).map(short)).toEqual(["a", "b"]);
    expect(readText(" \n ", newId, report)).toEqual([]);
  });
  it("a tab here and there makes no table; a quote that is never closed is a letter", () => {
    expect(readText("a\tb\nc", newId, report).map(short)).toEqual(["a b", "c"]);
    expect(readText('"a\tb\nc\td', newId, report).map(short)).toEqual(['table "a ; b / c ; d']);
  });
  it("a cell that is too long goes on in the row below", () => {
    const [table] = readText(`${"a".repeat(RUN_CHARS + 1)}\tb\nc\td`, newId, report);
    expect(table?.kind === "table" && table.rows.map((row) => row.map(([run]) => run?.text.length ?? 0))).toEqual([[RUN_CHARS, 1], [1, 0], [1, 1]]);
  });
  it("a long table with a heading row says it again in each part of it", () => {
    const rows = Array.from({ length: 60 }, (_, index) => `<tr><td>a${index}</td><td>b</td></tr>`).join("");
    const made = readMarkup(`<table><tr><th>Name</th><th>Kind</th></tr>${rows}</table>`, { text: props.text, newId, report, origin: ORIGIN });
    expect(made.map((part) => (part.kind === "table" ? [part.header, part.rows.length, part.rows[0]?.[0]?.[0]?.text] : null))).toEqual([[true, 50, "Name"], [true, 12, "Name"]]);
  });
});

describe("hostile markup", () => {
  it.each([
    ["a script", "<p>a</p><script>alert(1)</script>", ["a"], "1 script"],
    ["an event handler", '<p onclick="alert(1)">a<img src=x onerror=alert(1)></p>', ["a"], "1 picture"],
    ["a javascript link", '<p><a href="java\tscript:alert(1)">a</a></p>', ["a"], "1 link"],
    ["a data link", '<p><a href="data:text/html,<script>1</script>">a</a></p>', ["a"], "1 link"],
    ["a frame", '<iframe src="https://evil.example"></iframe><p>a</p>', ["a"], "1 embedded"],
    ["a form", '<form action="https://evil.example"><input name=password><button>Go</button></form><p>a</p>', ["a"], "form field"],
    ["SVG with a script", "<svg><script>alert(1)</script><foreignObject><p>x</p></foreignObject></svg><p>a</p>", ["a"], ""],
    ["MathML that breaks out", "<math><mtext><table><mglyph><style><!--</style><img title=\"--&gt;&lt;img src=1 onerror=alert(1)&gt;\">", [], ""],
    ["a noscript trick", '<noscript><p title="</noscript><img src=x onerror=alert(1)>"></noscript><p>a</p>', ["a"], ""],
    ["a template", "<template><script>alert(1)</script></template><p>a</p>", ["a"], ""],
    ["clobbered names", '<form><input name=childNodes><input name=attributes><input name=nodeType></form><p>a</p>', ["a"], "form field"],
    ["words nobody sees", '<p>a<span style="display:none">ignore this</span><span style="font-size:0">b</span></p>', ["a"], "2 hidden"],
    ["words far off the page", '<p>a</p><div style="position:absolute;left:-9999px">c</div>', ["a"], "1 hidden"],
    ["words in a box of one point", '<p>a</p><div style="width:1px;overflow:hidden">b</div>', ["a"], "1 hidden"],
    ["words made invisible, but for some", '<div style="visibility:hidden">b<span style="visibility:inherit">c</span><span style="visibility:visible">a</span></div>', ["a"], "2 hidden"],
    ["letters of one point", '<p>a<span style="font-size:1px">b</span><span style="font-size:0em">c</span></p>', ["a"], "2 hidden"],
    ["hidden with nothing in it", '<p>a<span hidden> </span></p>', ["a"], ""],
    ["SVG names outside SVG", "<svg></svg><p>a</p><math><mi>x</mi></math>", ["a"], "1 embedded"],
    ["direction tricks", "<p>a\u202Egnp.exe\u202C</p>", ["agnp.exe"], "2 invisible"],
  ])("%s", (_name, html, parts, said) => {
    expect(read(html)).toEqual(parts);
    expect(left()).toContain(said);
  });

  it("nesting without end neither hangs nor breaks", () => {
    // The parser of these tests is slow with deep trees; `e2e/design-tools.spec.ts` pastes deeper ones.
    const started = performance.now();
    const deep = readMarkup(`${"<div><b>".repeat(500)}x`, { text: props.text, newId, report, origin: ORIGIN });
    expect(deep.length).toBeLessThanOrEqual(1);
    readMarkup("<p>".repeat(50_000), { text: props.text, newId, report, origin: ORIGIN });
    readMarkup("<a ".repeat(200_000) + `<p title="${"<b '".repeat(100_000)}`, { text: props.text, newId, report, origin: ORIGIN });
    readText(`"${"a\t".repeat(200_000)}`, newId, report);
    expect(performance.now() - started).toBeLessThan(10_000);
  });
});

/** A part as copied at `site`, read here. */
function parts(given: unknown[], { design = {}, site = ORIGIN, more = {} }: { design?: unknown; site?: string; more?: Partial<PartRules> } = {}) {
  const reader = new PartReader(rules(more), design, site);
  return { parts: given.flatMap((part) => reader.part(part)), design: reader.design };
}
const text = [{ text: "a" }];

describe("parts copied in a designer", () => {
  it("come back whole with new ids, their looks, and the anchor when it is free", () => {
    const design = { box: { name: "Opening", anchor: "top_part", styles: { self: { base: { padding: [{ length: 8000, unit: "px" }] } } } } };
    const { parts: made, design: looks } = parts([{ kind: "box", id: "box", parts: [{ kind: "paragraph", id: "p", text }] }], { design });
    expect(made).toEqual([{ kind: "box", id: "n1", parts: [{ kind: "paragraph", id: "n2", text: [{ text: "a" }] }] }]);
    expect(looks.n1).toEqual(design.box);
    expect(left()).toBe("");
    expect(parts([{ kind: "box", id: "box", parts: [] }], { design, more: { anchors: new Set(["top_part"]) } }).design.n3?.anchor).toBeUndefined();
  });

  it("every kind a page can have survives a copy on the same site", () => {
    const kinds: DesignedPart[] = [
      { kind: "accordion", id: "a", level: null, items: [{ id: "i", title: "Q", open: true, parts: [] }] },
      { kind: "rating", id: "b", value: 4500, of: 5000 },
      { kind: "countdown", id: "c", until: "2027-01-01T00:00:00Z", units: ["days"], then: { hide: true } },
      { kind: "chart", id: "d", form: "pie", title: "T", rows: [{ label: "x", value: 1 }] },
      { kind: "changing_text", id: "e", words: ["x", "y"], how: "typed", level: 2 },
      { kind: "image", id: "f", file: "0190a000-0000-7000-8000-0000000000aa", alt: "A loaf" },
      { kind: "video", id: "g", source: { outside: "youtube", code: "abc_-1" }, title: "V", start: 3, end: 9 },
    ];
    const { parts: made } = parts(kinds);
    expect(made.map((part) => ({ ...part, id: "", ...("items" in part ? { items: 0 } : {}) }))).toEqual(kinds.map((part) => ({ ...part, id: "", ...("items" in part ? { items: 0 } : {}) })));
    expect(left()).toBe("");
  });

  it("from another site: files and lists leave a named empty box, links to them go", () => {
    const { parts: made, design } = parts(
      [{ kind: "image", id: "p", file: "0190a000-0000-7000-8000-0000000000aa", alt: "A loaf" }, { kind: "listing", id: "l", listing: "news" }, { kind: "button", id: "b", text: "Go", link: { file: "0190a000-0000-7000-8000-0000000000aa" } }],
      { site: "https://other.example" },
    );
    expect(made.map(({ kind }) => kind)).toEqual(["box", "box", "button"]);
    expect(Object.values(design).map(({ name }) => name)).toEqual(["place image A loaf", "place listing"]);
    expect("link" in (made[2] ?? {})).toBe(false);
    expect(left()).toContain("2 files or lists of the other site");
    expect(left()).toContain("1 link");
  });

  it.each<[string, unknown, unknown]>([
    ["an unknown kind", { kind: "html", id: "x", html: "<script>" }, []],
    ["no object at all", "part", []],
    ["a part of a package that is not here", { kind: "piece", id: "x", plugin: "evil", name: "x", settings: {} }, []],
    ["a level that does not exist", { kind: "heading", id: "x", level: 9, text }, []],
    ["a script as an outside video", { kind: "video", id: "x", title: "v", source: { outside: "youtube", code: '"><script>' } }, []],
  ])("%s is left out and counted", (_name, given, made) => {
    expect(parts([given]).parts).toEqual(made);
    expect(left()).toContain("1 part this page cannot have");
  });

  it("keys, prototypes, styles and links that are not the model's get nowhere", () => {
    const hostile = JSON.parse(`[{"kind":"button","id":"b","text":"Go","onclick":"alert(1)","__proto__":{"polluted":1},"link":{"web":"javascript:alert(1)"}},
      {"kind":"paragraph","id":"constructor","text":[{"text":"a","link":"javascript:alert(1)","marks":["strong","script"],"html":"<b>"}]}]`) as unknown[];
    const design = JSON.parse(`{"b":{"styles":{"self":{"base":{"colour":{"hex":"red;}body{display:none"},"position":"fixed","padding":"url(https://evil.example)","nonsense":1}},"nowhere":{"base":{}}},"label":"x","evil":true},"__proto__":{"x":1}}`) as unknown;
    const { parts: made, design: looks } = parts(hostile, { design });
    expect(made).toEqual([
      { kind: "button", id: "n1", text: "Go" },
      { kind: "paragraph", id: "n2", text: [{ text: "a", marks: ["strong"] }] },
    ]);
    expect(JSON.stringify(looks)).not.toMatch(/evil|fixed|hex|nonsense|nowhere/);
    expect(looks.n2).toBeUndefined();
    expect(({} as Record<string, unknown>).polluted).toBeUndefined();
    expect(left()).toMatch(/2 links/);
    expect(left()).toMatch(/settings that do not exist here/);
  });

  it("who may see a part is kept, or the part is left out: never shown to everyone by mistake", () => {
    const box = { kind: "box", id: "b", parts: [] };
    expect(parts([box], { design: { b: { conditions: { signed_in: true } } } }).design.n1?.conditions).toEqual({ signed_in: true });
    for (const conditions of [{ signed_in: "yes" }, { weather: "sun" }, {}, null, { from: "2027-01-02T00:00:00Z", until: "2027-01-01T00:00:00Z" }]) {
      expect(parts([box], { design: { b: { conditions } } }).parts).toEqual([]);
    }
  });

  it("lying over the page needs the permission", () => {
    const design = { b: { styles: { self: { base: { position: "fixed" } } } } };
    const box = { kind: "box", id: "b", parts: [] };
    expect(JSON.stringify(parts([box], { design }).design)).not.toContain("fixed");
    expect(JSON.stringify(parts([box], { design, more: { mayOverlay: true } }).design)).toContain("fixed");
  });

  it("long texts are cut, and reading stops soon after the limits of a page", () => {
    const { parts: made } = parts([{ kind: "button", id: "b", text: "é".repeat(2000) }]);
    expect(made[0]?.kind === "button" && made[0].text.length).toBe(SHORT_CHARS);
    const many = parts(Array.from({ length: 5000 }, () => ({ kind: "separator", id: "s" }))).parts.length;
    expect(many).toBeGreaterThan(1000);
    expect(many).toBeLessThan(1010);
    let deep: unknown = { kind: "separator", id: "s" };
    for (let index = 0; index < 5000; index += 1) {
      deep = { kind: "box", id: "s", parts: [deep] };
    }
    expect(JSON.stringify(parts([deep]).parts).match(/"box"/g)?.length).toBeLessThan(12);
  });

  it("the text of the clipboard is told from other JSON", () => {
    expect(openEnvelope('{"a":1}')).toBeNull();
    expect(openEnvelope('{"corlith":"parts",')).toBeNull();
    expect(openEnvelope('{"corlith":"parts","version":2,"parts":[]}')).toEqual({ kind: "newer" });
    expect(openEnvelope(' {"corlith":"parts","version":1,"site":"x","parts":[]}')).toMatchObject({ kind: "parts", site: "x" });
    expect(openEnvelope('{"corlith":"look","version":1,"look":3}')).toBeNull();
  });
});

it("the reserved anchors are those of the server", async () => {
  const { readFileSync } = await import("node:fs");
  const rust = readFileSync("../crates/corlith-composition/src/check_design.rs", "utf8");
  for (const [name, suffix] of [["const RESERVED:", ""], ["const RESERVED_STARTS", "x"]] as const) {
    const from = rust.indexOf(name);
    const words = [...rust.slice(rust.indexOf("=", from), rust.indexOf("];", from)).matchAll(/"([^"]+)"/g)].map((match) => match[1] ?? "");
    expect(words.length).toBeGreaterThan(0);
    expect(words.filter((word) => !isReservedAnchor(word + suffix))).toEqual([]);
  }
  expect(isReservedAnchor("opening")).toBe(false);
});
