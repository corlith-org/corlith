/**
 * The Page Designer on a phone and on a tablet: words, another picture, another place, preview and
 * publishing by touch, with one panel open at a time. It brings its own server.
 */
import AxeBuilder from "@axe-core/playwright";
import type { FrameLocator, Page } from "@playwright/test";
import { answerLists, answerSaves, designSite, PATH, props, type DesignSite, type Saves } from "./design-editor/site";
import { expect, test } from "./support";

let site: DesignSite;
test.beforeAll(async () => {
  site = await designSite();
});
test.afterAll(async () => {
  await site.close();
});

const SIZES = [["phone", { width: 390, height: 844 }], ["tablet", { width: 768, height: 1024 }]] as const;

async function open(page: Page, size: { width: number; height: number }): Promise<{ canvas: FrameLocator; saves: Saves }> {
  await page.setViewportSize(size);
  site.show(props());
  const saves = await answerSaves(page);
  await answerLists(page);
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return { canvas, saves };
}

for (const [name, size] of SIZES) {
  test(`on a ${name}: words, a picture, another place, preview and publishing`, async ({ page }, info) => {
    const { canvas, saves } = await open(page, size);
    const quick = page.getByRole("group", { name: "The selected part" });
    const settings = page.getByRole("region", { name: "Settings of the selected part" });
    const picture = async (what: string) => {
      const path = process.env.CORLITH_SMALL_PICTURES;
      if (path !== undefined && info.project.name === "chromium") {
        await page.screenshot({ path: `${path}/editor-${String(size.width)}-${what}.png` });
      }
    };
    // Nothing is cut off, and the page has the window: drawn for this screen, at a size that can be read.
    const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth && document.documentElement.scrollHeight <= window.innerHeight);
    expect(await fits()).toBe(true);
    await expect(page.getByRole("button", { name: name === "phone" ? "Phone" : "Tablet" })).toHaveAttribute("aria-pressed", "true");
    for (const button of [page.getByRole("button", { name: "Preview" }), page.getByRole("button", { name: "Publish", exact: true }), page.getByRole("button", { name: "Undo", exact: true }), ...(await quick.getByRole("button").all())]) {
      await expect(button).toBeInViewport({ ratio: 1 });
    }
    await expect(settings).toBeHidden();
    await picture("page");

    // Words.
    await canvas.locator('[data-part="h1"]').click();
    await quick.getByRole("button", { name: "Write" }).click();
    const words = canvas.locator('[id="text-h1-0"]');
    await expect(words).toBeFocused();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.type("Rye, daily");
    const marks = await canvas.locator(".composer__marks").boundingBox();
    expect(marks!.x).toBeGreaterThanOrEqual(0);
    expect(marks!.x + marks!.width).toBeLessThanOrEqual(size.width);
    await picture("words");
    await quick.getByRole("button", { name: "Done" }).click();
    await expect(canvas.locator('[data-part="h1"]')).toHaveText("Rye, daily");

    // Another place.
    const order = () => canvas.locator('[data-part="hero"] > [data-part]').evaluateAll((parts) => parts.map((part) => part.getAttribute("data-part")).join(" "));
    await expect.poll(order).toBe("h1 p1 b1");
    await quick.getByRole("button", { name: "Move down" }).click();
    await expect.poll(order).toBe("p1 h1 b1");
    await quick.getByRole("button", { name: "Move up" }).click();
    await expect.poll(order).toBe("h1 p1 b1");

    // Another picture, in the settings.
    await canvas.locator('[data-part="pic"]').click();
    await quick.getByRole("button", { name: "Settings" }).click();
    await expect(settings).toBeVisible();
    await settings.getByRole("tab", { name: "Content" }).click();
    await expect(settings.locator('[data-field="file"] button').first()).toBeInViewport();
    // What it is about stays in sight beside it.
    await expect(canvas.locator('[data-part="pic"] img')).toBeInViewport({ ratio: 0.5 });
    expect(await fits()).toBe(true);
    await picture("settings");
    await settings.locator('[data-field="file"] button').first().click();
    const library = page.getByRole("dialog");
    await expect(library).toBeInViewport({ ratio: 0.99 });
    await picture("pictures");
    await library.getByRole("button", { name: "old.jpg" }).click();
    await expect(library).toBeHidden();

    // One panel at a time.
    await quick.getByRole("button", { name: "Parts" }).click();
    await expect(settings).toBeHidden();
    await expect(page.getByRole("tab", { name: "Structure" })).toBeInViewport();
    await expect(page.getByText(/moved with Up and Down/)).toBeVisible();
    await picture("parts");
    const report = await new AxeBuilder({ page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).analyze();
    expect(report.violations.map(({ id, nodes }) => `${id}: ${nodes.map((node) => node.target.join(" ")).join(", ")}`)).toEqual([]);
    await quick.getByRole("button", { name: "Parts" }).click();

    await page.getByRole("button", { name: "Publish", exact: true }).click();
    await expect(page.getByTestId("design-said")).toHaveText("Published");
    expect(JSON.stringify(saves)).toContain("Rye, daily");
  });
}

test("on a phone a problem brings out the setting that puts it right", async ({ page }) => {
  const { canvas } = await open(page, { width: 390, height: 844 });
  await canvas.locator('[data-part="pic"]').click();
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("tab", { name: "Content" }).click();
  await page.locator('[data-field="alt"] input').fill("");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: /^Problems: / }).click();
  await page.getByRole("button", { name: /no words for people who cannot see it/ }).click();
  await expect(page.locator('[data-field="alt"] input')).toBeFocused();
  await expect(page.locator('[data-field="alt"] input')).toBeInViewport();
});
