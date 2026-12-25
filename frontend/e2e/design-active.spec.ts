/**
 * The parts of designed pages that open, turn, slide, count or arrive: keyboards, pauses, less
 * motion, pages without scripts, and that nothing on the page moves when scripts come. In the
 * site's real build under its production policy; needs no running site.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page as PageObject } from "@inertiajs/core";
import type { Browser, Page } from "@playwright/test";
import type { ShownDesignedPart } from "../src/types/design";
import { TABLE } from "../src/design/compile/compile";
import { EVERY_KIND, FILM, PARTS_CONTEXT } from "../src/test/parts";
import { oneLayer } from "./design-proofs/layers";
import { item, screensSheet, type ServedTheme } from "./design-proofs/pages";
import { built, rendered, REPOSITORY, serve, type Site } from "./design-proofs/server";
import { expect, test } from "./support";

const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;
const catalogue = readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.public.json"), "utf8");
const ACTIVE = ["tabs", "accordion", "slides", "flip", "side_panel", "hint", "counter", "progress", "rating", "countdown", "chart", "changing_text", "motion"] as const;

const far = (name: string): ShownDesignedPart[] => [...Array.from({ length: 40 }, (): ShownDesignedPart => ({ part: "spacer" })), ...(EVERY_KIND[name] ?? [])];
const words = (text: string): ShownDesignedPart => ({ part: "paragraph", runs: [{ text }] });
const PAGES: Record<string, ShownDesignedPart[]> = {
  ...Object.fromEntries(ACTIVE.map((name) => [name, [...(EVERY_KIND[name] ?? []), words("After it all")]])),
  countdown: (EVERY_KIND.countdown ?? []).map((part, index) => (part.part === "countdown" && index === 0 ? { ...part, until: new Date(Date.now() + 200 * 86_400_000).toISOString() } : part)),
  "far-counter": far("counter"),
  "far-progress": far("progress"),
  "far-motion": far("motion"),
  // Folded on a screen of the site's own making.
  "own-screen": [{ part: "tabs", label: "Boats", folds_on: { on: "small_tablet", max: 900 }, items: [{ title: "Skiffs", parts: [words("Quick.")] }, { title: "Cutters", parts: [words("Strong.")] }] }],
  scrolled: [{ part: "box", parts: Array.from({ length: 40 }, () => words("Above.")) }, ...(EVERY_KIND.motion ?? []).slice(3, 4), { part: "box", parts: Array.from({ length: 40 }, () => words("Below.")) }],
  drawn: [{ part: "box", parts: Array.from({ length: 40 }, () => words("Above.")) }, ...(EVERY_KIND.icon ?? []).filter((part) => part.part === "icon" && part.draws?.when === "seen")],
  ticker: (EVERY_KIND.listing ?? []).filter((part) => part.part === "listing" && part.layout === "ticker"),
  aids: Array.from({ length: 80 }, () => words("A long page.")),
  ring: [{ part: "tabs", label: "The year", ring: true, items: ["Spring", "Summer", "Autumn", "Winter", "Repairs", "Racing"].map((title) => ({ title, parts: [words(`${title} at the yard.`)] })) }],
  corner: [{ part: "video", source: { file: FILM }, title: "The launch", corner: true }, { part: "box", parts: Array.from({ length: 60 }, () => words("Below.")) }],
  tilts: [{ part: "box", look: { tilts: true }, parts: [words("Lean.")] }],
  stops: ["Boats", "Prices", "Visit"].map((title) => ({ part: "box" as const, look: { element: "section" as const }, parts: [{ part: "heading" as const, level: 2, runs: [{ text: title }] }, ...Array.from({ length: 20 }, () => words("Read on."))] })),
  plain: [words("Nothing that moves.")],
};

let site: Site;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  const pages: Record<string, PageObject> = Object.fromEntries(Object.entries(PAGES).map(([name, parts]) => [`/${name}`, { ...item(name, parts, theme, PARTS_CONTEXT as unknown as Record<string, unknown>), url: `/${name}` }]));
  // The page's own design, and nothing else that is designed: as the server sends both.
  const styled = JSON.parse(JSON.stringify(pages["/aids"]).replace('"kind":"composition"', '"kind":"composition","styles":{"sheets":[],"frame":"theme","hide_title":false}')) as PageObject;
  styled.props.page_styles = { ...(styled.props.page_styles as object), reading_bar: true, to_top: "ring" };
  pages["/aids"] = styled;
  const stops = pages["/stops"];
  if (stops !== undefined) {
    stops.props.page_styles = { ...(stops.props.page_styles as object), snaps: true, dots: true, to_top: "none" };
  }
  // No design at all: the site has its button all the same.
  const bare = JSON.parse(JSON.stringify(pages["/aids"])) as PageObject;
  delete bare.props.page_styles;
  bare.props.layout = { ...(bare.props.layout as object), to_top: "words" };
  pages["/bare"] = { ...bare, url: "/bare" };
  const { bodies } = await rendered(Object.fromEntries(Object.entries(pages).map(([path, sent]) => [path, { ...sent, catalogue: JSON.parse(catalogue) as object }])));
  const client = await built("src/main.tsx");
  const files = new Map<string, string | Buffer>(client.files);
  const sheets = oneLayer({ app: String(client.files.get(client.style)), tokens: theme.tokens, theme: theme.stylesheet });
  files.set(client.style, sheets.app);
  files.set("/theme-tokens/tokens.css", sheets.tokens);
  files.set("/theme-assets/theme.css", sheets.theme);
  files.set("/design-styles/site.css", screensSheet([{ name: "small_tablet", max: 900 }, ...TABLE.devices]));
  files.set("/interface/en/public.json", catalogue);
  for (const path of Object.keys(pages)) {
    files.set(
      path,
      `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Parts</title>` +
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

test.beforeEach(async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
});

/** Open a page and wait until its scripts have taken it over. */
async function open(page: Page, name: string): Promise<void> {
  await page.goto(`${site.origin}/${name}`);
  await expect.poll(() => page.locator(".composition").evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber")))).toBe(true);
  await page.waitForLoadState("networkidle");
}

async function withoutScripts(browser: Browser, name: string): Promise<Page> {
  const page = await (await browser.newContext({ javaScriptEnabled: false, viewport: { width: 1280, height: 900 } })).newPage();
  await page.goto(`${site.origin}/${name}`);
  return page;
}

for (const name of ACTIVE) {
  test(`${name}: nothing on the page moves when scripts come`, async ({ page }) => {
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: 900 });
      // Held back, so that the page is first seen as it is before any script.
      let release = (): void => undefined;
      const held = new Promise<void>((done) => { release = done; });
      await page.route("**/build/**/*.js", async (route) => {
        await held;
        await route.continue();
      });
      const places = () => page.locator(".composition").evaluate((root) => [...root.children].filter(({ tagName }) => tagName !== "LINK").map((element) => {
        const { top, height } = element.getBoundingClientRect();
        return [element.className, Math.round(top + scrollY), Math.round(height)].join(" ").replace(/ (part-tabs--(live|folded)|part-flip--live|motion\S*)/g, "");
      }));
      await page.goto(`${site.origin}/${name}`, { waitUntil: "commit" });
      await expect(page.locator(".composition")).toBeVisible();
      // WebKit draws nothing before the sheets are there, but answers with places nobody sees.
      await expect.poll(() => page.evaluate(() => document.readyState !== "loading" && [...document.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')].every(({ sheet }) => sheet !== null))).toBe(true);
      if (name === "motion") {
        // Its first part arrives as the page opens, for half a second.
        await page.waitForTimeout(1000);
      }
      const before = await places();
      release();
      await expect.poll(() => page.locator(".composition").evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber")))).toBe(true);
      await page.waitForLoadState("networkidle");
      expect(await places(), `${width} pixels`).toEqual(before);
      await page.unroute("**/build/**/*.js");
    }
  });
}

test("slides keep their arrows and dots where the sheets are slow and the page is drawn again", async ({ page }) => {
  await page.route("**/*.css", async (route) => {
    await new Promise((done) => setTimeout(done, 400));
    await route.continue();
  });
  // A date the browser writes otherwise than the server: React draws the whole page again.
  await page.route("**/slides", async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, body: (await answer.text()).replace(/(<time[^>]*>)[^<]*/, "$1Another day") });
  });
  await open(page, "slides");
  await expect(page.getByText("Another day")).toHaveCount(0);
  await expect(page.locator(".part-carousel__bar")).toHaveCount(2);
  await expect(page.locator(".part-carousel__arrow--next")).toHaveCount(2);
});

test("each page fetches only the scripts and sheets of what it has", async ({ page }) => {
  const asked = new Set<string>();
  page.on("request", (request) => asked.add(new URL(request.url()).pathname));
  const seen = async (name: string) => {
    asked.clear();
    await open(page, name);
    return [...asked].flatMap((path) => /\/(holders|accordion|asides|values|arrive|parts-active|parts-values|motion)-[^/]*$/.exec(path)?.[1] ?? []).sort();
  };
  expect(await seen("plain")).toEqual([]);
  expect(await seen("tabs")).toEqual(["holders", "parts-active"]);
  expect((await seen("accordion")).filter((name) => name !== "arrive")).toEqual(["accordion", "parts-active"]);
  expect((await seen("flip")).filter((name) => name !== "arrive")).toEqual(["asides", "parts-active"]);
  expect((await seen("rating")).filter((name) => name !== "arrive")).toEqual(["parts-values", "values"]);
  expect(await seen("motion")).toEqual(["arrive", "motion"]);
});

test("tabs are gone through with the arrow keys, and an address opens the one it is in", async ({ page }) => {
  await open(page, "tabs");
  const tabs = page.getByRole("tablist", { name: "Our boats" }).getByRole("tab");
  await tabs.first().focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.nth(1)).toBeFocused();
  await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("tabpanel", { name: "Cutters" })).toBeVisible();
  await expect(page.getByText("Light and quick.")).toBeHidden();
  await page.keyboard.press("End");
  await expect(page.getByText("Two masts.")).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.first()).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Home");
  await expect(tabs.first()).toBeFocused();
  await page.evaluate(() => { location.hash = "weather"; });
  await expect(page.getByRole("heading", { name: "Made for weather" })).toBeInViewport();
  const side = page.getByRole("tablist", { name: "The yard" }).getByRole("tab");
  await side.first().focus();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByText("Along the quay.")).toBeVisible();
  await page.keyboard.press("ArrowUp");
  await expect(side.first()).toBeFocused();
});

test("on a narrow screen the titles lie over their panels, also on a screen of the site's own", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await open(page, "tabs");
  await expect(page.getByRole("tablist", { name: "Our boats" })).toBeHidden();
  const cutters = page.getByRole("button", { name: "Cutters" });
  await expect(cutters).toHaveAttribute("aria-expanded", "false");
  await cutters.press("Enter");
  await expect(page.getByRole("heading", { name: "Made for weather" })).toBeVisible();
  await expect(page.getByText("Light and quick.")).toBeHidden();
  await cutters.press("Space");
  await expect(page.getByRole("heading", { name: "Made for weather" })).toBeHidden();
  await page.setViewportSize({ width: 850, height: 800 });
  await open(page, "own-screen");
  await page.getByRole("button", { name: "Cutters" }).click();
  await expect(page.getByText("Strong.")).toBeVisible();
  await page.setViewportSize({ width: 1000, height: 800 });
  await expect(page.getByRole("tab", { name: "Cutters" })).toHaveAttribute("aria-selected", "true");
});

test("one panel of an accordion is open at a time, by keyboard", async ({ page }) => {
  await open(page, "accordion");
  await expect(page.getByText("A winter.")).toBeVisible();
  await page.locator("summary", { hasText: "Do you repair?" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Wooden boats of any age.")).toBeVisible();
  await expect(page.getByText("A winter.")).toBeHidden();
  await page.keyboard.press("Space");
  await expect(page.getByText("Wooden boats of any age.")).toBeHidden();
});

const slide = (page: Page) => page.getByRole("region", { name: "From the yard" }).locator(".part-carousel__dot").evaluateAll((dots) => dots.findIndex((dot) => dot.getAttribute("aria-pressed") === "true"));

test("slides play until they are stopped, wait while they are used, and stand still where less motion is asked for", async ({ page }) => {
  test.setTimeout(60_000);
  await open(page, "slides");
  const slides = page.getByRole("region", { name: "From the yard" });
  await expect.poll(() => slide(page)).toBe(1);
  await slides.getByRole("button", { name: "Pause" }).click();
  await page.mouse.move(0, 0);
  const stopped = await slide(page);
  await page.waitForTimeout(2_600);
  expect(await slide(page)).toBe(stopped);
  // The arrows cover none of the words.
  const row = await slides.locator(".part-carousel__row").boundingBox();
  for (const name of ["Next", "Previous"]) {
    expect((await slides.getByRole("button", { name }).boundingBox())?.y).toBeGreaterThanOrEqual((row?.y ?? 0) + (row?.height ?? 0));
  }
  await slides.getByRole("button", { name: "Next" }).click();
  await expect.poll(() => slide(page)).toBe((stopped + 1) % 3);
  await expect(slides.getByRole("status")).toHaveText(/ of 3\)$/);
  await slides.getByRole("button", { name: /^Keel/ }).click();
  await expect.poll(() => slide(page)).toBe(0);
  // Round from the first to the last.
  await slides.getByRole("button", { name: "Previous" }).click();
  await expect.poll(() => slide(page)).toBe(2);

  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "slides");
  await page.waitForTimeout(2_600);
  expect(await slide(page)).toBe(0);
  await expect(slides.getByRole("button", { name: "Play" })).toBeVisible();
});

test("slides beside one another are as many as the screen takes, and end with the last in sight", async ({ page }) => {
  await open(page, "slides");
  const all = page.getByRole("region", { name: "Side by side" });
  const seen = () => all.evaluate((element) => {
    const row = element.querySelector(".part-carousel__row")!.getBoundingClientRect();
    return [...element.querySelectorAll(".part-carousel__slide")].filter((slide) => { const box = slide.getBoundingClientRect(); return box.left > row.left - 2 && box.right < row.right + 2; }).map((slide) => slide.textContent);
  });
  for (const [width, number] of [[1280, 3], [900, 2], [390, 1]] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expect.poll(seen).toHaveLength(number);
    await expect(all.locator(".part-carousel__dot:visible")).toHaveCount(5 - number + 1);
  }
  await page.setViewportSize({ width: 1280, height: 900 });
  const next = all.getByRole("button", { name: "Next" });
  await next.click();
  await expect.poll(seen).toEqual(["Larch", "Pine", "Ash"]);
  await next.click();
  await expect.poll(seen).toEqual(["Pine", "Ash", "Elm"]);
  await expect(next).toHaveAttribute("aria-disabled", "true");
});

test("strips: the open one is wide, another opens by keyboard, and on a phone they lie below one another", async ({ page }) => {
  await open(page, "accordion");
  const strips = page.locator(".part-accordion--strips > details");
  const boxes = () => strips.evaluateAll((all) => all.map((one) => one.getBoundingClientRect()).map(({ left, top, width }) => ({ left, top, width })));
  await expect.poll(async () => { const [a, b] = await boxes(); return a!.width > 3 * b!.width && a!.top === b!.top; }).toBe(true);
  await strips.nth(1).locator("summary").focus();
  await page.keyboard.press("Enter");
  await expect(strips.nth(0)).not.toHaveAttribute("open");
  await expect(strips.nth(1).getByText("Made for weather.")).toBeVisible();
  await expect.poll(async () => { const [a, b] = await boxes(); return b!.width > 3 * a!.width; }).toBe(true);
  await page.setViewportSize({ width: 390, height: 900 });
  await expect.poll(async () => { const [a, b] = await boxes(); return a!.left === b!.left && b!.top > a!.top; }).toBe(true);
});

test("a part follows the scrolling where the browser can, and stands still where less motion is asked for", async ({ page }) => {
  await open(page, "scrolled");
  const can = await page.evaluate(() => CSS.supports("animation-timeline: view()"));
  const part = page.getByText("Slower than the page");
  const shift = () => part.evaluate((element) => getComputedStyle(element).translate.split(" ").map(parseFloat).at(-1) || 0);
  const to = async (y: number) => { await page.evaluate((top) => { scrollTo(0, top); }, y); await page.waitForTimeout(100); return shift(); };
  const at = await part.evaluate((element) => element.getBoundingClientRect().top + scrollY);
  const [low, high] = [await to(at - 800), await to(at - 100)];
  if (can) {
    expect(low).toBeLessThan(0);
    expect(high).toBeGreaterThan(0);
    // Half out at the top it can still be read.
    await page.evaluate((top) => { scrollTo(0, top); }, at + 60);
    await expect.poll(() => part.evaluate((element) => Number(getComputedStyle(element).opacity))).toBeGreaterThanOrEqual(0.69);
    await page.emulateMedia({ reducedMotion: "reduce" });
    expect(Math.abs(await to(at - 800))).toBe(0);
  } else {
    expect([low, high].map((value) => value || 0)).toEqual([0, 0]);
  }
});

test("an icon is drawn as it comes into view, and is finished without scripts", async ({ page, browser }) => {
  await open(page, "drawn");
  const icon = page.locator(".draws--seen");
  await expect(icon).toHaveClass(/draws--waits/);
  await icon.scrollIntoViewIfNeeded();
  await expect(icon).toHaveClass(/draws--now/);
  await expect.poll(() => icon.locator("path").evaluate((path) => getComputedStyle(path).strokeDasharray)).toBe("none");
  const still = await withoutScripts(browser, "drawn");
  await expect(still.locator(".draws--seen path")).toHaveCSS("stroke-dasharray", "none");
  await still.context().close();
});

test("news moves past in one line until it is stopped, waits while it is pointed at, and is scrolled without scripts", async ({ page, browser }) => {
  await open(page, "ticker");
  const all = page.getByRole("group", { name: "Latest" });
  const belt = all.locator(".part-listing__belt");
  const left = () => belt.evaluate((element) => element.getBoundingClientRect().left);
  const goes = async () => { const before = await left(); await page.waitForTimeout(400); return (await left()) !== before; };
  await page.mouse.move(0, 0);
  await expect.poll(goes).toBe(true);
  await all.locator(".part-listing__line").hover();
  expect(await goes()).toBe(false);
  await all.getByRole("button", { name: "Pause" }).click();
  await page.mouse.move(0, 0);
  await page.evaluate(() => { (document.activeElement as HTMLElement).blur(); });
  expect(await goes()).toBe(false);
  await expect(all.getByRole("article")).toHaveCount(2);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await all.getByRole("button", { name: "Next entry" }).click();
  await page.mouse.move(0, 0);
  const place = () => all.locator(".part-listing__row").first().getByRole("article").evaluateAll((entries) => entries.map((entry) => Math.round(entry.getBoundingClientRect().left - (entry.closest(".part-listing__line")?.getBoundingClientRect().left ?? 0))));
  expect((await place()).some((from) => Math.abs(from) <= 2) || Math.abs(await left() - (await all.locator(".part-listing__line").evaluate((line) => line.getBoundingClientRect().left))) <= 2).toBe(true);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.reload();
  for (const button of await all.getByRole("button", { includeHidden: true }).all()) {
    await expect(button).toBeHidden();
  }
  expect(await goes()).toBe(false);
  const still = await withoutScripts(browser, "ticker");
  await expect(still.getByRole("group", { name: "Latest" }).getByRole("button")).toBeHidden();
  await expect(still.locator(".part-listing__row")).toHaveCount(1);
  await still.context().close();
});

test("the line of reading fills and the way back to the top comes with the scrolling", async ({ page }) => {
  await open(page, "aids");
  const up = page.getByRole("link", { name: "Back to top" });
  const can = await page.evaluate(() => CSS.supports("animation-timeline: scroll()"));
  const bar = page.locator(".reading-bar");
  if (can) {
    await expect(up).toBeHidden();
    // There, and empty.
    await expect(bar).toHaveCSS("display", "block");
  } else {
    await expect(bar).toBeHidden();
  }
  await page.evaluate(() => { scrollTo(0, document.documentElement.scrollHeight); });
  await expect(up).toBeVisible();
  if (can) {
    await expect.poll(() => bar.evaluate((element) => Math.round(element.getBoundingClientRect().width) === document.documentElement.clientWidth)).toBe(true);
  }
  await up.focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(0);
});

test("a box turns by its button and when something on its back has the focus", async ({ page }) => {
  await open(page, "flip");
  const box = page.locator(".part-flip").first();
  const turned = () => box.locator(".part-flip__sides").evaluate((sides) => getComputedStyle(sides).transform !== "none");
  expect(await turned()).toBe(false);
  await box.getByRole("button", { name: "Turn over" }).press("Enter");
  await expect.poll(turned).toBe(true);
  await expect(box.getByRole("button", { name: "Turn over" })).toHaveAttribute("aria-pressed", "true");
  await box.getByRole("button", { name: "Turn over" }).press("Enter");
  await expect.poll(turned).toBe(false);
  await box.getByRole("link", { name: "Order the skiff" }).focus();
  await expect.poll(turned).toBe(true);

  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "flip");
  const back = box.locator(".part-flip__side--back");
  await expect(back).toHaveCSS("opacity", "0");
  await box.getByRole("button", { name: "Turn over" }).press("Enter");
  await expect(back).toHaveCSS("opacity", "1");
  expect(await turned()).toBe(false);
});

test("a panel at the side keeps the focus, closes with Escape and gives it back", async ({ page, browserName }) => {
  const tab = browserName === "webkit" ? "Alt+Tab" : "Tab";
  await open(page, "side_panel");
  const button = page.getByRole("button", { name: "All boats" });
  await button.press("Enter");
  const panel = page.getByRole("dialog", { name: "Boats" });
  await expect(panel).toBeVisible();
  for (let press = 0; press < 5; press += 1) {
    await page.keyboard.press(tab);
    // The browser's own bar may have its turn; the page behind may not.
    expect(await page.evaluate(() => document.activeElement === document.body || document.activeElement?.closest("dialog") !== null)).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await expect(button).toBeFocused();
  await button.click();
  await panel.getByRole("button", { name: "Close" }).click();
  await expect(panel).toBeHidden();
  await button.click();
  await page.mouse.click(20, 400);
  await expect(panel).toBeHidden();
});

test("a hint is there by pointer and by focus, stays in the window, and goes with Escape", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 700 });
  await open(page, "hint");
  const [first, second] = [page.locator(".part-hint__bubble").first(), page.locator(".part-hint__bubble").last()];
  await page.getByText("Length 7.2 m").hover();
  await expect(first).toBeVisible();
  const box = await first.boundingBox();
  expect(box?.x ?? -1).toBeGreaterThanOrEqual(0);
  expect((box?.x ?? 0) + (box?.width ?? 999)).toBeLessThanOrEqual(360);
  await page.keyboard.press("Escape");
  await expect(first).toBeHidden();
  const link = page.getByRole("link", { name: "Book a sail" });
  await link.focus();
  await expect(second).toBeVisible();
  await expect(link).toHaveAccessibleDescription("Opens in spring.");
});

test("a number below the window counts up as it is seen, and is read as it ends", async ({ page }) => {
  await open(page, "far-counter");
  const number = page.locator(".part-counter__number").first();
  // It says what is true until it counts.
  await expect(number).toHaveText("1,250 boats");
  const width = (await number.boundingBox())?.width;
  await number.scrollIntoViewIfNeeded();
  await page.mouse.wheel(0, 2000);
  await expect(number.locator("[aria-hidden]")).toBeAttached();
  await expect(number.locator("[aria-hidden]")).toHaveCount(0);
  await expect(number).toHaveText("1,250 boats");
  expect((await number.boundingBox())?.width).toBe(width);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "far-counter");
  await expect(number).toHaveText("1,250 boats");
});

test("a number is the true one without scripts, and in a page that draws no frames", async ({ page, browser }) => {
  // As a tab in the background: the part is seen, and nothing moves.
  await page.addInitScript(() => {
    window.requestAnimationFrame = () => 1;
  });
  await open(page, "far-counter");
  const number = page.locator(".part-counter__number").first();
  await number.scrollIntoViewIfNeeded();
  await page.mouse.wheel(0, 2000);
  for (let time = 0; time < 5; time += 1) {
    expect(await number.textContent()).toBe("1,250 boats");
    await page.waitForTimeout(100);
  }
  const plain = await browser.newContext({ javaScriptEnabled: false });
  const still = await plain.newPage();
  await still.goto(page.url());
  await expect(still.locator(".part-counter__number").first()).toHaveText("1,250 boats");
  await plain.close();
});

test("a bar below the window fills as it is seen, to its value", async ({ page }) => {
  await open(page, "far-progress");
  const bar = page.locator(".part-progress__bar").first();
  const share = () => bar.evaluate((element) => Math.round((element.getBoundingClientRect().width / (element.parentElement?.getBoundingClientRect().width ?? 1)) * 1000) / 10);
  expect(await share()).toBe(0);
  await page.mouse.wheel(0, 20_000);
  await expect.poll(share).toBe(62.5);
});

test("a countdown counts, and shows afterwards what was chosen", async ({ page }) => {
  await open(page, "countdown");
  const seconds = page.getByRole("timer").locator(".part-countdown__number").last();
  const now = await seconds.textContent();
  expect(now).toMatch(/^\d\d$/);
  await expect(seconds).not.toHaveText(now ?? "");
  await expect(page.getByText("She is afloat.")).toBeVisible();
  await expect(page.getByRole("link", { name: "Continue" })).toHaveAttribute("href", "/launch");
});

test("words change until they are stopped, in a line that keeps its size", async ({ page }) => {
  test.setTimeout(60_000);
  await open(page, "changing_text");
  const line = page.locator(".part-changing_text").first();
  const word = () => line.locator(".part-changing_text__words > span").evaluateAll((all) => all.findIndex((one) => one.classList.contains("part-changing_text__now")));
  const measure = async () => Object.values((await line.locator(".part-changing_text__line").boundingBox()) ?? {}).map(Math.round);
  const size = await measure();
  await expect.poll(word, { timeout: 10_000 }).toBe(1);
  expect(await measure()).toEqual(size);
  await line.getByRole("button", { name: "Pause" }).click();
  const stopped = await word();
  await page.waitForTimeout(3_500);
  expect(await word()).toBe(stopped);
  await expect(line.getByRole("heading", { name: "Boats for fishing, sailing far, children and you" })).toBeVisible();
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "changing_text");
  await page.waitForTimeout(3_500);
  expect(await word()).toBe(0);
});

test("parts below the window wait and play as they come; those of less motion, and in no script, are just there", async ({ page, browser }) => {
  await open(page, "far-motion");
  const [first, second] = [page.getByText("First"), page.getByText("Second")];
  await expect(first).toHaveCSS("opacity", "0");
  await page.mouse.wheel(0, 20_000);
  await expect(second).toHaveCSS("opacity", "1");
  expect(await second.evaluate((element) => getComputedStyle(element).animationDelay)).toBe("0.45s");
  expect(await first.evaluate((element) => getComputedStyle(element).animationDuration)).toBe("1.2s");

  // Not on a phone, as the design says.
  await page.setViewportSize({ width: 390, height: 700 });
  await open(page, "far-motion");
  await expect(first).toHaveCSS("opacity", "1");
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "far-motion");
  await expect(first).toHaveCSS("opacity", "1");
  const plain = await withoutScripts(browser, "far-motion");
  await expect(plain.getByText("First")).toHaveCSS("opacity", "1");
  await plain.context().close();
});

test("without scripts all of every part can be read and used", async ({ browser }) => {
  const page = await withoutScripts(browser, "tabs");
  for (const text of ["Light and quick.", "Made for weather", "Two masts.", "Along the quay."]) {
    await expect(page.getByText(text)).toBeVisible();
  }
  await expect(page.getByRole("tablist")).toHaveCount(0);
  const go = (name: string) => page.goto(`${site.origin}/${name}`);
  await go("accordion");
  await page.getByText("Do you repair?").click();
  await expect(page.getByText("Wooden boats of any age.")).toBeVisible();
  await go("slides");
  await expect(page.locator(".composition").getByRole("button")).toHaveCount(0);
  await expect(page.getByRole("link", { name: "How" })).toBeAttached();
  await go("flip");
  const [front, back] = [await page.getByText("Turn me over.").boundingBox(), await page.getByRole("link", { name: "Order the skiff" }).boundingBox()];
  expect((back?.y ?? 0) > (front?.y ?? 0) + (front?.height ?? 0)).toBe(true);
  await go("side_panel");
  await page.getByRole("button", { name: "All boats" }).click();
  await expect(page.getByRole("link", { name: "The cutter" })).toBeVisible();
  await page.getByRole("button", { name: "Close" }).click();
  await expect(page.getByRole("link", { name: "The cutter" })).toBeHidden();
  await go("hint");
  await page.getByText("Length 7.2 m").hover();
  await expect(page.getByText("Measured at the waterline")).toBeVisible();
  await go("counter");
  await expect(page.getByText("1,250 boats")).toBeVisible();
  await go("countdown");
  await expect(page.locator(".part-countdown__moment")).toHaveText(/^[A-Z][a-z]+ \d+, \d{4}, \d\d:\d\d UTC$/);
  await expect(page.locator(".part-countdown__moment")).toBeVisible();
  await go("changing_text");
  await expect(page.getByText("fishing, sailing far, children")).toBeVisible();
  await expect(page.locator(".composition").getByRole("button")).toHaveCount(0);
  await page.context().close();
});

test("titles stand on a ring round what is open, apart from one another, and beside one another on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open(page, "ring");
  const tabs = page.getByRole("tab");
  const boxes = async () => Promise.all((await tabs.all()).map(async (tab) => (await tab.boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 }));
  const panel = async () => (await page.getByRole("tabpanel").locator("p").boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
  const apart = (a: { x: number; y: number; width: number; height: number }, b: typeof a) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
  const ring = await boxes();
  expect(ring.every((a, at) => ring.slice(at + 1).every((b) => apart(a, b)))).toBe(true);
  await tabs.nth(3).click();
  await expect(page.getByText("Winter at the yard.")).toBeVisible();
  const text = await panel();
  expect((await boxes()).every((tab) => apart(tab, text))).toBe(true);
  expect(Math.max(...ring.map(({ y }) => y))).toBeGreaterThan(text.y);
  expect(Math.min(...ring.map(({ y }) => y))).toBeLessThan(text.y);
  await page.setViewportSize({ width: 390, height: 800 });
  const row = await boxes();
  expect(new Set(row.map(({ y }) => Math.round(y))).size).toBe(1);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
});

test("a film goes on in a corner while it is out of sight, and goes back when it is put away", async ({ page }) => {
  await open(page, "corner");
  const film = page.locator("video");
  const place = page.locator(".part-video");
  const height = (await place.boundingBox())?.height;
  // The file is no film: what the browser tells when one plays.
  await film.dispatchEvent("play");
  await page.evaluate(() => { scrollTo(0, 3000); });
  const corner = page.getByRole("group", { name: "The launch" });
  await expect(corner).toBeInViewport();
  expect((await corner.boundingBox())?.width).toBeLessThan(360);
  expect((await place.boundingBox())?.height).toBeCloseTo(height ?? 0, 0);
  await page.evaluate(() => { document.querySelector("video")!.pause = function pause() { this.dispatchEvent(new Event("pause")); }; });
  await corner.getByRole("button", { name: "Pause the video and put it back" }).click();
  await expect(film).not.toBeInViewport();
  await page.evaluate(() => { scrollTo(0, 0); });
  await expect(film).toBeInViewport();
});

test("a part leans towards the mouse, and not where less motion is asked for", async ({ page }) => {
  await open(page, "tilts");
  const part = page.locator(".tilts");
  const box = (await part.boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
  const lean = () => part.evaluate((element) => element.style.rotate);
  await page.mouse.move(box.x + 5, box.y + 5);
  await expect.poll(async () => { await page.mouse.move(box.x + 6, box.y + 6); await page.mouse.move(box.x + 5, box.y + 5); return lean(); }).toContain("deg");
  await page.mouse.move(box.x + 5, box.y + box.height + 300);
  await expect.poll(lean).toBe("");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.mouse.move(box.x + 5, box.y + 5);
  await page.mouse.move(box.x + 8, box.y + 8);
  expect(await lean()).toBe("");
});

test("dots lead to the boxes of a page, and scrolling rests at their beginnings", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 700 });
  await open(page, "stops");
  const dots = page.getByRole("navigation", { name: "On this page" });
  await expect(dots.getByRole("link")).toHaveCount(3);
  await dots.getByRole("link", { name: "Boats" }).click();
  await expect(dots.getByRole("link", { name: "Boats" })).toHaveAttribute("aria-current", "true");
  await dots.getByRole("link", { name: "Visit" }).click();
  await expect(page.getByRole("heading", { name: "Visit" })).toBeInViewport();
  await expect(dots.getByRole("link", { name: "Visit" })).toHaveAttribute("aria-current", "true");
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).scrollSnapType)).toMatch(/^y( proximity)?$/);
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).scrollSnapType)).toBe("none");
  await expect(page.locator(".to-top")).toHaveCount(0);
});

test("a page without a design has the site's button back to the top", async ({ page }) => {
  await open(page, "bare");
  await page.evaluate(() => { scrollTo(0, 5000); });
  const button = page.getByRole("link", { name: "Back to top" });
  await expect(button).toBeVisible();
  await button.click();
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(0);
});
