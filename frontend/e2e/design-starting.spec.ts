/**
 * Ready-made pages and sections in the editor: shown in the site's own theme, put in as one step,
 * their pictures brought in once, and what is still an example listed before publishing. It
 * brings its own server. `CORLITH_STARTING_PICTURES=<folder>` takes pictures.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import type { FrameLocator, Page } from "@playwright/test";
import { TABLE } from "../src/design/compile/compile";
import { siteSheet } from "../src/design/site/sheet";
import type { FileView } from "../src/types/contract";
import type { DesignedComposition } from "../src/types/design";
import { answerLists, answerSaves, designSite, PATH, props, type DesignSite, type Saves } from "./design-editor/site";
import { REPOSITORY } from "./design-proofs/server";
import { expect, test } from "./support";

let site: DesignSite;
test.beforeAll(async () => {
  site = await designSite();
});
test.afterAll(async () => {
  await site.close();
});

/** The library as the server keeps it: one file for the same content. */
async function library(page: Page): Promise<string[]> {
  const kept: string[] = [];
  const names = new Map<string, string>();
  await page.route("**/admin/media", async (route) => {
    if (route.request().method() !== "POST") {
      await route.fallback();
      return;
    }
    const name = /filename="([^"]+)"/.exec(route.request().postDataBuffer()?.toString("latin1") ?? "")?.[1] ?? "";
    if (!kept.includes(name)) {
      kept.push(name);
    }
    const id = `0190e000-0000-7000-8000-${String(kept.indexOf(name) + 1).padStart(12, "0")}`;
    names.set(id, name);
    await route.fulfill({ status: 201, json: { file: { id, filename: name, mime: "image/webp", size: 1, width: 1200, height: 900, visibility: "public", image: true, url: `/files/${id}`, renditions: {}, created_at: "2026-12-01T09:00:00Z" } satisfies FileView } });
  });
  await page.route("**/files/0190e000*", async (route) => {
    const name = names.get(route.request().url().split("/").at(-1) ?? "") ?? "";
    await route.fulfill({ contentType: "image/webp", body: readFileSync(join(REPOSITORY, `frontend/src/design/starters/pictures/${name.replace("corlith-example-", "")}`)) });
  });
  return kept;
}

async function open(page: Page, value?: DesignedComposition): Promise<{ canvas: FrameLocator; saves: Saves; kept: string[] }> {
  // The site's own sheet, as the server adds it after the theme's.
  const given = props(value);
  site.show({ ...given, canvas: { ...given.canvas, sheets: [...given.canvas.sheets, "/site.css"] } });
  await page.route("**/site.css", (route) => route.fulfill({ contentType: "text/css", body: siteSheet(given.site_styles, TABLE.devices) }));
  const saves = await answerSaves(page);
  await answerLists(page);
  const kept = await library(page);
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return { canvas, saves, kept };
}

async function picture(page: Page, project: string, name: string): Promise<void> {
  const folder = process.env.CORLITH_STARTING_PICTURES;
  if (folder !== undefined && project === "chromium") {
    await page.waitForTimeout(700);
    await page.screenshot({ path: join(folder, `${name}.png`) });
  }
}

const axe = async (page: Page) => (await new AxeBuilder({ page }).exclude("iframe").analyze()).violations.map(({ id, nodes }) => [id, nodes.map(({ html }) => html)]);

test("an empty page starts from a ready-made one: one step, its pictures once, its examples listed before publishing", async ({ page }, info) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const { canvas, saves, kept } = await open(page, { parts: [] });
  await picture(page, info.project.name, "1-empty");
  await canvas.getByRole("button", { name: "Start from a page" }).click();
  const dialog = page.getByRole("dialog", { name: "Start from a page" });
  const home = dialog.getByRole("button", { name: "Home page" });
  // Drawn in this site's own colours.
  const drawn = home.locator("iframe").contentFrame();
  await expect(drawn.getByText("Say what you do in one short line")).toBeAttached();
  const accent = (frame: FrameLocator) => frame.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim());
  await expect.poll(() => accent(drawn)).toBe(await accent(canvas));
  expect(await axe(page)).toEqual([]);
  await picture(page, info.project.name, "2-choose");
  // Nothing is brought in for looking.
  expect(kept).toEqual([]);
  await home.click();
  await expect(dialog).toBeHidden();
  await expect(canvas.getByRole("heading", { level: 1, name: "Say what you do in one short line" })).toBeVisible();
  expect(kept).toEqual(["corlith-example-table.webp", "corlith-example-street.webp"]);
  await expect(page.getByRole("group", { name: "What was put in" })).toContainText("Home page put in.");
  expect(await page.getByRole("region", { name: "Settings of the selected part" }).evaluate((panel) => panel.scrollWidth <= panel.clientWidth)).toBe(true);
  await picture(page, info.project.name, "3-inserted");

  await page.getByRole("button", { name: /^Undo/ }).click();
  await expect(canvas.getByRole("button", { name: "Start from a page" })).toBeVisible();
  await page.getByRole("button", { name: /^Redo/ }).click();
  await expect(canvas.getByRole("heading", { level: 1 })).toBeVisible();

  // Publishing warns, and does not forbid.
  await page.getByRole("button", { name: "Publish", exact: true }).click();
  const list = page.getByRole("dialog", { name: /examples are still on this page/ });
  await expect(list).toContainText("Visitors would take these as true (4)");
  await expect(list).toContainText("Numbers to fill in (3)");
  await expect(list).toContainText("00 years, or what you count");
  await expect(list).toContainText("Buttons that lead nowhere yet (1)");
  await expect(list).toContainText("Quote in “What others say about you”");
  await expect(page.getByRole("button", { name: "No problems" })).toBeAttached();
  await expect(list).toContainText("Example pictures (2)");
  expect(saves.published).toHaveLength(0);
  expect(await axe(page)).toEqual([]);
  await picture(page, info.project.name, "4-publish");
  await list.getByRole("button", { name: /Say what happens next/ }).click();
  await expect(list).toBeHidden();
  await expect(canvas.locator(".canvas-ring--head")).toBeInViewport();
  await expect(canvas.locator(".canvas-focus")).toHaveAttribute("aria-label", /Say what happens next/);
  await expect(page.getByRole("region", { name: "Examples left" })).toBeVisible();
  await expect(page.getByRole("group", { name: "What was put in" })).toHaveCount(0);
  // The settings hold what grows with the window in their width.
  const settings = page.getByRole("region", { name: "Settings of the selected part" });
  expect(await settings.evaluate((panel) => panel.scrollWidth <= panel.clientWidth)).toBe(true);
  expect(await axe(page)).toEqual([]);
  await picture(page, info.project.name, "5-jump");

  await page.getByRole("button", { name: "Publish", exact: true }).click();
  await list.getByRole("button", { name: "Publish anyway" }).click();
  await expect.poll(() => saves.published.length).toBe(1);
});

test("a page with something on it is never replaced without asking", async ({ page }) => {
  const { canvas } = await open(page);
  const first = canvas.locator("[data-part]").first();
  const before = await first.getAttribute("data-part");
  const start = async () => {
    await page.getByRole("button", { name: "Sections", exact: true }).click();
    await page.getByRole("button", { name: "Start from a page" }).click();
    await page.getByRole("dialog", { name: "Start from a page" }).getByRole("button", { name: "About you" }).click();
  };
  await start();
  const ask = page.getByRole("dialog", { name: "There is something on this page" });
  await ask.getByRole("button", { name: "Put it below" }).click();
  await expect(canvas.getByText("A title that says why you are here")).toBeAttached();
  await expect(first).toHaveAttribute("data-part", before ?? "");
  await start();
  await ask.getByRole("button", { name: "Replace everything" }).click();
  await expect(canvas.locator(`[data-part="${before ?? ""}"]`)).toHaveCount(0);
  await page.getByRole("button", { name: /^Undo/ }).click();
  await expect(first).toHaveAttribute("data-part", before ?? "");
});

test("a section is chosen by its picture, put in by a press or by dragging, and uses its picture again", async ({ page }, info) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const { canvas, kept } = await open(page, { parts: [{ kind: "paragraph", id: "mine", text: [{ text: "Mine" }] }] });
  await page.getByRole("button", { name: "Sections", exact: true }).click();
  const list = page.getByRole("region", { name: "Your story" });
  const wide = list.getByRole("button", { name: "Wide picture and a longer text" });
  await wide.scrollIntoViewIfNeeded();
  await expect(wide.locator("iframe").contentFrame().getByText("The longer story")).toBeAttached();
  expect(await axe(page)).toEqual([]);
  await picture(page, info.project.name, "6-sections");
  await wide.click();
  await expect(canvas.getByRole("heading", { name: "The longer story" })).toHaveCount(1);
  await expect(canvas.locator('.composition > [data-part="mine"]')).toHaveCount(1);
  await wide.click();
  await expect(canvas.getByRole("heading", { name: "The longer story" })).toHaveCount(2);
  expect(kept).toEqual(["corlith-example-hills.webp"]);

  // Dragged to the top.
  await page.getByRole("searchbox", { name: "Find a section" }).fill("large quote");
  const quote = page.getByRole("button", { name: "One large quote" });
  await expect(quote).toBeVisible();
  await canvas.locator('[data-part="mine"]').scrollIntoViewIfNeeded();
  const from = await quote.boundingBox();
  const to = await canvas.locator('[data-part="mine"]').boundingBox();
  if (from === null || to === null) {
    throw new Error("nothing to drag");
  }
  await page.mouse.move(from.x + 40, from.y + 20);
  await page.mouse.down();
  await page.mouse.move(to.x + 60, to.y + 8, { steps: 8 });
  await page.mouse.move(to.x + 60, to.y + 2, { steps: 2 });
  await page.mouse.up();
  await expect(canvas.locator(".composition > *").first()).toContainText("A sentence that sums up how you work");
});
