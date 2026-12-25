/**
 * What designed pages weigh, by the method of `cargo xtask perf` (`xtask/perf/measure.mjs`):
 *
 *     node e2e/design-proofs/weights.ts
 *
 * Parts, stylesheets and scripts are the real ones, the listing's too.
 * Words come from the licence, since repeated filler would compress far better than a real page.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compile, TABLE } from "../../src/design/compile/compile.ts";
import { EVERY_KIND } from "../../src/test/parts.ts";
import type { AreaStyles, DesignedKind, ShownDesignedPart } from "../../src/types/design.ts";
import { item, type ServedTheme } from "./pages.ts";
import { bundle, REPOSITORY } from "./server.ts";

const words = readFileSync(join(REPOSITORY, "LICENSE"), "utf8").replace(/[^A-Za-z,. ]+/g, " ").split(/\s+/).filter((word) => word !== "");
const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;

/** A page under construction: its shown parts, and the design they were given. */
class Draft {
  readonly parts: Record<string, { styles: Record<string, AreaStyles> }> = {};
  readonly media: Record<string, object> = {};
  readonly kinds = new Set<DesignedKind>();
  count = 0;
  private word = 0;

  private readonly distinct: boolean;

  /** `distinct`: no two parts look the same, the most a sheet of this many parts can weigh. */
  constructor(distinct: boolean) {
    this.distinct = distinct;
  }

  text(length: number): string {
    const taken = Array.from({ length }, () => words[this.word++ % words.length]);
    return taken.join(" ");
  }

  /** A part of `kind` in one of the `variant`s of its look. */
  part(kind: DesignedKind, variant: number, make: () => object): ShownDesignedPart {
    const id = `p${this.count}`;
    const seed = this.distinct ? this.count : variant;
    this.count += 1;
    this.kinds.add(kind);
    this.parts[id] = { styles: styles(kind, variant, seed) };
    return { ...make(), look: { id } } as unknown as ShownDesignedPart;
  }

  heading(level: number, variant = level): ShownDesignedPart {
    return this.part("heading", variant, () => ({ part: "heading", level, runs: [{ text: this.text(5) }] }));
  }
  paragraph(length = 28, variant = 0): ShownDesignedPart {
    return this.part("paragraph", variant, () => ({ part: "paragraph", runs: [{ text: this.text(length) }] }));
  }
  button(variant = 0): ShownDesignedPart {
    return this.part("button", variant, () => ({ part: "button", text: this.text(2), link: { href: `/${this.text(1).toLowerCase()}` } }));
  }
  image(variant = 0): ShownDesignedPart {
    const file = `0190b000-0000-7000-8000-${String(this.count).padStart(12, "0")}`;
    const url = (rendition: string) => `/files/${file}/${rendition}?v=${(this.count * 2654435761).toString(16).slice(0, 12)}`;
    this.media[file] = {
      id: file,
      filename: `${this.text(2).toLowerCase().replace(/[^a-z]+/g, "-")}.jpg`,
      mime: "image/jpeg",
      size: 184_000 + this.count * 977,
      width: 1600,
      height: 1067,
      visibility: "public",
      image: true,
      url: `/files/${file}`,
      renditions: { thumbnail: url("thumbnail"), medium: url("medium"), large: url("large") },
      created_at: "2026-12-01T09:00:00Z",
    };
    return this.part("image", variant, () => ({ part: "media", node: { kind: "image", file, alt: this.text(5), rendition: "medium" } }));
  }
  box(variant: number, parts: () => ShownDesignedPart[]): ShownDesignedPart {
    return this.part("box", variant, () => ({ part: "box", parts: parts() }));
  }
  items(kind: "tabs" | "slides", count: number, parts: () => ShownDesignedPart[]): ShownDesignedPart {
    return this.part(kind, 0, () => ({ part: kind, label: this.text(2), ...(kind === "slides" ? { arrows: true, dots: true } : {}), items: Array.from({ length: count }, () => ({ title: this.text(2), parts: parts() })) }));
  }
}

const px = (value: number) => ({ length: value * 1000, unit: "px" as const });
const pick = <T>(values: readonly [T, ...T[]], at: number): T => values[at % values.length] ?? values[0];

function styles(kind: DesignedKind, variant: number, seed: number): Record<string, AreaStyles> {
  // Of 40 and more looks, each differs from the others in one spacing.
  const own = px(8 + (seed % 97)), small = px(4 + (seed % 23));
  switch (kind) {
    case "box":
      return {
        self: {
          base: {
            layout: pick(["column", "grid", "row"], variant),
            ...(variant % 3 === 1 ? { grid_columns: { equal: 3 } } : { align: "centre" }),
            gap: [{ size: "l" }],
            padding: [{ size: "xl" }, own],
            background: [{ colour: { token: pick(["surface", "background", "accent"], variant) } }],
            radius: [{ size: "m" }],
            ...(variant > 3 ? { shadow: [{ size: "m" }], border_width: [px(1)], border_style: "solid", border_colour: { token: "muted", opacity: 300 } } : {}),
          },
          at: { tablet: { ...(variant % 3 === 1 ? { grid_columns: { equal: 2 } } : {}), padding: [{ size: "l" }] }, phone: { layout: "column", padding: [{ size: "m" }, small] } },
          ...(variant > 3 ? { hover: { shadow: [{ size: "l" }], transform: [{ move: { x: px(0), y: px(-2) } }] } } : {}),
        },
      };
    case "heading":
      return { self: { base: { type: pick(["display", "title", "subtitle"], variant), text_colour: { token: "text" }, margin: [px(0), px(0), own, px(0)], text_align: "start" }, at: { phone: { type: "subtitle", text_align: "centre" } } } };
    case "paragraph":
      return { self: { base: { type: "text", text_colour: { token: "muted" }, max_width: { length: 60_000 + seed * 100, unit: "ch" }, line_height: 1600 }, at: { phone: { text_align: "centre" } } } };
    case "button":
      return {
        self: {
          base: { padding: [small, own], background: [{ colour: { token: "accent" } }], text_colour: { token: "accent_text" }, radius: [{ size: "round" }], font_weight: 600 },
          at: { phone: { width: { length: 100_000, unit: "%" } } },
          hover: { background: [{ colour: { hex: "#0a4148" } }] },
        },
      };
    case "image":
      return { self: { base: { width: { length: 100_000, unit: "%" }, radius: [own], proportion: { width: 3, height: 2 }, overflow: "hidden" } } };
    default:
      return { self: { base: { padding: [own], background: [{ colour: { token: "surface" } }], radius: [{ size: "l" }] }, at: { phone: { padding: [small] } } } };
  }
}

/** The shown parts with their class names, as the server's presenter will send them. */
function dressed(parts: unknown, classes: Record<string, Record<string, string[]>>): ShownDesignedPart[] {
  return JSON.parse(JSON.stringify(parts), (key, value: unknown) => {
    if (key === "look") {
      const names = classes[(value as { id: string }).id]?.self ?? [];
      return names.length === 0 ? undefined : { class: names.join(" ") };
    }
    return value;
  }) as ShownDesignedPart[];
}

/** The site's own sheet: the names a design may use, with the built-in values. */
const SITE_SHEET = `:root{${Object.entries(TABLE.scales).flatMap(([scale, sizes]) => Object.entries(sizes).map(([name, value]) => `--corlith-${scale}-${name}:${value}`)).join(";")}}`;

/** What every designed page fetches beside the site's script. */
const LOADS = ["basic"];
/** What a page with tabs, slides and a listing fetches too, all of it moving as it arrives. */
const HOLDERS = [...LOADS, "holders", "arrive", "icons", "listing"];

function weighed(name: string, draft: Draft, parts: ShownDesignedPart[], loads = LOADS) {
  const design = compile({ version: 1, parts: draft.parts });
  const page = item(name, dressed(parts, design.classes), theme, { media: draft.media });
  const sheets = [
    { href: "/design-styles/site/0123456789abcdef.css", css: SITE_SHEET },
    { href: `/design-styles/0190a000-0000-7000-8000-0000000000bb/${design.fingerprint}.css`, css: design.css },
  ];
  return { name, page, module: "src/pages/Site/Entity.tsx", loads, sheets, parts: draft.count, kinds: draft.kinds.size };
}

const card = (draft: Draft) => () => draft.box(4, () => [draft.image(), draft.heading(3), draft.paragraph(18)]);
const times = (count: number, make: () => ShownDesignedPart) => Array.from({ length: count }, make);

/** An opening, some text and a button: 12 parts of 5 kinds. */
function simple() {
  const draft = new Draft(false);
  const parts = [
    draft.box(0, () => [draft.heading(2, 0), draft.paragraph(30, 1), draft.button()]),
    draft.box(2, () => [draft.image(), draft.heading(2), draft.paragraph(60), draft.paragraph(60)]),
    draft.box(3, () => [draft.heading(2), draft.button()]),
  ];
  return weighed("simple", draft, parts);
}

/** Six entries with a picture, a title, a date and some words. */
function listing(draft: Draft): object {
  const [sample] = EVERY_KIND.listing?.slice(1) ?? [];
  if (sample?.part !== "listing") {
    throw new Error("no listing among the samples");
  }
  const { found } = sample;
  const [shown] = Object.values(found.displays);
  const items = Array.from({ length: 6 }, (_, index) => ({ ...found.items[0], id: `e${index}`, title: draft.text(5), language: "en" }));
  return { ...sample, look: undefined, found: { ...found, items, displays: Object.fromEntries(items.map(({ id }) => [id, shown])), urls: Object.fromEntries(items.map(({ id }) => [id, `/news/${id}`])) } };
}

/** The budget's page: 80 parts of 8 kinds with a listing, tabs and slides. */
function rich(name: string, distinct: boolean) {
  const draft = new Draft(distinct);
  const parts = [
    draft.box(0, () => [draft.heading(2, 0), draft.paragraph(30, 1), draft.button(), draft.button(1), draft.image(1)]),
    draft.box(1, () => times(6, card(draft))),
    draft.items("tabs", 3, () => [draft.heading(3), draft.paragraph(45), draft.button()]),
    draft.box(2, () => [draft.heading(2), draft.part("listing", 0, () => listing(draft))]),
    draft.items("slides", 4, () => [draft.paragraph(30, 2), draft.heading(4)]),
    draft.box(3, () => [draft.heading(2), draft.button()]),
  ];
  while (draft.count < 80) {
    parts.push(draft.paragraph(40));
  }
  return weighed(name, draft, parts, HOLDERS);
}

/** The largest page there may be, no two parts alike. */
function largest() {
  const draft = new Draft(true);
  const parts: ShownDesignedPart[] = [];
  while (draft.count < 996) {
    parts.push(draft.box(draft.count % 6, () => [draft.heading(3), draft.paragraph(12), draft.button()]));
  }
  while (draft.count < 1000) {
    parts.push(draft.paragraph(12));
  }
  return weighed("largest", draft, parts);
}

interface Weighed {
  page: string;
  html_gzip_bytes: number;
  total_gzip_bytes: number;
  ssr_ms_p50: number;
  ssr_ms_p95: number;
  assets: { file: string; gzip: number }[];
}

const dir = mkdtempSync(join(tmpdir(), "corlith-design-weights-"));
try {
  await bundle("src/main.tsx", join(dir, "client"));
  await bundle("src/ssr.tsx", join(dir, "ssr"), { ssr: true });
  const built = readdirSync(join(dir, "client/assets"));
  const linked = (...names: string[]) =>
    names.map((name) => {
      const file = built.find((one) => new RegExp(`^${name}-[^.]*\\.css$`).test(one)) ?? "";
      return { href: `/build/assets/${file}`, css: readFileSync(join(dir, "client/assets", file), "utf8") };
    });
  // A chunk others import from has its file as its key in the manifest, not its source.
  const manifest = JSON.parse(readFileSync(join(dir, "client/.vite/manifest.json"), "utf8")) as Record<string, { file: string }>;
  const chunkOf = (name: string) => {
    const [key] = Object.entries(manifest).find(([, { file }]) => file.startsWith(`assets/${name}-`) && file.endsWith(".js")) ?? [];
    if (key === undefined) {
      throw new Error(`no chunk ${name} in the build`);
    }
    return key;
  };
  const pages = [simple(), rich("rich", false), rich("rich, no two parts alike", true), largest()].map((page) => ({ ...page, loads: page.loads.map(chunkOf), sheets: [...linked("parts-basic", ...(page.loads === HOLDERS ? ["parts-active", "parts-live", "motion"] : [])), ...page.sheets] }));
  writeFileSync(join(dir, "pages.json"), JSON.stringify(pages));
  const output = execFileSync(process.execPath, [join(REPOSITORY, "xtask/perf/measure.mjs")], {
    env: { ...process.env, PERF_BUILD: join(dir, "client"), PERF_SSR: join(dir, "ssr/ssr.js"), PERF_PAGES: join(dir, "pages.json"), PERF_RUNS: process.env.PERF_RUNS ?? "100" },
    encoding: "utf8",
  });
  const measured = JSON.parse(output) as { pages: Weighed[] };
  const rows = measured.pages.map((row) => {
    const sent = pages.find((page) => page.name === row.page);
    const sum = (wanted: (file: string) => boolean) => row.assets.filter(({ file }) => wanted(file)).reduce((total, { gzip }) => total + gzip, 0);
    const own = /assets\/(basic|Picture|holders|arrive|icons|switch|screens|listing|picture)-.*js$/;
    return {
      page: row.page,
      parts: sent?.parts ?? 0,
      kinds: sent?.kinds ?? 0,
      total: row.total_gzip_bytes,
      html: row.html_gzip_bytes,
      sheets: sum((file) => file.startsWith("/design-styles/") || /assets\/(parts-basic|parts-shared|parts-active|parts-live|motion)-.*css$/.test(file)),
      scripts: sum((file) => own.test(file)),
      ms_p95: row.ssr_ms_p95,
    };
  });
  process.stdout.write(`${JSON.stringify(rows, null, 2)}\n`);
} finally {
  rmSync(dir, { recursive: true });
}
