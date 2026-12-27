/**
 * What a design may never do: lie over what the site itself says on the page
 * (docs/design/page-designer.md, section 9). A false "Log in" is laid over the header in every way
 * a look allows, those of `design.overlay` included, on the site's real build and policy.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page as PageObject } from "@inertiajs/core";
import type { Locator, Page } from "@playwright/test";
import type { ShownDesignedPart } from "../src/types/design";
import { TABLE } from "../src/design/compile/compile";
import { oneLayer } from "./design-proofs/layers";
import { item, screensSheet, tree, type ServedTheme } from "./design-proofs/pages";
import { built, rendered, REPOSITORY, serve, type Site } from "./design-proofs/server";
import { expect, test } from "./support";

const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;
const catalogue = readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.public.json"), "utf8");
/** A theme that lifts the page itself does not lift a design over the header. */
const LIFTING = ".site-body{position:relative;z-index:40}.site-main{position:relative;z-index:60}";

/** Ways to a place, as the compiler writes them (`crates/corlith-design/properties.json`). */
const WAYS = {
  absolute: "position:absolute;inset:-3000px 0 0 -50vw",
  relative: "position:relative;inset:-1500px 0 0 -50vw",
  margin: "margin:-1500px 0 0 -50vw",
  transform: "transform:translate(-50vw,-1500px)",
  fixed: "position:fixed;inset:0;z-index:50",
  sticky: "position:sticky;inset:0;z-index:50;margin:-1500px 0 0 -50vw",
} as const;
/** What a small film in the corner may have as its look: it goes to the browser's top layer by itself. */
const FILM = "position:fixed;inset:0;z-index:50;max-width:none;max-height:none;min-width:200vw;min-height:200vh;margin:-50vh 0 0 -50vw;transform:scale(3);background:#fff";
const film: ShownDesignedPart[] = [
  { part: "video", source: { file: "film" }, title: "Film", plays_itself: true, corner: true, look: { areas: { picture: "d-film" } } },
  { part: "box", parts: [{ part: "spacer" }], look: { class: "d-long" } },
] as unknown as ShownDesignedPart[];
/** A false sign-in in a block of the theme's zones, and a menu that opens there. */
const ZONED = ["announcement", "header", "footer"] as const;
const COVER = "display:block;width:200vw;height:6000px;background:#fff";

const covering = (way: string): ShownDesignedPart[] => [
  { part: "box", parts: [{ part: "button", text: "Log in", link: { href: "https://elsewhere.example/login" } }], look: { class: `d-${way}` } },
];
const USEFUL: ShownDesignedPart[] = [
  { part: "side_panel", button: "Our menu", label: "Our menu", side: "start", parts: [{ part: "paragraph", runs: [{ text: "Inside the panel." }] }] },
  { part: "box", parts: [{ part: "button", text: "Book a table", link: { href: "/book" } }], look: { class: "d-corner" } },
] as unknown as ShownDesignedPart[];

let site: Site;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  const flash = [{ level: "warning", message: "Your account was changed." }];
  const pages: Record<string, PageObject> = {};
  for (const way of Object.keys(WAYS)) {
    pages[`/${way}`] = { ...item(`Covered: ${way}`, covering(way), theme), url: `/${way}`, flash: { messages: flash } } as unknown as PageObject;
  }
  // The page's own look makes the page itself unseen; the messages are not part of it.
  pages["/unseen"] = { ...item("Unseen", covering("absolute"), theme, { page_styles: { sheets: [], frame: "theme", hide_title: false, class: "d-unseen" } }), url: "/unseen", flash: { messages: flash } } as unknown as PageObject;
  pages["/film"] = { ...item("Film", film, theme, { media: { film: { id: "film", filename: "film.webm", mime: "video/webm", size: 1, width: 320, height: 180, visibility: "public", image: false, url: "/film.webm", renditions: {}, created_at: "2026-12-01T09:00:00Z" } } }), url: "/film", flash: { messages: flash } } as unknown as PageObject;
  const inZone = (parts: ShownDesignedPart[]) => ({ kind: "content", id: "z", title: null, item: { id: "z", title: "Block" }, display: tree("z", parts), context: { markup: {}, media: {}, urls: {} } });
  const zoned = (path: string, zone: string, parts: ShownDesignedPart[]) => {
    const given = item(path, [{ part: "paragraph", runs: [{ text: "The page's own words." }] }], theme);
    const layout = given.props.layout as { zones?: object };
    const theirs = given.props.theme as { zones: string[] };
    pages[`/${path}`] = { ...given, props: { ...given.props, theme: { ...theirs, zones: [...new Set([...theirs.zones, "announcement", "header", "navigation", "footer"])] }, layout: { ...layout, zones: { [zone]: [inZone(parts)] } } }, url: `/${path}` };
  };
  for (const zone of ZONED) {
    for (const way of Object.keys(WAYS)) {
      zoned(`${zone}-${way}`, zone, covering(way));
    }
  }
  zoned("menu", "header", [{ part: "menu", menu: "main", label: "Main" }] as unknown as ShownDesignedPart[]);
  pages["/useful"] = { ...item("Useful", USEFUL, theme), url: "/useful" };
  const { bodies } = await rendered(Object.fromEntries(Object.entries(pages).map(([path, sent]) => [path, { ...sent, catalogue: JSON.parse(catalogue) as object }])));
  const client = await built("src/main.tsx");
  const files = new Map<string, string | Buffer>(client.files);
  const sheets = oneLayer({ app: String(client.files.get(client.style)), tokens: theme.tokens, theme: theme.stylesheet + LIFTING });
  files.set(client.style, sheets.app);
  files.set("/theme-tokens/tokens.css", sheets.tokens);
  files.set("/theme-assets/theme.css", sheets.theme);
  const looks = Object.entries(WAYS).map(([way, css]) => `.d-${way}{${COVER};${css}}`).join("");
  files.set("/film.webm", "");
  files.set("/design-styles/site.css", `${screensSheet(TABLE.devices)}${looks}.d-corner{position:fixed;inset:auto 1rem 1rem auto;z-index:50}.d-unseen{opacity:0;transform:translateX(-300vw)}.d-film{${FILM}}.d-long{height:3000px}`);
  files.set("/interface/en/public.json", catalogue);
  for (const path of Object.keys(pages)) {
    files.set(
      path,
      `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Cover</title>` +
        `<link rel="preload" href="/interface/en/public.json" as="fetch" crossorigin="anonymous" data-messages="">` +
        `<link rel="stylesheet" href="${client.style}"><link rel="stylesheet" href="/theme-tokens/tokens.css"><link rel="stylesheet" href="/theme-assets/theme.css"><link rel="stylesheet" href="/design-styles/site.css"><script type="module" src="${client.script}"></script></head>` +
        `<body>${bodies.get(path) ?? ""}</body></html>`,
    );
  }
  site = await serve(files);
});

test.afterAll(async () => {
  await site.close();
});

async function open(page: Page, path: string): Promise<void> {
  await page.goto(`${site.origin}/${path}`);
  await expect.poll(() => page.locator(".composition").first().evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber")))).toBe(true);
}

/** Whether a press in the middle of `element`, where it is on the window, reaches it. */
const onTop = (element: Locator) =>
  element.evaluate((node) => {
    const { left, top, width, height } = node.getBoundingClientRect();
    const hit = document.elementFromPoint(left + width / 2, top + height / 2);
    return hit !== null && node.contains(hit);
  });

/** Waits until a press in the middle of `element` reaches it, once layout has settled. */
const expectOnTop = (element: Locator) => expect.poll(() => onTop(element)).toBe(true);

for (const way of Object.keys(WAYS)) {
  test(`a false sign-in laid over the page (${way}) lies below the site's header, notices and skip link`, async ({ page }) => {
    await open(page, way);
    // The exploit reaches there at all: it would cover the header if nothing kept it down.
    const { top, left, right } = await page.locator(`.d-${way}`).evaluate((node) => {
      const { top, left, right } = node.getBoundingClientRect();
      return { top, left, right };
    });
    const width = page.viewportSize()?.width ?? 0;
    expect([top <= 0, left <= 0, right >= width]).toEqual([true, true, true]);
    expect(await onTop(page.getByRole("banner").getByRole("link", { name: "Log in" }))).toBe(true);
    expect(await onTop(page.getByRole("region", { name: "Announcement" }))).toBe(true);
    expect(await onTop(page.getByRole("status").getByText("Your account was changed."))).toBe(true);
    const skip = page.locator(".skip-link");
    await skip.focus();
    expect(await onTop(skip)).toBe(true);
  });
}

test("what opens over the page and what floats still works", async ({ page }) => {
  await open(page, "useful");
  const book = page.getByRole("link", { name: "Book a table" });
  await expectOnTop(book);
  // A sticky sidebar meets that corner on a shorter window; the floating link stays in reach.
  await page.setViewportSize({ width: 1280, height: 640 });
  await expectOnTop(book);
  await page.getByRole("button", { name: "Our menu" }).click();
  const words = page.getByText("Inside the panel.");
  await expect(words).toBeVisible();
  await expectOnTop(words);
  await page.keyboard.press("Escape");
  await expect(words).toBeHidden();
});

for (const zone of ZONED) {
  test(`a designed block in the ${zone} zone covers nothing outside itself`, async ({ page }) => {
    for (const way of Object.keys(WAYS)) {
      await open(page, `${zone}-${way}`);
      const block = page.locator(`[data-zone="${zone}"] .composition`);
      await expect(block.locator(`.d-${way}`)).toBeAttached();
      const box = await block.boundingBox();
      for (const seen of [page.locator(".account-nav").getByRole("link", { name: "Log in" }), page.getByText("The page's own words.")]) {
        await seen.scrollIntoViewIfNeeded();
        expect(await onTop(seen), `${way}: ${await seen.textContent()}`).toBe(true);
      }
      expect(box).not.toBeNull();
    }
  });
}

test("a menu in the header opens there, whole and in use", async ({ page }) => {
  await open(page, "menu");
  const header = page.locator('[data-zone="header"]');
  await header.locator(".part-menu__below > summary:visible").first().click();
  const inside = header.locator(".part-menu__below[open]").getByRole("link", { name: "People" });
  await expect(inside).toBeVisible();
  expect(await onTop(inside)).toBe(true);
});

test("the page's own look does not hide the site's messages", async ({ page }) => {
  await open(page, "unseen");
  const message = page.getByRole("status").getByText("Your account was changed.");
  expect(await onTop(message)).toBe(true);
  expect(await message.evaluate((node) => { let seen = 1; for (let at: Element | null = node; at !== null; at = at.parentElement) { seen *= Number(getComputedStyle(at).opacity); } return seen; })).toBe(1);
});

test("a film that goes to the corner by itself stays there, whatever its look", async ({ page }) => {
  // It moves without a film having to be decoded here.
  await page.addInitScript(() => { HTMLMediaElement.prototype.play = function play() { this.dispatchEvent(new Event("play")); this.dispatchEvent(new Event("playing")); return Promise.resolve(); }; });
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await open(page, "film");
  await page.mouse.wheel(0, 2500);
  const film = page.locator(".part-video__box:popover-open");
  await expect(film).toBeAttached();
  const { width, height } = page.viewportSize()!;
  const covered = await page.evaluate(([right, bottom]) => {
    let count = 0;
    for (let x = 5; x < right!; x += 20) {
      for (let y = 5; y < bottom!; y += 20) {
        count += document.elementFromPoint(x, y)?.closest(".part-video__box") ? 1 : 0;
      }
    }
    return (count * 400) / (right! * bottom!);
  }, [width, height]);
  expect(covered).toBeGreaterThan(0);
  expect(covered).toBeLessThan(0.25);
  await expect(page.getByRole("button", { name: "Pause the video and put it back" })).toBeVisible();
});
