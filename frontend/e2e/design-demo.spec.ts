/**
 * The demo of the Page Designer that needs no account (`src/design/demo`): it opens in the editor,
 * keeps the visitor's work in their browser and sends nothing anywhere. It brings its own server
 * (`design-demo/site.ts`), which builds the demo, so it needs no running site.
 */
import AxeBuilder from "@axe-core/playwright";
import { test as unguarded, type FrameLocator, type Locator, type Page } from "@playwright/test";
import { demoSite, type DemoSite } from "./design-demo/site";
import { expect, test } from "./support";

const KEPT = "corlith.page-designer.demo";
const HEADING = "Friday night, under the lights";
const START_URL = "https://try.sites.corlith.org/";

let site: DemoSite;
test.beforeAll(async () => {
  test.setTimeout(180_000);
  site = await demoSite();
});
test.afterAll(async () => {
  await site.close();
});

/** Load the demo, or load it anew, and wait until its canvas is there with its looks. */
async function ready(page: Page): Promise<FrameLocator> {
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return canvas;
}
async function open(page: Page, width = 1280, height = 800): Promise<FrameLocator> {
  await page.setViewportSize({ width, height });
  await page.goto(site.address);
  return ready(page);
}
async function reload(page: Page): Promise<FrameLocator> {
  await page.reload();
  return ready(page);
}

const heading = (canvas: FrameLocator) => canvas.locator("h1");
/** The parts of the page, in their order. */
const order = (canvas: FrameLocator) => canvas.locator("[data-part]").evaluateAll((all) => all.map((one) => one.getAttribute("data-part")).join(" "));
const offer = (page: Page, name: string) => page.getByRole("list", { name: "Parts to add" }).getByRole("button", { name, exact: true });
const settings = (page: Page) => page.getByRole("region", { name: "Settings of the selected part" });
const startAgain = (page: Page) => page.getByRole("button", { name: "Start again", exact: true });
const startOwn = (page: Page) => page.getByRole("link", { name: "Start your own site" });
const onCanvas = (page: Page) => page.evaluate(() => document.querySelector("iframe")?.contentDocument?.activeElement?.classList.contains("canvas-focus") === true && document.activeElement?.tagName === "IFRAME");
const focused = (target: Locator) => target.evaluate((node) => node === node.ownerDocument.activeElement);

/** Write `words` in the place of what the heading says. */
async function writeOver(page: Page, canvas: FrameLocator, words: string): Promise<void> {
  await heading(canvas).dblclick();
  await expect(canvas.getByRole("textbox", { name: "Text of Heading" })).toBeFocused();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type(words);
  await page.keyboard.press("Escape");
  await expect(heading(canvas)).toHaveText(words);
}

test("opens signed out, straight in the editor, with no way to publish", async ({ page }) => {
  const canvas = await open(page);
  await expect(heading(canvas)).toHaveText(HEADING);
  await expect(page.getByText("Go on, change it.")).toBeVisible();
  await expect(startOwn(page)).toHaveAttribute("href", START_URL);
  await expect(startAgain(page)).toBeVisible();
  for (const name of ["Publish", "Preview", "History", "More ways to save"]) {
    await expect(page.getByRole("button", { name, exact: true })).toHaveCount(0);
  }
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("opening logs no errors", async ({ page }) => {
  const errors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") {
      errors.push(message.text());
    }
  });
  page.on("pageerror", (error) => errors.push(error.message));
  await open(page);
  await page.waitForLoadState("networkidle");
  expect(errors).toEqual([]);
});

test("changes are kept over a reload, and Start again brings the first page back", async ({ page }) => {
  test.setTimeout(90_000);
  const dialogs: string[] = [];
  page.on("dialog", (dialog) => {
    dialogs.push(dialog.type());
    void dialog.accept();
  });
  let canvas = await open(page);
  const first = await order(canvas);
  await writeOver(page, canvas, "Saturday market");

  // A part from the list, moved down and up again by keys, and another removed.
  await offer(page, "Paragraph").click();
  await expect.poll(async () => (await order(canvas)).split(" ").length).toBe(first.split(" ").length + 1);
  expect(await onCanvas(page)).toBe(true);
  const added = await order(canvas);
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(() => order(canvas)).not.toBe(added);
  const moved = await order(canvas);
  await canvas.getByText("Hot food, live music").click();
  await page.keyboard.press("Delete");
  await expect(canvas.getByText("Hot food, live music")).toHaveCount(0);
  expect((await order(canvas)).split(" ").length).toBe(moved.split(" ").length - 1);

  // A colour, and that taken back.
  await heading(canvas).click();
  await settings(page).getByRole("tab", { name: "Style" }).click();
  const colour = settings(page).locator('[data-property="text_colour"]');
  if (!(await colour.isVisible())) {
    await settings(page).locator(".design-fold h3").getByRole("button", { name: /^Text/ }).first().click();
  }
  const paint = () => heading(canvas).evaluate((node) => getComputedStyle(node).color);
  const white = await paint();
  await colour.getByRole("button", { name: /^Text colour:/ }).click();
  await colour.getByRole("button", { name: "Accent", exact: true }).click();
  await expect.poll(paint).not.toBe(white);
  await page.getByRole("button", { name: /^Undo/ }).click();
  await expect.poll(paint).toBe(white);

  const made = await order(canvas);
  await expect(page.getByText("Kept in this browser")).toBeVisible();
  canvas = await reload(page);
  await expect(heading(canvas)).toHaveText("Saturday market");
  expect(await order(canvas)).toBe(made);
  await expect(canvas.getByText("Hot food, live music")).toHaveCount(0);

  // A change, and the page is loaded anew in the same moment: before it was due to be kept.
  await writeOver(page, canvas, "Sunday market");
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key) ?? "", KEPT)).toContain("Sunday market");
  const stillOld = await page.evaluate((key) => {
    document.querySelector<HTMLButtonElement>('button[aria-label^="Undo"]')?.click();
    const kept = localStorage.getItem(key) ?? "";
    setTimeout(() => { window.location.reload(); }, 0);
    return kept.includes("Sunday market");
  }, KEPT);
  expect(stillOld, "the change was not kept yet when the reload began").toBe(true);
  await page.waitForEvent("load");
  canvas = await ready(page);
  await expect(heading(canvas)).toHaveText("Saturday market");

  // The same while the words are still being written.
  await heading(canvas).dblclick();
  await expect(canvas.getByRole("textbox", { name: "Text of Heading" })).toBeFocused();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("Monday market");
  canvas = await reload(page);
  await expect(heading(canvas)).toHaveText("Monday market");
  expect(dialogs).toEqual([]);

  await startAgain(page).click();
  const asked = page.getByRole("dialog", { name: "Start again?" });
  await expect(asked).toContainText("What you changed is gone for good.");
  await Promise.all([page.waitForEvent("load"), asked.getByRole("button", { name: "Start again" }).click()]);
  canvas = await ready(page);
  await expect(heading(canvas)).toHaveText(HEADING);
  expect(await order(canvas)).toBe(first);
  canvas = await reload(page);
  await expect(heading(canvas)).toHaveText(HEADING);
  expect(await order(canvas)).toBe(first);
  expect(dialogs).toEqual([]);
});

test("the screen buttons change the width of the canvas", async ({ page }) => {
  const canvas = await open(page);
  const width = () => canvas.locator("html").evaluate(() => window.innerWidth);
  const press = async (name: string) => {
    const button = page.getByRole("group", { name: "Screen size" }).getByRole("button", { name, exact: true });
    await button.click();
    await expect(button).toHaveAttribute("aria-pressed", "true");
  };
  await press("Wide screen");
  const wide = await width();
  await press("Phone");
  await expect.poll(width).toBeLessThan(500);
  const phone = await width();
  await press("Tablet");
  await expect.poll(width).toBeGreaterThan(phone);
  const tablet = await width();
  expect(wide).toBeGreaterThan(tablet);
  await press("Wide screen");
  await expect.poll(width).toBe(wide);
});

/** Every request the page and its frames make from now on, with the headers that went out. */
function watch(page: Page) {
  const seen: Promise<{ method: string; url: string; type: string; cookie: string | undefined }>[] = [];
  page.on("request", (request) => {
    if (request.url().startsWith("http")) {
      seen.push(request.allHeaders().then((headers) => ({ method: request.method(), url: request.url(), type: request.resourceType(), cookie: headers["cookie"] })));
    }
  });
  return () => Promise.all(seen);
}

test("nothing leaves: all that is asked for is the demo's own files, and no script's request has a cookie", async ({ page, context }, info) => {
  test.setTimeout(90_000);
  await context.addCookies([{ name: "session", value: "signed-in-elsewhere", url: site.origin }]);
  const canvas = await open(page);
  await page.waitForLoadState("networkidle");
  const from = site.requests.length;
  const sent = watch(page);

  // A ready-made section with its pictures.
  const pictures = await canvas.locator("img").count();
  const kind = (name: string) => page.getByRole("region", { name: "Parts and structure" }).getByRole("group").getByRole("button", { name, exact: true });
  await kind("Sections").click();
  await page.getByRole("button", { name: "Picture and words" }).click();
  await expect.poll(() => canvas.locator("img").count()).toBeGreaterThan(pictures);
  await expect.poll(() => canvas.locator("img").evaluateAll((all) => (all as HTMLImageElement[]).every((image) => { image.loading = "eager"; return image.complete && image.naturalWidth > 0; }))).toBe(true);
  await expect(page.getByText("Its pictures could not be brought in")).toHaveCount(0);

  // The picture dialog: the drawings, and no file of the visitor's.
  await kind("Parts").click();
  await offer(page, "Picture").click();
  const dialog = page.getByRole("dialog", { name: "Add a picture" });
  await expect(dialog).toContainText("Your own pictures come with your own site.");
  await expect(page.locator('input[type="file"]')).toHaveCount(0);
  await dialog.getByRole("button", { name: /library/i }).click();
  const library = page.getByRole("dialog").last();
  await expect.poll(() => library.locator("img").count()).toBeGreaterThan(3);
  await expect(page.locator('input[type="file"]')).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);

  // The finder, a preference, and the key that saves.
  await page.getByRole("button", { name: "Find anything" }).click();
  await page.keyboard.type("market");
  await expect(page.getByRole("dialog").getByRole("status")).not.toHaveText("");
  // The search of other content waits a moment after the last letter.
  await page.waitForTimeout(800);
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+k");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Preferences" }).click();
  await page.getByRole("radio", { name: "Dark" }).check();
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+s");
  await page.waitForTimeout(800);

  // The ways a script has.
  const tried = await page.evaluate(async () => {
    const status = (await fetch("/admin/people")).status;
    let xhr = "made";
    try {
      new XMLHttpRequest();
    } catch {
      xhr = "threw";
    }
    return { status, xhr };
  });
  expect(tried).toEqual({ status: 403, xhr: "threw" });
  await page.waitForLoadState("networkidle");

  const requests = await sent();
  const withCookie = requests.filter((request) => request.cookie !== undefined);
  info.annotations.push({ type: "cookie", description: withCookie.map(({ type, url }) => `${type} ${url}`).join(", ") });
  for (const { method, url } of requests) {
    expect(method, url).toBe("GET");
    expect(url.startsWith(site.address), url).toBe(true);
  }
  for (const { method, path } of site.requests.slice(from)) {
    expect(method, path).toBe("GET");
    expect(path.startsWith(new URL(site.address).pathname), path).toBe(true);
  }
  // What the browser fetches for an image, a sheet or a script of the page has the origin's cookies; what a script fetches has none.
  expect(withCookie.filter(({ type }) => type === "fetch" || type === "xhr")).toEqual([]);
});

// Without the guard of `support.ts`: the policy is meant to be broken here.
unguarded("nothing leaves through a blank frame or a picture either: the policy refuses it", async ({ page, context }) => {
  await context.addCookies([{ name: "session", value: "signed-in-elsewhere", url: site.origin }]);
  await open(page);
  await page.waitForLoadState("networkidle");
  const from = site.requests.length;
  const told = await page.evaluate(async () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const inner = frame.contentWindow as Window & typeof globalThis;
    const address = new URL("/admin/people", window.location.href).href;
    const outcome = async (run: () => Promise<unknown>) => run().then((value) => `went: ${String(value)}`, (error: unknown) => `refused: ${String(error)}`);
    const result = {
      fetch: await outcome(async () => (await inner.fetch(address)).status),
      xhr: await outcome(() => new Promise((done, failed) => {
        const request = new inner.XMLHttpRequest();
        request.onload = () => { done(request.status); };
        request.onerror = () => { failed(new Error("network error")); };
        request.open("GET", address);
        request.send();
      })),
      beacon: String(inner.navigator.sendBeacon(address, "x")),
      image: await outcome(() => new Promise((done, failed) => {
        const image = document.createElement("img");
        image.onload = done;
        image.onerror = () => { failed(new Error("not loaded")); };
        image.src = address;
      })),
    };
    await new Promise((done) => setTimeout(done, 500));
    frame.remove();
    return result;
  });
  expect(told.fetch).toMatch(/^refused/);
  expect(told.xhr).toMatch(/^refused/);
  expect(told.image).toMatch(/^refused/);
  expect(site.requests.slice(from).filter(({ path }) => !path.startsWith("/page-designer/try/"))).toEqual([]);
});

test("broken kept data opens the first page", async ({ page }) => {
  await page.addInitScript((key) => { localStorage.setItem(key, "{"); }, KEPT);
  const canvas = await open(page);
  await expect(heading(canvas)).toHaveText(HEADING);
  await expect(page.getByRole("heading", { name: "That did not work" })).toHaveCount(0);
});

test("where the browser allows no storage the demo works, and says that nothing is kept", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, "localStorage", {
      get() {
        throw new DOMException("not allowed", "SecurityError");
      },
    });
  });
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const canvas = await open(page);
  await expect(heading(canvas)).toHaveText(HEADING);
  await expect(page.getByText("Not kept: this browser stores nothing")).toBeVisible();
  await writeOver(page, canvas, "Saturday market");
  await expect(page.getByText("Not kept: this browser stores nothing")).toBeVisible();
  expect(errors).toEqual([]);
});

const SIZES = [[375, 812], [768, 1024], [1280, 800]] as const;
for (const [width, height] of SIZES) {
  for (const colorScheme of ["light", "dark"] as const) {
    test.describe(`at ${String(width)} by ${String(height)}, ${colorScheme}`, () => {
      test.use({ viewport: { width, height }, colorScheme, hasTouch: width < 800 });

      test("fits the window, with both ways in sight and nothing serious for axe", async ({ page }) => {
        test.setTimeout(90_000);
        const canvas = await open(page, width, height);
        const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
        const check = async () => {
          expect(await fits()).toBe(true);
          await expect(startAgain(page)).toBeInViewport({ ratio: 1 });
          await expect(startOwn(page)).toBeInViewport({ ratio: 1 });
          const report = await new AxeBuilder({ page }).analyze();
          expect(report.violations.filter(({ impact }) => impact === "serious" || impact === "critical").map(({ id, nodes }) => `${id}: ${nodes.map((node) => node.target.join(" ")).join(", ")}`)).toEqual([]);
        };
        await check();
        if (width !== 375) {
          return;
        }
        await expect(page.getByRole("button", { name: "Phone", exact: true })).toHaveAttribute("aria-pressed", "true");
        expect(await canvas.locator("html").evaluate(() => window.innerWidth)).toBeLessThan(500);
        const quick = page.getByRole("group", { name: "The selected part" });
        await heading(canvas).tap();
        await quick.getByRole("button", { name: "Write" }).tap();
        await expect(canvas.getByRole("textbox", { name: "Text of Heading" })).toBeFocused();
        await page.keyboard.press("ControlOrMeta+a");
        await page.keyboard.type("Saturday market");
        await quick.getByRole("button", { name: "Done" }).tap();
        await expect(heading(canvas)).toHaveText("Saturday market");
        const before = (await order(canvas)).split(" ").length;
        await quick.getByRole("button", { name: "Parts" }).tap();
        await offer(page, "Paragraph").tap();
        await expect.poll(async () => (await order(canvas)).split(" ").length).toBe(before + 1);
        await check();
      });
    });
  }
}

test("by keys alone: round the panels, to the heading, write in it, and on to a site of one's own", async ({ page }) => {
  const canvas = await open(page);
  const regions: string[] = [];
  for (let step = 0; step < 6 && !(await onCanvas(page)); step += 1) {
    await page.keyboard.press("F6");
    regions.push(await page.evaluate(() => document.activeElement?.closest("[data-region]")?.getAttribute("data-region") ?? (document.activeElement?.tagName === "IFRAME" ? "canvas" : "none")));
  }
  expect(regions.at(-1), regions.join()).toBe("canvas");
  // Down to the first section, and in: its box, then the heading in that.
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await expect(canvas.getByRole("application")).toHaveAccessibleName(new RegExp(`^Heading “${HEADING}”`));
  await page.keyboard.press("Enter");
  await expect(canvas.getByRole("textbox", { name: "Text of Heading" })).toBeFocused();
  await page.keyboard.press("End");
  await page.keyboard.type(" again");
  await page.keyboard.press("Escape");
  await expect(heading(canvas)).toHaveText(`${HEADING} again`);
  expect(await onCanvas(page)).toBe(true);
  // Back round to the bar, then by Tab.
  for (let step = 0; step < 6 && !(await page.evaluate(() => document.activeElement?.closest('[data-region="bar"]') !== null)); step += 1) {
    await page.keyboard.press("Shift+F6");
  }
  for (let step = 0; step < 20 && !(await focused(startOwn(page))); step += 1) {
    await page.keyboard.press("Tab");
  }
  // Safari leaves links out of Tab's round unless it is told otherwise; Option and Tab reach them.
  if (!(await focused(startOwn(page))) && test.info().project.name === "webkit") {
    await page.getByRole("button", { name: "Start again" }).focus();
    await page.keyboard.press("Alt+Tab");
  }
  await expect(startOwn(page)).toBeFocused();
});

unguarded.describe("without JavaScript", () => {
  unguarded.use({ javaScriptEnabled: false });

  for (const [width, height] of [[375, 812], [1280, 800]] as const) {
    unguarded(`says what is missing and where to go, at ${String(width)}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await page.goto(site.address);
      const title = page.getByRole("heading", { name: "The Page Designer needs JavaScript" });
      await expect(title).toBeInViewport({ ratio: 1 });
      await expect(startOwn(page)).toHaveAttribute("href", START_URL);
      await expect(startOwn(page)).toBeInViewport({ ratio: 1 });
      const more = page.getByRole("link", { name: "See what the Page Designer does" });
      await expect(more).toHaveAttribute("href", "https://corlith.org/page-designer");
      await expect(more).toBeInViewport({ ratio: 1 });
      await expect(page.getByText("Opening the Page Designer…")).toBeHidden();
      await expect(page.getByText("The Page Designer did not open.")).toBeHidden();
      expect(await page.locator(".demo-noscript").evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
    });
  }
});
