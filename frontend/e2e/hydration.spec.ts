import { chromium, type Page } from "@playwright/test";
import { enableFairs, hasFairs } from "./fairs";
import { createSubtype, expect, login, submit, test, unique } from "./support";

/**
 * No public page is drawn a second time by the browser: what the server wrote is what the
 * browser writes, in each of the three engines (`playwright.config.ts` runs this spec in all).
 * Each has its own language data, so Safari writes dates in another way than the server does
 * (`src/lib/written.ts`).
 */
test.describe("server-rendered pages in this engine", () => {
  test.skip(process.env.E2E_SSR === "off", "needs the render service");
  const paths = ["/", "/login"];

  test.beforeAll(async ({ baseURL }) => {
    test.setTimeout(120_000);
    // Written in one engine; this spec is about reading.
    const browser = await chromium.launch();
    const context = await browser.newContext({ baseURL });
    const page = await context.newPage();
    await login(page);
    const subtype = await createSubtype(page, unique("Dated"));
    const title = unique("Dated story");
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
    paths.push(new URL(page.url()).pathname.replace(/^\/admin\/content\/content\/([^/]+)\/edit$/, "/content/$1"));
    await context.close();
    if (hasFairs) {
      // `newPage` of the browser itself knows no base address.
      const at = await browser.newContext({ baseURL });
      await enableFairs(at);
      await at.close();
      paths.push("/plugins/fairs/showcase", "/plugins/fairs/looks", "/events");
    }
    await browser.close();
  });

  test("no public page reports a hydration error", async ({ page }) => {
    await drawnOnce(page);
  });

  // The same whatever the engine: a browser whose language data writes every date otherwise.
  test("a browser with other language data draws no page twice", async ({ page }) => {
    await page.addInitScript(() => {
      const format = Object.getOwnPropertyDescriptor(Intl.DateTimeFormat.prototype, "format");
      Object.defineProperty(Intl.DateTimeFormat.prototype, "format", {
        configurable: true,
        get(this: Intl.DateTimeFormat) {
          const written = format?.get?.call(this) as (date?: number | Date) => string;
          return (date?: number | Date) => `${written(date)} (here)`;
        },
      });
    });
    await drawnOnce(page);
    expect(await page.evaluate(() => new Intl.DateTimeFormat("en").format(0))).toContain("(here)");
  });

  async function drawnOnce(page: Page): Promise<void> {
    const errors: string[] = [];
    // React's production build names its errors by number: 418, 423 and 425 are mismatches.
    const isMismatch = (text: string) => /hydrat|React error #4(18|2[1-5])/i.test(text);
    page.on("console", (message) => {
      if (message.type() === "error" && isMismatch(message.text())) {
        errors.push(`${page.url()}: ${message.text()}`);
      }
    });
    page.on("pageerror", (error) => errors.push(`${page.url()}: ${error.message}`));
    let rendered = 0;
    for (const path of paths) {
      const response = await page.goto(path, { waitUntil: "networkidle" });
      expect(response?.status(), path).toBe(200);
      rendered += (await response?.text())?.includes("data-server-rendered") ? 1 : 0;
    }
    expect(rendered, "pages rendered on the server").toBeGreaterThan(1);
    // Hydrated: times are the reader's own now.
    await page.goto(paths[2] ?? "/");
    await expect(page.locator("time").first()).not.toHaveText(/UTC$/);
    expect(errors).toEqual([]);
  }
});
