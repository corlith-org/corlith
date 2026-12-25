/**
 * The public parts of designed pages, in the site's real build under its production policy
 * (docs/design/page-designer.md, sections 5 and 7). Needs no running site.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import type { Page as PageObject } from "@inertiajs/core";
import type { Browser, Page } from "@playwright/test";
import type { ShownDesignedPart } from "../src/types/design";
import { TABLE } from "../src/design/compile/compile";
import { EVERY_KIND, PARTS_CONTEXT, PICTURE, TALL } from "../src/test/parts";
import { oneLayer } from "./design-proofs/layers";
import { png } from "./design-proofs/png";
import { item, screensSheet, type ServedTheme } from "./design-proofs/pages";
import { built, rendered, REPOSITORY, serve, type Site } from "./design-proofs/server";
import { expect, test } from "./support";

const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;
const catalogue = readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.public.json"), "utf8");
const KINDS = Object.keys(EVERY_KIND);

/** Corlith's own look, which follows the visitor's light or dark: a page without a theme. */
const OWN_LOOK = { id: null, version: null, preview: false, stylesheets: [], tokens: null, classes: [], zones: ["header", "navigation", "footer"], arrangements: { home: "single", item: "single", term: "single", error: "single", account: "single" }, logo: null };

const PLAIN: ShownDesignedPart[] = [{ part: "paragraph", runs: [{ text: "Nothing designed." }] }];

const PLAIN_PICTURE: ShownDesignedPart[] = [{ part: "media", node: { kind: "image", file: PICTURE, alt: "The harbour", rendition: "small" } }];

const SECOND: ShownDesignedPart[] = [{ part: "media", node: { kind: "image", file: PICTURE, alt: "The harbour, or its mast" }, small: { node: { kind: "image", file: TALL, alt: "" }, max: 767 }, look: { loads: "first" } }];

/** Pictures in less height than they have, plain and as a link, each with words below. */
const LOW: ShownDesignedPart[] = [
  { part: "media", node: { kind: "image", file: TALL, alt: "The mast" }, caption: [{ text: "Its mast" }], look: { class: "d-low" } },
  { part: "paragraph", runs: [{ text: "After the first." }] },
  { part: "media", node: { kind: "image", file: TALL, alt: "The mast again" }, link: { href: "/mast" }, caption: [{ text: "Its mast" }], look: { class: "d-low" } },
  { part: "paragraph", runs: [{ text: "After the second." }] },
];

/** A picture of sky above water, `width` by `height`. */
/** The kinds' files with addresses this server answers as pictures. */
function context() {
  const text = JSON.stringify(PARTS_CONTEXT.media).replace(/\/files\/(renditions\/\w+\/)?([0-9a-f-]+)(\?sig=abc)?"/g, (_, rendition: string | undefined, id: string) => `/files/${rendition ?? ""}${id}.png"`);
  return { markup: {}, urls: {}, media: JSON.parse(text) as typeof PARTS_CONTEXT.media };
}

let site: Site;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  const pages: Record<string, PageObject> = {};
  for (const [look, props] of [["harbour", {}], ["own", { theme: OWN_LOOK }]] as const) {
    for (const [kind, parts] of Object.entries({ ...EVERY_KIND, plain: PLAIN, "plain-picture": PLAIN_PICTURE, "second-picture": SECOND, "low-picture": LOW })) {
      pages[`/${look}/${kind}`] = { ...item(`Kind ${kind}`, parts, theme, { ...context(), ...props }), url: `/${look}/${kind}` };
    }
    pages[`/${look}/wide`] = { ...item("Wide", LOW, theme, { ...context(), ...props, page_styles: { sheets: [], frame: "full_width", hide_title: true } }), url: `/${look}/wide` };
  }
  const { bodies } = await rendered(Object.fromEntries(Object.entries(pages).map(([path, sent]) => [path, { ...sent, catalogue: JSON.parse(catalogue) as object }])));
  const client = await built("src/main.tsx");
  const files = new Map<string, string | Buffer>(client.files);
  const sheets = oneLayer({ app: String(client.files.get(client.style)), tokens: theme.tokens, theme: theme.stylesheet });
  // Under its own name: a chunk that needs the site's stylesheet finds it linked.
  files.set(client.style, sheets.app);
  files.set("/theme-tokens/tokens.css", sheets.tokens);
  files.set("/theme-assets/theme.css", sheets.theme);
  files.set("/design-styles/site.css", screensSheet(TABLE.devices));
  files.set("/interface/en/public.json", catalogue);
  for (const [id, width, height] of [[PICTURE, 1200, 800], [TALL, 800, 1200]] as const) {
    files.set(`/files/${id}.png`, png(width, height));
    files.set(`/files/renditions/small/${id}.png`, png(width / 4, height / 4));
    files.set(`/files/renditions/medium/${id}.png`, png(width / 2, height / 2));
    files.set(`/files/renditions/square/${id}.png`, png(200, 200));
  }
  for (const path of Object.keys(pages)) {
    const themed = path.startsWith("/harbour/") ? '<link rel="stylesheet" href="/theme-tokens/tokens.css"><link rel="stylesheet" href="/theme-assets/theme.css">' : "";
    files.set(
      path,
      `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Parts</title>` +
        `<link rel="preload" href="/interface/en/public.json" as="fetch" crossorigin="anonymous" data-messages="">` +
        `<link rel="stylesheet" href="${client.style}">${themed}<link rel="stylesheet" href="/design-styles/site.css"><script type="module" src="${client.script}"></script></head>` +
        `<body>${bodies.get(path) ?? ""}</body></html>`,
    );
  }
  site = await serve(files);
});

test.afterAll(async () => {
  await site.close();
});

const PARTS = ".composition";

/** Open a page and wait until its scripts have taken it over. */
async function open(page: Page, kind: string, look = "harbour"): Promise<string[]> {
  const problems: string[] = [];
  page.on("console", (message) => {
    // The film and the sound are not really there.
    if (message.type() === "error" && !/Failed to load resource|404/.test(message.text())) {
      problems.push(message.text());
    }
  });
  page.on("pageerror", (error) => problems.push(error.message));
  await page.goto(`${site.origin}/${look}/${kind}`);
  await expect
    .poll(() => page.locator(PARTS).evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber"))))
    .toBe(true);
  await page.waitForLoadState("networkidle");
  return problems;
}

async function withoutScripts(browser: Browser): Promise<Page> {
  return (await browser.newContext({ javaScriptEnabled: false, viewport: { width: 1280, height: 900 } })).newPage();
}

/** The page's own date written as this browser writes it: WebKit does otherwise than the render service, and React then draws the whole page again (docs/ROADMAP.md, open items). */
async function withItsOwnDate(page: Page, kind: string) {
  const date = await page.evaluate(() => new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" }).format(new Date("2026-12-01T09:00:00Z")));
  await page.route(`**/harbour/${kind}`, async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, body: (await answer.text()).replace(/(<time[^>]*>)[^<]* UTC/, `$1${date} UTC`) });
  });
}

for (const kind of [...KINDS, "plain-picture"]) {
  test(`${kind}: the browser takes over what the server drew, and nothing in it changes`, async ({ page }) => {
    await withItsOwnDate(page, kind);
    // Before any script: the server's own nodes, marked.
    await page.addInitScript(() => {
      new MutationObserver((_, observer) => {
        const parts = document.querySelector(".composition");
        if (parts !== null && document.readyState !== "loading") {
          Object.assign(window, { before: parts });
          observer.disconnect();
        }
      }).observe(document, { childList: true, subtree: true });
      document.addEventListener("readystatechange", () => {
        (window as unknown as { before?: Element }).before ??= document.querySelector(".composition") ?? undefined;
      });
    });
    expect(await open(page, kind)).toEqual([]);
    expect(await page.evaluate(() => (window as unknown as { before?: Element }).before === document.querySelector(".composition"))).toBe(true);
  });

  test(`${kind}: no accessibility violations, in the bundled theme and in light and dark`, async ({ page }) => {
    for (const [look, colorScheme] of [["harbour", "light"], ["harbour", "dark"], ["own", "light"], ["own", "dark"]] as const) {
      await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
      await open(page, kind, look);
      const { violations } = await new AxeBuilder({ page }).include(PARTS).analyze();
      expect(violations.map(({ id, nodes }) => `${look} ${colorScheme}: ${id}: ${nodes.map((node) => node.html).join(" ")}`)).toEqual([]);
    }
  });

  test(`${kind}: fits a phone, without sideways scrolling`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await open(page, kind);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
  });
}

test("a page without a design fetches nothing for designed ones", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (request) => asked.push(new URL(request.url()).pathname));
  await open(page, "plain");
  expect(asked.filter((path) => /parts-basic|\/(basic|media|icons|Viewer)-/.test(path))).toEqual([]);
  await open(page, "box");
  // The stylesheet is linked twice (`keepSheets`), and kept by the browser where it may be: once here, or twice.
  expect(new Set(asked.filter((path) => /parts-basic|\/basic-/.test(path))).size).toBe(2);
  expect(asked.filter((path) => /\/(media|icons|Viewer)-/.test(path))).toEqual([]);
});

test("a page without a design offers its pictures in several sizes, and fetches only what writes them", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (request) => asked.push(new URL(request.url()).pathname));
  await open(page, "plain-picture");
  expect(asked.filter((path) => /\/Picture-/.test(path))).toHaveLength(1);
  expect(asked.filter((path) => /parts-basic|\/(basic|media|icons|Viewer)-/.test(path))).toEqual([]);
  await expect(page.getByRole("img", { name: "The harbour" })).toHaveAttribute("srcset", /small.* 300w, .*medium.* 600w/);
});

test("without scripts every part is there, styled, and leads somewhere", async ({ browser }) => {
  const page = await withoutScripts(browser);
  const go = (kind: string) => page.goto(`${site.origin}/harbour/${kind}`);
  await go("button");
  const button = page.getByRole("link", { name: "Plain" });
  await expect(button).toHaveCSS("background-color", "rgb(14, 90, 99)");
  await expect(button).toHaveCSS("color", "rgb(255, 255, 255)");
  await expect(page.locator(".part-button svg path")).toHaveCount(2);
  await go("gallery");
  await expect(page.getByRole("link", { name: "Show larger: The harbour" })).toHaveAttribute("href", /^\/files\//);
  await expect(page.getByRole("img", { name: "Another mast" })).toBeHidden();
  await page.getByText("Show more").click();
  await expect(page.getByRole("img", { name: "Another mast" })).toBeVisible();
  await go("compare");
  const [before, after] = [await page.getByRole("img", { name: "The hull before" }).boundingBox(), await page.getByRole("img", { name: "The hull after" }).boundingBox()];
  expect((before?.x ?? 0) + (before?.width ?? 0)).toBeLessThanOrEqual(after?.x ?? 0);
  await go("video");
  await expect(page.locator("video").first()).toHaveAttribute("controls", "");
  await expect(page.locator("video[autoplay]")).toHaveCount(0);
  await expect(page.getByRole("link", { name: /Our story/ })).toHaveAttribute("href", "https://www.youtube.com/watch?v=abc_123");
  await go("notice");
  await expect(page.getByText("Strong wind on Sunday.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Dismiss message" })).toHaveCount(0);
  await go("map");
  await expect(page.getByRole("link", { name: /Open the map/ }).first()).toHaveAttribute("href", "https://www.openstreetmap.org/?mlat=54.321&mlon=-10.135#map=14/54.321/-10.135");
  await page.context().close();
});

test("pictures open large by keyboard, and focus comes back", async ({ page }) => {
  await open(page, "gallery");
  const first = page.getByRole("link", { name: "Show larger: The harbour" });
  await first.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "The harbour" });
  await expect(dialog.getByRole("img")).toBeVisible();
  await expect(dialog.getByText("1 of 4")).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("dialog", { name: "A mast" })).toBeVisible();
  await page.getByRole("button", { name: "Previous" }).click();
  await page.keyboard.press("ArrowLeft");
  await expect(page.getByRole("dialog", { name: "Another mast" })).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).include("dialog").analyze();
  expect(violations.map(({ id }) => id)).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(first).toBeFocused();
});

test("the comparison is moved with the arrow keys", async ({ page }) => {
  await open(page, "compare");
  const slider = page.getByRole("slider", { name: "Share of “Before” shown" });
  await expect(slider).toHaveValue("30");
  await slider.focus();
  await page.keyboard.press("ArrowRight");
  await expect(slider).toHaveValue("31");
  expect(await page.locator(".part-compare").evaluate((element) => getComputedStyle(element).getPropertyValue("--at"))).toBe("31%");
});

test("a box that is a link is one link, and those inside it still work", async ({ page }) => {
  await open(page, "box");
  const over = (locator: string) =>
    page.locator(locator).evaluate((element) => {
      element.scrollIntoView({ block: "center" });
      const box = element.getBoundingClientRect();
      return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.closest("a")?.getAttribute("href");
    });
  expect(await over(".part-box--link h2")).toBe("/skiff");
  expect(await over('.part-box--link a[href="/drawings"]')).toBe("/drawings");
  await expect(page.getByRole("link", { name: "The skiff" })).toHaveCount(1);
});

test("the parts keep their look when React draws the whole page again", async ({ page }) => {
  await page.route("**/harbour/button", async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, body: (await answer.text()).replace(/(<time[^>]*>)[^<]* UTC/, "$1another day") });
  });
  expect((await open(page, "button")).join()).toContain("#418");
  await expect(page.getByRole("link", { name: "Plain" })).toHaveCSS("background-color", "rgb(14, 90, 99)");
});

test("numbers stand by their lines and are not taken with the code; the button needs scripts", async ({ page, browser }) => {
  await open(page, "code");
  const block = page.locator(".part-code").first();
  const heights = await block.evaluate((element) => [".part-code__numbers", "code"].map((name) => (element.querySelector(name) as HTMLElement).getBoundingClientRect().height));
  expect(heights[0]).toBeGreaterThan(60);
  expect(Math.abs((heights[0] ?? 0) - (heights[1] ?? 1))).toBeLessThan(2);
  await block.getByRole("button", { name: "Copy" }).click();
  await expect(block.getByRole("status")).toHaveText(/^(Copied|Marked)/);
  const taken = await block.evaluate((element) => {
    element.ownerDocument.getSelection()?.selectAllChildren(element.querySelector("pre") as HTMLElement);
    return element.ownerDocument.getSelection()?.toString();
  });
  expect(taken?.trim()).toBe("[boat]\nlength = 7.2\n\nbeam = 2.4");
  // Code wider than the page is scrolled in its own frame, by keys too.
  const wide = page.locator(".part-code__text").last();
  expect(await wide.evaluate((element) => element.scrollWidth > element.clientWidth && element.tabIndex === 0)).toBe(true);
  const plain = await withoutScripts(browser);
  await plain.goto(`${site.origin}/harbour/code`);
  await expect(plain.locator(".part-code").first()).toBeVisible();
  await expect(plain.getByRole("button", { name: "Copy" })).toHaveCount(0);
  await plain.context().close();
});

test("pictures behind a part take turns until they are stopped, and stand still where less motion is asked for", async ({ page }) => {
  test.setTimeout(60_000);
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await open(page, "slideshow");
  const box = page.locator(".part-box");
  const now = () => box.locator(".part-slides__one").evaluateAll((all) => all.findIndex((one) => one.classList.contains("part-slides__one--now")));
  await expect.poll(now).toBe(1);
  await box.getByRole("button", { name: "Pause" }).click();
  const stopped = await now();
  await page.waitForTimeout(2_500);
  expect(await now()).toBe(stopped);
  // It lies in the part's corner and what is in the part does not move for it.
  const [button, around] = [await box.getByRole("button", { name: "Play" }).boundingBox(), await box.boundingBox()];
  expect(Math.round((around?.x ?? 0) + (around?.width ?? 0) - (button?.x ?? 0) - (button?.width ?? 0))).toBe(8);

  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "slideshow");
  await page.waitForTimeout(2_500);
  expect(await now()).toBe(0);
  await expect(box.locator("img")).toHaveCount(1);
  await box.getByRole("button", { name: "Play" }).press("Enter");
  await expect.poll(now).toBe(1);
  expect(await box.locator(".part-slides__one--now").evaluate((one) => getComputedStyle(one).animationName)).toBe("none");
});

for (const [how, drawnAgain] of [["as the server drew it", false], ["drawn by React", true]] as const) test(`a small screen gets its own picture, in its own proportions, and does not fetch the other: ${how}`, async ({ browser }) => {
  for (const [width, wanted, proportions] of [[600, TALL, 2 / 3], [1280, PICTURE, 1.5]] as const) {
    const context = await browser.newContext({ viewport: { width, height: 800 } });
    const page = await context.newPage();
    const asked: string[] = [];
    page.on("request", (request) => asked.push(request.url()));
    if (drawnAgain) {
      // Something else than React would write: it throws the server's page away and makes its own.
      await page.route("**/harbour/second-picture", async (route) => {
        const answer = await route.fetch();
        await route.fulfill({ response: answer, body: (await answer.text()).replace(/(<time[^>]*>)[^<]*/, "$1some day") });
      });
    } else {
      await withItsOwnDate(page, "second-picture");
    }
    const problems = await open(page, "second-picture");
    expect(problems.length > 0).toBe(drawnAgain);
    const image = page.getByRole("img", { name: "The harbour, or its mast" });
    await expect.poll(() => image.evaluate((element: HTMLImageElement) => element.complete && element.currentSrc)).toContain(wanted);
    const box = await image.boundingBox();
    expect((box?.width ?? 0) / (box?.height ?? 1)).toBeCloseTo(proportions, 1);
    expect(asked.filter((url) => url.includes(wanted === TALL ? PICTURE : TALL))).toEqual([]);
    await context.close();
  }
});

test("a notice closes", async ({ page }) => {
  await open(page, "notice");
  await page.getByRole("button", { name: "Dismiss message" }).click();
  await expect(page.getByText("Strong wind on Sunday.")).toHaveCount(0);
});

test("a design's sheet wins over the parts' own look, and the focus ring over both", async ({ page, browserName }) => {
  // Safari goes to links with Option and Tab, unless its owner chose otherwise.
  const tab = browserName === "webkit" ? "Alt+Tab" : "Tab";
  site.files.set("/design-styles/r1/0.css", ".d-test{background:#123456;border-radius:0;display:block}");
  const html = String(site.files.get("/harbour/button")).replace("</head>", '<link rel="stylesheet" href="/design-styles/r1/0.css"></head>').replace('class="part-button"', 'class="part-button d-test"');
  site.files.set("/designed", html);
  const context = await withoutScripts(page.context().browser() ?? (() => { throw new Error("no browser"); })());
  await context.goto(`${site.origin}/designed`);
  const button = context.locator(".d-test");
  await expect(button).toHaveCSS("background-color", "rgb(18, 52, 86)");
  await expect(button).toHaveCSS("display", "block");
  await button.focus();
  await context.keyboard.press(`Shift+${tab}`);
  await context.keyboard.press(tab);
  await expect(button).toHaveCSS("outline-style", "solid");
  await context.context().close();
});

test("a picture with a largest height is cut, and covers neither its caption nor what comes after", async ({ page }) => {
  site.files.set("/design-styles/r1/2.css", ".d-low{max-height:120px}");
  site.files.set("/low", String(site.files.get("/harbour/low-picture")).replace("</head>", '<link rel="stylesheet" href="/design-styles/r1/2.css"></head>'));
  await page.goto(`${site.origin}/low`);
  await expect(page.locator(".d-low")).toHaveCount(2);
  for (const figure of await page.locator(".d-low").all()) {
    const { whole, picture, caption } = await figure.evaluate((element) => {
      const bottom = (selector: string) => element.querySelector(selector)?.getBoundingClientRect() ?? new DOMRect();
      return { whole: element.getBoundingClientRect().height, picture: bottom("img").bottom, caption: bottom("figcaption").top };
    });
    expect(whole).toBe(120);
    expect(picture).toBeLessThanOrEqual(caption);
  }
});

test("a page over the whole width begins at the header and ends at the footer", async ({ page }) => {
  await page.goto(`${site.origin}/own/wide`);
  // Its field says "Body" above and a note below in these pages: neither is the frame's.
  const { above, below } = await page.evaluate(() => {
    const at = (selector: string) => document.querySelector(selector)?.getBoundingClientRect() ?? new DOMRect();
    return { above: at(".rendered-field").top - at(".site-header").bottom, below: at(".site-footer").top - at(".rendered-field").bottom };
  });
  expect({ above, below }).toEqual({ above: 0, below: 0 });
});

test("a first letter stands beside the first lines, large", async ({ page }) => {
  site.files.set("/design-styles/r1/1.css", ".d-letter::first-letter{float:inline-start;font-size:3em;line-height:.9}");
  site.files.set("/letter", String(site.files.get("/harbour/words")).replace("</head>", '<link rel="stylesheet" href="/design-styles/r1/1.css"></head>'));
  await page.goto(`${site.origin}/letter`);
  // WebKit writes the page's date otherwise, and React then draws the page anew: what is measured before is gone.
  await expect.poll(() => page.locator(PARTS).evaluate((element) => Object.keys(element).some((key) => key.startsWith("__reactFiber")))).toBe(true);
  await page.waitForLoadState("networkidle");
  const letter = page.locator(".d-letter");
  // WebKit says nothing of the letter's own place: what comes after it shows where it is.
  const { across, down, size } = await letter.evaluate((element) => {
    const range = element.ownerDocument.createRange();
    range.setStart(element.firstChild as Text, 1);
    range.setEnd(element.firstChild as Text, 2);
    const [next, around] = [range.getBoundingClientRect(), element.getBoundingClientRect()];
    return { across: next.left - around.left, down: next.top - around.top, size: Number.parseFloat(getComputedStyle(element).fontSize) };
  });
  expect(across).toBeGreaterThan(size * 1.4);
  // Beside its upper end, not on its line at the foot.
  expect(down).toBeLessThan(size);
});

test("the browser takes a picture that fits, and nothing moves when it arrives", async ({ browser }) => {
  for (const [width, wanted] of [[320, "medium"], [1280, "/files/0190"]] as const) {
    const context = await browser.newContext({ viewport: { width, height: 800 }, deviceScaleFactor: 1 });
    const page = await context.newPage();
    await open(page, "picture");
    const image = page.getByRole("img", { name: "The harbour at dawn" });
    expect(await image.evaluate((element: HTMLImageElement) => element.currentSrc)).toContain(wanted);
    const box = await image.boundingBox();
    expect((box?.width ?? 0) / (box?.height ?? 1)).toBeCloseTo(1.5, 1);
    await context.close();
  }
});
