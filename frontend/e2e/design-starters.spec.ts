/**
 * The ready-made pages and sections as visitors get them: they fit a phone, have no accessibility
 * violations in light and dark, and use nothing the theme does not give them.
 * `CORLITH_STARTER_PICTURES=<folder>` takes a picture of each at 1440 and 390 pixels, light and dark.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import type { Page as PageObject } from "@inertiajs/core";
import type { Page } from "@playwright/test";
import { compile, TABLE } from "../src/design/compile/compile";
import { listsOf, shownPart } from "../src/design/canvas/shown";
import { siteSheet } from "../src/design/site/sheet";
import { slotsOf } from "../src/design/store/document";
import { made, type PictureName, type Pictures, type Starter } from "../src/design/starters/make";
import { SECTIONS } from "../src/design/starters/list";
import { PAGES } from "../src/design/starters/pages";
import { Messages, type CatalogueData } from "../src/lib/messages";
import type { FileView } from "../src/types/contract";
import type { DesignedPart, OwnDesign, ShownDesignedPart, ShownLook, SiteStyles } from "../src/types/design";
import { oneLayer } from "./design-proofs/layers";
import { item, screensSheet, type ServedTheme } from "./design-proofs/pages";
import { built, rendered, REPOSITORY, serve, type Site } from "./design-proofs/server";
import { expect, test } from "./support";

const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;
const catalogue = readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.public.json"), "utf8");
const english = new Messages(JSON.parse(readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.admin.json"), "utf8")) as CatalogueData);
/** Corlith's own look, which follows the visitor's light or dark; the sample theme is light alone. */
const OWN_LOOK = { id: null, version: null, preview: false, stylesheets: [], tokens: null, classes: [], zones: ["header", "navigation", "footer"], arrangements: { home: "single", item: "single", term: "single", error: "single", account: "single" }, logo: null };
const LOOKS = ["harbour", "own"] as const;
/** The page's title over a section: a word that is wider than a telephone has to break. */
const LONG_WORD = "Donaudampfschifffahrtsgesellschaft";
/** A site whose owner has set nothing. */
const PLAIN: SiteStyles = { version: 1, colours: [], fonts: [], type_styles: [], sizes: [], shared: [], elements: {}, devices: [] };
/** `CORLITH_STARTERS=<name,name>` looks at a few alone. */
const ASKED = process.env.CORLITH_STARTERS?.split(",");
const STARTERS: readonly Starter[] = [...PAGES, ...SECTIONS.map((section) => ({ ...section, name: `section-${section.name}` }))].filter(({ name }) => ASKED?.includes(name) ?? true);
const SIZES: Record<PictureName, [number, number]> = { hills: [1600, 900], table: [1200, 900], street: [1200, 900], leaves: [1200, 900], lights: [1600, 1000], stones: [1200, 1200], "person-one": [900, 900], "person-two": [900, 900], "person-three": [900, 900] };
const NAMES = Object.keys(SIZES) as PictureName[];
const idOf = (name: PictureName) => `0190e000-0000-7000-8000-${String(NAMES.indexOf(name) + 1).padStart(12, "0")}`;
const pictures: Pictures = Object.fromEntries(NAMES.map((name) => [name, idOf(name)]));
const media: Record<string, FileView> = Object.fromEntries(
  NAMES.map((name) => [idOf(name), { id: idOf(name), filename: `${name}.webp`, mime: "image/webp", size: 1, width: SIZES[name][0], height: SIZES[name][1], visibility: "public", image: true, url: `/pictures/${name}.webp`, renditions: {}, created_at: "2026-12-01T09:00:00Z" }]),
);

/** What the server makes of a stored page: each part as it is shown, with the names of its looks. */
function shown(parts: readonly DesignedPart[], design: OwnDesign): { parts: ShownDesignedPart[]; css: string } {
  const { css, classes } = compile(design);
  const show = (part: DesignedPart): ShownDesignedPart[] => {
    const drawn = shownPart(part, "");
    if (drawn === null) {
      return [];
    }
    // A copy: its lists are the stored part's own.
    const one = structuredClone(drawn);
    const lists = listsOf(one) as ShownDesignedPart[][];
    slotsOf(part).forEach((inside, at) => lists[at]?.splice(0, Infinity, ...inside.flatMap(show)));
    const entry = design.parts?.[part.id];
    const { self, ...areas } = classes[part.id] ?? {};
    const picture = entry?.styles?.self?.base?.background?.find((layer) => "picture" in layer);
    const look: ShownLook = {
      ...(self === undefined ? {} : { class: self.join(" ") }),
      ...(Object.keys(areas).length === 0 ? {} : { areas: Object.fromEntries(Object.entries(areas).map(([area, names]) => [area, names.join(" ")])) }),
      ...(entry?.element === undefined ? {} : { element: entry.element }),
      ...(entry?.anchor === undefined ? {} : { anchor: entry.anchor }),
      ...(picture === undefined ? {} : { behind: [{ node: { kind: "image", file: picture.picture.file, alt: "" }, picture: picture.picture }] }),
    };
    return [{ ...one, ...(Object.keys(look).length === 0 ? {} : { look }) }];
  };
  return { parts: parts.flatMap(show), css };
}

declare global {
  interface Window {
    /** What was wider than the window in any frame since the page began to load. */
    reachedOver?: string[];
  }
}

/** Visitors with a slow telephone see every step of a page that is loading, so each frame is measured. */
function watchWidth(): void {
  const seen = (window.reachedOver = [] as string[]);
  const look = () => {
    if (document.documentElement.scrollWidth > innerWidth) {
      for (const element of document.querySelectorAll("body *")) {
        // Its words too: they can reach out of a box that fits.
        const words = document.createRange();
        words.selectNodeContents(element);
        const right = Math.max(element.getBoundingClientRect().right, words.getBoundingClientRect().right);
        const name = `${element.tagName} ${element.getAttribute("class") ?? ""}`;
        if (right > innerWidth + 0.5 && !seen.some((one) => one.startsWith(`${name}:`))) {
          seen.push(`${name}: ${Math.round(right)} of ${innerWidth} at ${Math.round(performance.now())} ms, ${document.styleSheets.length} sheets`);
        }
      }
    }
    requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
}

let site: Site;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  const pages: Record<string, PageObject> = {};
  const sheets: Record<string, string> = {};
  for (const starter of STARTERS) {
    let at = 0;
    const { parts, design } = made(starter, () => `s${(at += 1)}`, pictures, (id) => english.format(id));
    const page = shown(parts, design);
    for (const look of LOOKS) {
    const path = `/${look}/${starter.name}`;
    sheets[path] = page.css;
    const sent = item(LONG_WORD, page.parts, theme, { media, ...(look === "own" ? { theme: OWN_LOOK } : {}) });
    Object.assign((sent.props.display as { items: object[] }).items[0] ?? {}, { label_position: "none", note: undefined });
    const styles = { sheets: [`/design-styles${path}.css`], frame: starter.page?.frame ?? "theme", hide_title: starter.page?.hide_title === true, reading_bar: false };
    pages[path] = { ...sent, url: path, props: { ...sent.props, page_styles: styles } };
    }
  }
  const { bodies } = await rendered(Object.fromEntries(Object.entries(pages).map(([path, sent]) => [path, { ...sent, catalogue: JSON.parse(catalogue) as object }])));
  const client = await built("src/main.tsx");
  const files = new Map<string, string | Buffer>(client.files);
  const layered = oneLayer({ app: String(client.files.get(client.style)), tokens: theme.tokens, theme: theme.stylesheet });
  files.set(client.style, layered.app);
  files.set("/theme-tokens/tokens.css", layered.tokens);
  files.set("/theme-assets/theme.css", layered.theme);
  files.set("/design-styles/site.css", siteSheet(PLAIN, TABLE.devices) + screensSheet(TABLE.devices));
  files.set("/interface/en/public.json", catalogue);
  for (const name of NAMES) {
    files.set(`/pictures/${name}.webp`, readFileSync(join(REPOSITORY, `frontend/src/design/starters/pictures/${name}.webp`)));
  }
  for (const [path, css] of Object.entries(sheets)) {
    const themed = path.startsWith("/harbour/") ? '<link rel="stylesheet" href="/theme-tokens/tokens.css"><link rel="stylesheet" href="/theme-assets/theme.css">' : "";
    files.set(`/design-styles${path}.css`, css);
    files.set(
      path,
      `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Starter</title>` +
        `<link rel="preload" href="/interface/en/public.json" as="fetch" crossorigin="anonymous" data-messages="">` +
        `<link rel="stylesheet" href="${client.style}">${themed}<link rel="stylesheet" href="/design-styles/site.css"><link rel="stylesheet" href="/design-styles${path}.css" data-theme-style=""><script type="module" src="${client.script}"></script></head>` +
        `<body>${bodies.get(path) ?? ""}</body></html>`,
    );
  }
  site = await serve(files);
});

test.afterAll(async () => {
  await site.close();
});

async function open(page: Page, name: string): Promise<void> {
  await page.goto(`${site.origin}/${name}`);
  await expect.poll(() => page.locator(".composition").evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber")))).toBe(true);
  await page.waitForLoadState("networkidle");
}

for (const { name } of STARTERS) {
  test(`${name}: fits a wide window and a phone, and has no accessibility violations in light and dark`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.addInitScript(watchWidth);
    const pictured = process.env.CORLITH_STARTER_PICTURES;
    // What counts up or arrives is at its end.
    await page.emulateMedia({ reducedMotion: "reduce" });
    for (const look of LOOKS) for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await open(page, `${look}/${name}`);
      expect(await page.evaluate(() => window.reachedOver ?? []), `${look}, ${width} pixels, while it loads`).toEqual([]);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${look}, ${width} pixels`).toBe(true);
      for (const colorScheme of look === "own" ? (["light", "dark"] as const) : (["light"] as const)) {
        await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
        // Dark is dark: a check of the same colours twice would say nothing.
        const shade = await page.locator("body").evaluate((body) => Number(/\d+/.exec(getComputedStyle(body).backgroundColor)?.[0] ?? -1));
        expect(colorScheme === "dark" ? shade < 80 : shade > 200, `${look} ${colorScheme}: ${shade}`).toBe(true);
        expect((await new AxeBuilder({ page }).analyze()).violations.map(({ id, nodes }) => [id, nodes.map(({ html }) => html)])).toEqual([]);
        if (pictured !== undefined) {
          await page.screenshot({ path: join(pictured, `${name}-${look}-${width}-${colorScheme}.png`), fullPage: true });
        }
      }
    }
  });
}
