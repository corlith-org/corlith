/**
 * The Page Designer in Chromium, Firefox and WebKit, under the production policy: the whole table
 * of docs/design/page-designer.md, section 7, by keys and by pointer; editing in place; keeping
 * the work whatever happens; and section 6.3's numbers. It brings its own server
 * (`design-editor/site.ts`), so it needs no running site.
 */
import AxeBuilder from "@axe-core/playwright";
import type { FrameLocator, Locator, Page } from "@playwright/test";
import { BAKERY, LOAF } from "../src/test/design";
import { answerSaves, designSite, PATH, props, type DesignSite, type Saves } from "./design-editor/site";
import { expect, test } from "./support";
import type { DesignedComposition, DesignedPart, DesignEditProps } from "../src/types/design";

let site: DesignSite;
test.beforeAll(async () => {
  site = await designSite();
});
test.afterAll(async () => {
  await site.close();
});

interface Editor {
  canvas: FrameLocator;
  saves: Saves;
}

async function open(page: Page, given: DesignEditProps = props(), dir?: "ltr" | "rtl"): Promise<Editor> {
  await page.setViewportSize({ width: 1440, height: 900 });
  site.show(given, dir);
  const saves = await answerSaves(page);
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  // The site's sheets have arrived.
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return { canvas, saves };
}

const part = (canvas: FrameLocator, id: string) => canvas.locator(`[data-part="${id}"]`);

/** The page as the canvas shows it: `hero(h1 p1 b1) cols(left right)`. */
const shown = (page: Page): Promise<string> =>
  page.evaluate(() => {
    const inside = (root: Element): string => {
      const own = [...root.querySelectorAll("[data-part]")].filter((element) => (element.parentElement?.closest("[data-part]") ?? null) === (root.closest("[data-part]") ?? null));
      return own.map((element) => `${element.getAttribute("data-part") ?? ""}${element.querySelector("[data-part]") === null ? "" : `(${inside(element)})`}`).join(" ");
    };
    const root = document.querySelector("iframe")?.contentDocument?.querySelector(".composition");
    return root === null || root === undefined ? "" : inside(root);
  });
const START = "hero(h1 p1 b1) cols(left right) tabs(tp1 tp2) pic last";
const said = (page: Page) => page.getByTestId("design-said");
const onCanvas = (page: Page) => page.evaluate(() => document.querySelector("iframe")?.contentDocument?.activeElement?.classList.contains("canvas-focus") === true && document.activeElement?.tagName === "IFRAME");
const chosen = (page: Page) => page.evaluate(() => [...(document.querySelector("iframe")?.contentDocument?.querySelectorAll("[data-ring]") ?? [])].map((ring) => ring.getAttribute("data-ring")).join(" "));

async function boxOf(target: Locator) {
  const box = await target.boundingBox();
  if (box === null) {
    throw new Error("it is not drawn");
  }
  return box;
}
async function centre(target: Locator) {
  const box = await boxOf(target);
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}
async function drag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }, { hold = false } = {}) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 10 });
  if (!hold) {
    await page.mouse.up();
  }
}
/** Just under the middle of a part: after it. */
async function below(target: Locator) {
  const box = await boxOf(target);
  return { x: box.x + box.width / 2, y: box.y + box.height * 0.75 };
}
/** A part of the add list. */
const offer = (page: Page, name: string) => page.getByRole("list", { name: "Parts to add" }).getByRole("button", { name, exact: true });
const structure = async (page: Page) => {
  await page.getByRole("tab", { name: "Structure" }).click();
  return page.getByRole("tree", { name: "Structure" });
};
/** Open a group of the settings. */
const unfold = (page: Page, name: string) => page.locator(".design-fold h3").getByRole("button", { name: new RegExp(`^${name}`) }).click();
const row = (page: Page, id: string) => page.locator(`#design-row-${id}`);

test.describe("section 7: each drag, and its way by keys and single presses", () => {
  test("a new part: by Enter in the list, at a place chosen first, and by dragging", async ({ page }) => {
    const { canvas } = await open(page);
    await part(canvas, "h1").click();
    await offer(page, "Button").focus();
    await page.keyboard.press("Enter");
    await expect(said(page)).toHaveText("Button added after Heading, in Opening, 2 of 4");
    expect(await shown(page)).toMatch(/^hero\(h1 \w+ p1 b1\) cols/);
    // Focus is on the new part.
    expect(await onCanvas(page)).toBe(true);
    await expect(canvas.getByRole("application")).toHaveAccessibleName("Button, 2 of 4 in Opening");

    // "Add here" from the menu, by keys alone.
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("Shift+F10");
    await expect(page.getByRole("menuitem").first()).toBeFocused();
    await page.getByRole("menuitem", { name: "Add a part inside" }).press("Enter");
    await expect(said(page)).toHaveText("Choose a part to add after Button, in Opening, 5 of 5");
    await expect(offer(page, "Button")).toBeFocused();
    await page.keyboard.press("Home");
    await expect(offer(page, "Heading")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(said(page)).toHaveText("Heading added after Button, in Opening, 5 of 5");
    await page.keyboard.press("ControlOrMeta+z");
    await page.keyboard.press("ControlOrMeta+z");
    expect(await shown(page)).toBe(START);

    // Dragged out of the list, over the frame's edge.
    await drag(page, await centre(offer(page, "Paragraph")), await below(part(canvas, "left")));
    expect(await shown(page)).toMatch(/cols\(left \w+ right\)/);
    await expect(said(page)).toHaveText("Paragraph added after Paragraph, in Columns, column 1, 2 of 2");
    // Let go beside the page: nothing is added.
    const before = await shown(page);
    await drag(page, await centre(offer(page, "Paragraph")), { x: 1400, y: 500 });
    expect(await shown(page)).toBe(before);
  });

  test("moving on the canvas: by M and the arrows, by dragging, by its handle", async ({ page }) => {
    const { canvas } = await open(page);
    await part(canvas, "last").click();
    await page.keyboard.press("m");
    await expect(said(page)).toContainText("Moving Paragraph, after Picture, in Page, 5 of 5");
    await expect(canvas.locator(".canvas-line")).toBeVisible();
    await page.keyboard.press("ArrowUp");
    await expect(said(page)).toHaveText("after Tabs, in Page, 4 of 5");
    await page.keyboard.press("ArrowUp");
    await expect(said(page)).toHaveText("after Paragraph, in Tabs, Cakes, 2 of 2");
    await page.keyboard.press("Escape");
    await expect(said(page)).toHaveText("Paragraph is back where it was");
    expect(await shown(page)).toBe(START);
    // Into a box and out of it.
    await page.keyboard.press("m");
    await page.keyboard.press("Home");
    await page.keyboard.press("ArrowRight");
    await expect(said(page)).toHaveText("first in Opening, 1 of 4");
    await page.keyboard.press("ArrowLeft");
    await expect(said(page)).toHaveText("after Opening, in Page, 2 of 5");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await expect(said(page)).toHaveText("Paragraph moved after Button, in Opening, 4 of 4");
    expect(await shown(page)).toBe("hero(h1 p1 b1 last) cols(left right) tabs(tp1 tp2) pic");
    expect(await onCanvas(page)).toBe(true);
    expect(await chosen(page)).toBe("last");

    // The part itself is dragged.
    await drag(page, await centre(part(canvas, "last")), await below(part(canvas, "tp1")));
    expect(await shown(page)).toBe("hero(h1 p1 b1) cols(left right) tabs(tp1 last tp2) pic");
    expect(await chosen(page)).toBe("last");
    // A box goes by its handle, with all that is in it.
    await part(canvas, "h1").click();
    await page.keyboard.press("Escape");
    expect(await chosen(page)).toBe("hero");
    await drag(page, await centre(canvas.getByRole("button", { name: "Move Opening" })), await below(part(canvas, "pic")));
    expect(await shown(page)).toBe("cols(left right) tabs(tp1 last tp2) pic hero(h1 p1 b1)");
    // Escape in the middle of a drag returns it.
    await drag(page, await centre(part(canvas, "pic")), await centre(part(canvas, "left")), { hold: true });
    await expect(canvas.locator(".canvas-line")).toBeVisible();
    // The line stays when something on the page changes its size meanwhile, as a picture that arrives does.
    await part(canvas, "tabs").evaluate(async (element) => {
      element.style.setProperty("min-height", `${element.getBoundingClientRect().height + 40}px`);
      const view = element.ownerDocument.defaultView;
      for (let frame = 0; frame < 3; frame += 1) {
        await new Promise((done) => view?.requestAnimationFrame(done));
      }
    });
    await expect(canvas.locator(".canvas-line")).toBeVisible();
    await page.keyboard.press("Escape");
    await page.mouse.up();
    await expect(canvas.locator(".canvas-line")).toBeHidden();
    expect(await shown(page)).toBe("cols(left right) tabs(tp1 last tp2) pic hero(h1 p1 b1)");
  });

  test("“Move to…”: single presses, and why a place is not allowed", async ({ page }) => {
    const { canvas } = await open(page);
    await part(canvas, "last").click();
    // The handle, pressed and not dragged.
    await canvas.getByRole("button", { name: "Move Paragraph" }).click();
    const dialog = page.getByRole("dialog", { name: /^Move Paragraph/ });
    await dialog.getByRole("radio", { name: /^Heading/ }).check();
    await dialog.getByRole("radio", { name: "Inside it" }).check();
    await expect(dialog.getByRole("status")).toHaveText("That part cannot hold other parts.");
    await expect(dialog.getByRole("button", { name: "Move here" })).toBeDisabled();
    await dialog.getByRole("radio", { name: "Before it" }).check();
    await dialog.getByRole("button", { name: "Move here" }).click();
    expect(await shown(page)).toBe("hero(last h1 p1 b1) cols(left right) tabs(tp1 tp2) pic");
    // By keys, into the second of two columns.
    await page.keyboard.press("Shift+F10");
    await page.getByRole("menuitem", { name: "Move to…" }).press("Enter");
    await dialog.getByRole("radio", { name: "Columns" }).press("Space");
    await dialog.getByRole("radio", { name: "Inside it" }).press("Space");
    await dialog.getByRole("combobox").selectOption({ label: "Columns, column 2" });
    await dialog.getByRole("button", { name: "Move here" }).press("Enter");
    expect(await shown(page)).toBe("hero(h1 p1 b1) cols(left right last) tabs(tp1 tp2) pic");
    await expect(said(page)).toHaveText("Paragraph moved after Paragraph, in Columns, column 2, 2 of 2");
    await expect.poll(() => onCanvas(page)).toBe(true);
  });

  test("a place that is not allowed is passed over, and why is said", async ({ page }) => {
    let deep: DesignedPart = { kind: "paragraph", id: "x", text: [{ text: "Deep" }] };
    for (let level = 7; level > 0; level -= 1) {
      deep = { kind: "box", id: `d${level}`, parts: [deep] };
    }
    const { canvas } = await open(page, props({ parts: [deep, { kind: "box", id: "two", parts: [{ kind: "paragraph", id: "in", text: [{ text: "Inside" }] }] }] }));
    await part(canvas, "in").click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("m");
    for (let level = 1; level <= 6; level += 1) {
      await page.keyboard.press("ArrowUp");
      await expect(said(page)).toHaveText("after Box, in Box, 2 of 2");
    }
    await page.keyboard.press("ArrowUp");
    await expect(said(page)).toHaveText("first in Box, 1 of 2. Passed over: Parts can be at most 8 levels deep.");
  });

  test("the structure list: Alt with the arrows, and dragging a row", async ({ page }) => {
    await open(page);
    const tree = await structure(page);
    await row(page, "pic").click();
    await expect(tree).toBeFocused();
    await page.keyboard.press("Alt+ArrowUp");
    await expect(said(page)).toHaveText("Picture moved after Columns, in Page, 3 of 5");
    expect(await shown(page)).toBe("hero(h1 p1 b1) cols(left right) pic tabs(tp1 tp2) last");
    await page.keyboard.press("Alt+ArrowRight");
    await expect(said(page)).toHaveText("Picture moved after Paragraph, in Columns, column 2, 2 of 2");
    await page.keyboard.press("Alt+ArrowLeft");
    expect(await shown(page)).toBe("hero(h1 p1 b1) cols(left right) pic tabs(tp1 tp2) last");
    await expect(tree).toBeFocused();
    await expect(tree).toHaveAttribute("aria-activedescendant", "design-row-pic");
    // The same move mode as on the canvas.
    await page.keyboard.press("m");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(said(page)).toHaveText("Picture moved first in Tabs, Bread, 1 of 2");

    const target = await boxOf(row(page, "h1"));
    await drag(page, await centre(row(page, "last")), { x: target.x + 80, y: target.y + target.height * 0.8 });
    expect(await shown(page)).toBe("hero(h1 last p1 b1) cols(left right) tabs(pic tp1 tp2)");
    // Into a row that holds parts.
    await drag(page, await centre(row(page, "last")), await centre(row(page, "cols")));
    expect(await shown(page)).toBe("hero(h1 p1 b1) cols(last left right) tabs(pic tp1 tp2)");
  });

  test("the width: the edge is a separator with a value, dragged, by keys, or typed", async ({ page }) => {
    const { canvas, saves } = await open(page);
    await part(canvas, "h1").click();
    const edge = canvas.getByRole("separator", { name: "Width of Heading" });
    await expect(edge).toHaveAttribute("aria-valuenow", "100");
    await page.keyboard.press("w");
    await expect(edge).toBeFocused();
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("Shift+ArrowLeft");
    await expect(edge).toHaveAttribute("aria-valuenow", "89");
    await expect(edge).toHaveAttribute("aria-valuetext", "89 %");
    await page.keyboard.press("Escape");
    expect(await onCanvas(page)).toBe(true);

    const hero = await boxOf(part(canvas, "hero"));
    const from = await centre(edge);
    // Slowly: still one step of undo.
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x - 60, from.y, { steps: 4 });
    await page.waitForTimeout(900);
    await page.mouse.move(hero.x + hero.width / 2, from.y, { steps: 4 });
    await page.mouse.up();
    await expect(edge).toHaveAttribute("aria-valuenow", "50");
    const half = (await boxOf(part(canvas, "h1"))).width;
    expect(half / (await boxOf(part(canvas, "p1"))).width).toBeCloseTo(0.5, 1);
    await page.keyboard.press("ControlOrMeta+z");
    await expect(edge).toHaveAttribute("aria-valuenow", "89");

    await unfold(page, "Size");
    await page.getByRole("spinbutton", { name: "Width, number", exact: true }).fill("40");
    await expect(edge).toHaveAttribute("aria-valuenow", "40");
    // On the phone it is the phone's own.
    await page.getByRole("button", { name: "Phone" }).click();
    await page.getByRole("spinbutton", { name: "Width, number", exact: true }).fill("75");
    await page.keyboard.press("ControlOrMeta+s");
    await expect.poll(() => saves.drafts.at(-1)?.value.design).toMatchObject({ parts: { h1: { styles: { self: { base: { width: { length: 40000, unit: "%" } }, at: { phone: { width: { length: 75000, unit: "%" } } } } } } } });
  });

  test("a slider, the stops of a gradient and a picture's point: dragged, by arrows, typed", async ({ page }) => {
    const { canvas, saves } = await open(page);
    await part(canvas, "h1").click();
    await unfold(page, "Space");
    const space = page.getByRole("slider", { name: "Inner space" });
    await space.press("ArrowRight");
    await expect(part(canvas, "h1")).toHaveCSS("padding-top", "1px");
    await page.getByRole("spinbutton", { name: "Inner space, number" }).fill("24");
    await expect(part(canvas, "h1")).toHaveCSS("padding-top", "24px");
    const track = await boxOf(space);
    await drag(page, { x: track.x + track.width * 0.18, y: track.y + track.height / 2 }, { x: track.x + track.width / 2, y: track.y + track.height / 2 });
    await expect.poll(async () => Number.parseFloat(await part(canvas, "h1").evaluate((node) => getComputedStyle(node).paddingTop))).toBeGreaterThan(60);

    await unfold(page, "Background");
    await page.getByRole("button", { name: "Add a gradient" }).click();
    const stop = page.getByRole("slider", { name: "Place of colour 1" });
    await stop.press("ArrowRight");
    await stop.press("Shift+ArrowRight");
    await expect(stop).toHaveAttribute("aria-valuenow", "11");
    // The note about contrast is kept at the foot of the panel, over what is there.
    await expect(page.getByText(/^Hard to read:/)).toBeInViewport();
    await stop.evaluate((node) => { node.scrollIntoView({ block: "center" }); });
    const stops = await boxOf(page.locator(".design-stops"));
    await drag(page, await centre(stop), { x: stops.x + stops.width * 0.3, y: stops.y + 10 });
    await expect(page.getByRole("spinbutton", { name: "Place of colour 1, number" })).toHaveValue("30");
    await page.getByRole("spinbutton", { name: "Place of colour 2, number" }).fill("80");
    await expect(part(canvas, "h1")).toHaveCSS("background-image", /linear-gradient\(90deg, .+ 30%, .+ 80%\)/);

    await part(canvas, "pic").click();
    const point = page.getByRole("slider", { name: "Point that stays in sight" });
    await point.press("ArrowRight");
    await point.press("ArrowUp");
    await expect(point).toHaveAttribute("aria-valuetext", "51 % across, 49 % down");
    const pad = await boxOf(page.locator(".design-point"));
    await drag(page, await centre(point), { x: pad.x + pad.width * 0.25, y: pad.y + pad.height * 0.75 });
    await expect(point).toHaveAttribute("aria-valuetext", "25 % across, 75 % down");
    await page.getByRole("spinbutton", { name: "Down" }).fill("10");
    await page.keyboard.press("ControlOrMeta+s");
    await expect.poll(() => saves.drafts.at(-1)?.value.design).toMatchObject({ parts: { pic: { styles: { picture: { base: { picture_point: { x: 25000, y: 10000 } } } } } } });
  });

  test("several: by a rectangle, by Shift with the arrows, by Space in the list", async ({ page }) => {
    const { canvas } = await open(page);
    const [first, last] = [await boxOf(part(canvas, "tabs")), await boxOf(part(canvas, "last"))];
    // From the empty ground beside the page's parts.
    await drag(page, { x: first.x - 12, y: first.y - 4 }, { x: first.x + first.width + 8, y: last.y + last.height - 2 });
    expect(await chosen(page)).toBe("tabs pic last");
    await expect(said(page)).toHaveText("3 parts selected");
    await part(canvas, "h1").click();
    await page.keyboard.press("Shift+ArrowDown");
    await page.keyboard.press("Shift+ArrowDown");
    expect(await chosen(page)).toBe("h1 p1 b1");
    await page.keyboard.press("Shift+ArrowUp");
    expect(await chosen(page)).toBe("h1 p1");
    // They move as one, and are one step.
    await page.keyboard.press("Alt+ArrowDown");
    expect(await shown(page)).toMatch(/^hero\(b1 h1 p1\)/);
    await page.keyboard.press("ControlOrMeta+z");
    expect(await shown(page)).toBe(START);

    const tree = await structure(page);
    await row(page, "h1").click();
    await tree.press("ArrowDown");
    await expect(row(page, "p1")).toHaveAttribute("aria-selected", "true");
    await row(page, "pic").click({ modifiers: ["Shift"] });
    await expect(said(page)).toHaveText("2 parts selected");
    await tree.press("Space");
    await expect(said(page)).toHaveText("1 part selected");
    await tree.press("Space");
    await expect(said(page)).toHaveText("2 parts selected");
    await part(canvas, "last").click({ modifiers: ["Shift"] });
    expect(await chosen(page)).toBe("p1 pic last");
  });

  test("the menu: by right-click, Shift+F10, the Menu key and the part's button", async ({ page }) => {
    const { canvas } = await open(page);
    const menu = page.getByRole("menu", { name: /^Menu of/ });
    await part(canvas, "p1").click({ button: "right" });
    await expect(menu).toHaveAccessibleName("Menu of Paragraph");
    expect(await chosen(page)).toBe("p1");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("End");
    await expect(page.getByRole("menuitem", { name: "Remove" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
    expect(await onCanvas(page)).toBe(true);
    for (const key of ["Shift+F10", "ContextMenu"]) {
      await page.keyboard.press(key);
      await expect(menu).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(menu).toBeHidden();
    }
    await canvas.getByRole("button", { name: "Menu of Paragraph" }).click();
    await page.getByRole("menuitem", { name: "Duplicate" }).click();
    expect(await shown(page)).toMatch(/^hero\(h1 p1 \w+ b1\)/);
    // A press on the page closes it.
    await part(canvas, "h1").click({ button: "right" });
    // Beside the menu, which is over the middle of the page.
    const last = await boxOf(part(canvas, "last"));
    await page.mouse.click(last.x + last.width - 20, last.y + last.height / 2);
    await expect(menu).toBeHidden();
    expect(await chosen(page)).toBe("last");
    // The structure list has the same menu.
    await structure(page);
    await row(page, "last").click();
    await page.keyboard.press("Shift+F10");
    await page.getByRole("menuitem", { name: "Remove" }).press("Enter");
    await expect(said(page)).toHaveText("Paragraph removed. Now on Picture “A loaf”");
    await expect(page.getByRole("tree", { name: "Structure" })).toBeFocused();
  });

  test("tabs and columns change places by their buttons, with what is in them", async ({ page }) => {
    const { canvas } = await open(page);
    await part(canvas, "tp1").click();
    await page.keyboard.press("Escape");
    await page.getByRole("tab", { name: "Content" }).click();
    await page.getByRole("button", { name: "Move Bread down" }).press("Enter");
    await expect(said(page)).toHaveText("Bread is now 2 of 2");
    expect(await shown(page)).toContain("tabs(tp2 tp1)");
    // Focus stays on what was moved: at the end, on its other button.
    await expect(page.getByRole("button", { name: "Move Bread up" })).toBeFocused();
    await part(canvas, "left").click();
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "Move Column 2 up" }).click();
    expect(await shown(page)).toContain("cols(right left)");
  });
});

test("the canvas is one stop; F6 goes round the panels; single letters can be turned off", async ({ page }) => {
  const { canvas } = await open(page);
  await page.getByRole("link", { name: "Close the designer" }).focus();
  await page.keyboard.press("F6");
  await expect(offer(page, "Heading")).toBeFocused();
  await page.keyboard.press("F6");
  expect(await onCanvas(page)).toBe(true);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(canvas.getByRole("application")).toHaveAccessibleName("Heading “Fresh bread, daily”, 1 of 3 in Opening");
  await expect(said(page)).toHaveText("Heading “Fresh bread, daily”, 1 of 3 in Opening");
  // Tab leaves for the settings: no link of the page is a stop.
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Edit text" })).toBeFocused();
  await page.keyboard.press("Shift+F6");
  expect(await onCanvas(page)).toBe(true);
  await page.keyboard.press("F6");
  await page.keyboard.press("F6");
  await expect(page.getByRole("navigation", { name: "Selected part" }).getByRole("button", { name: "Page" })).toBeFocused();
  await page.keyboard.press("F6");
  await expect(page.getByRole("link", { name: "Close the designer" })).toBeFocused();

  await page.getByRole("button", { name: "Keyboard shortcuts" }).click();
  await page.getByRole("checkbox", { name: /Single letters/ }).uncheck();
  await page.keyboard.press("Escape");
  await part(canvas, "h1").click();
  await page.keyboard.press("m");
  await expect(canvas.locator(".canvas-line")).toBeHidden();
  await page.keyboard.press("Delete");
  await expect(said(page)).toHaveText(/^Heading removed\. Now on Paragraph/);
});

test("text is edited in place, looks the same meanwhile, and splits into paragraphs", async ({ page }) => {
  const { canvas, saves } = await open(page);
  const heading = part(canvas, "h1");
  const before = await boxOf(heading);
  await heading.dblclick();
  const text = canvas.getByRole("textbox", { name: "Text of Heading" });
  await expect(text).toBeFocused();
  const during = await boxOf(heading);
  expect(Math.abs(during.y - before.y) + Math.abs(during.height - before.height)).toBeLessThan(1.5);
  await page.keyboard.press("End");
  await page.keyboard.type(" and warm");
  await page.keyboard.press("Enter");
  await page.keyboard.type("A new paragraph");
  await page.keyboard.press("Escape");
  await expect(canvas.locator('[data-part="hero"] > p').first()).toHaveText("A new paragraph");
  expect(await onCanvas(page)).toBe(true);
  // Links do nothing here.
  await canvas.getByRole("link", { name: "our shop" }).click();
  expect(new URL(page.url()).pathname).toBe(PATH);
  // Marks stay when the text changes.
  await page.keyboard.press("Enter");
  await page.keyboard.press("End");
  await page.keyboard.type("!");
  await page.keyboard.press("ControlOrMeta+s");
  await expect.poll(() => JSON.stringify(saves.drafts.at(-1)?.value.parts[0])).toContain('{"text":"every morning","marks":["strong"]},{"text":" in "},{"text":"our shop","link":"/shop"}');
  // Typing is one step for each stretch of it.
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+z");
  await page.keyboard.press("ControlOrMeta+z");
  await page.keyboard.press("ControlOrMeta+z");
  await page.keyboard.press("ControlOrMeta+z");
  await expect(heading).toHaveText("Fresh bread, daily");
  expect(await shown(page)).toBe(START);
});

test("a table is written cell by cell, and its rows and columns are added beside it", async ({ page }) => {
  const cell = (text: string) => [{ text }];
  const { canvas } = await open(page, props({ parts: [{ kind: "table", id: "x", header: true, rows: [[cell("Bread"), cell("Price")], [cell("Rye"), cell("")]] }] }));
  await part(canvas, "x").locator("td").last().dblclick();
  await expect(canvas.locator('[id="text-x-3"]')).toBeFocused();
  // Its buttons are above the cell, not cut off by the table's own edge, and no other cell shows any.
  await expect(canvas.locator(".composer__marks:visible")).toHaveCount(1);
  await expect(canvas.locator(".composer__marks:visible").getByRole("button").first()).toBeInViewport({ ratio: 0.99 });
  await page.keyboard.type("4.20");
  await page.keyboard.press("Enter");
  await expect(canvas.locator('[id="text-x-5"]')).toBeFocused();
  await page.keyboard.type("3.80");
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.type("Oat");
  await page.keyboard.press("Escape");
  await expect(part(canvas, "x").locator("tr")).toHaveText(["BreadPrice", "Rye4.20", "Oat3.80"]);
  await page.getByRole("tab", { name: "Content" }).click();
  await page.getByRole("button", { name: "Add a column" }).click();
  await page.getByRole("button", { name: "Move Oat up" }).click();
  await expect(part(canvas, "x").locator("tr").nth(1).locator("td")).toHaveText(["Oat", "3.80", ""]);
});

test("without the right to design, words can change and nothing else", async ({ page }) => {
  const { canvas } = await open(page, props(BAKERY, { may: { design: false, overlay: false, site_styles: false, starters: false } }));
  await part(canvas, "h1").click();
  await page.keyboard.press("Delete");
  await expect(said(page)).toHaveText("You may change the content of this page, not its structure or its look.");
  await page.keyboard.press("Alt+ArrowDown");
  await drag(page, await centre(part(canvas, "h1")), await below(part(canvas, "b1")));
  expect(await shown(page)).toBe(START);
  await expect(canvas.getByRole("separator")).toHaveCount(0);
  await part(canvas, "h1").dblclick();
  await page.keyboard.type("!");
  await expect(part(canvas, "h1")).toContainText("!");
});

test.describe("the work is kept", () => {
  const change = async (page: Page, canvas: FrameLocator, words: string) => {
    await part(canvas, "last").dblclick();
    await page.keyboard.press("End");
    await page.keyboard.type(words);
    await page.keyboard.press("Escape");
  };
  const lastWords = (value: DesignedComposition | undefined) => JSON.stringify(value?.parts.at(-1));

  test("by itself, three seconds after the last change, one request at a time", async ({ page }) => {
    const { canvas, saves } = await open(page);
    let release = () => {};
    let open2 = 0;
    let most = 0;
    saves.answers.push(async (route) => {
      open2 += 1;
      most = Math.max(most, open2);
      await new Promise<void>((done) => {
        release = done;
      });
      open2 -= 1;
      saves.drafts.push(route.request().postDataJSON() as Saves["drafts"][number]);
      await route.fulfill({ json: { saved_at: new Date().toISOString(), conflict: false } });
    });
    await change(page, canvas, " One.");
    await expect(page.getByText("Not saved yet")).toBeVisible();
    await expect(page.getByText("Saving…")).toBeVisible({ timeout: 5000 });
    await change(page, canvas, " Two.");
    await page.waitForTimeout(3500);
    expect(saves.drafts).toHaveLength(0);
    release();
    await expect.poll(() => saves.drafts.length, { timeout: 8000 }).toBe(2);
    expect(most).toBe(1);
    expect(lastWords(saves.drafts[1]?.value)).toContain("One. Two.");
    await expect(page.getByText(/^Draft saved/)).toBeVisible();
  });

  test("through failed saves: said, tried again, nothing lost", async ({ page }) => {
    const { canvas, saves } = await open(page);
    let answer: "none" | "broken" | "good" = "none";
    await page.route(`**${PATH}/working-copy`, (route) => (answer === "none" ? route.abort("connectionfailed") : answer === "broken" ? route.fulfill({ status: 500, contentType: "text/html", body: "<h1>Broken</h1>" }) : route.fallback()));
    await change(page, canvas, " Kept.");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.getByRole("alert")).toContainText("The server could not be reached.");
    await expect(page.getByText("Not saved", { exact: true })).toBeVisible();
    answer = "broken";
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByRole("alert")).not.toContainText("could not be reached");
    await expect(page.getByRole("alert")).toContainText("Your changes are not saved.");
    answer = "good";
    // By itself after a pause.
    await expect.poll(() => saves.drafts.length, { timeout: 20_000 }).toBe(1);
    expect(lastWords(saves.drafts[0]?.value)).toContain("See you soon. Kept.");
    await expect(page.getByRole("alert")).toHaveText("");
  });

  test("when the server refuses it: why, and sent again once it is changed", async ({ page }) => {
    const { canvas, saves } = await open(page);
    saves.answers.push((route) => route.fulfill({ status: 422, json: { error: { message: "Invalid", fields: { "fields.body": ["Part 11 (paragraph) is too long."] } } } }));
    await change(page, canvas, " More.");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.getByRole("alert")).toContainText("Part 11 (paragraph) is too long.");
    await change(page, canvas, " Less.");
    await expect.poll(() => saves.drafts.length, { timeout: 8000 }).toBe(1);
    await expect(page.getByRole("alert")).toHaveText("");
  });

  test("through an ended session: sign in in another window, come back, and it is saved", async ({ page, browserName }) => {
    const { canvas, saves } = await open(page);
    let signedIn = false;
    await page.route(`**${PATH}/working-copy`, async (route) => {
      if (signedIn) {
        await route.fallback();
      } else {
        // As the server sends a signed-out browser away; in WebKit, Playwright cannot answer with a redirect.
        await (browserName === "webkit" ? route.fulfill({ status: 401, json: { error: { message: "Sign in" } } }) : route.fulfill({ status: 303, headers: { location: "/login" } }));
      }
    });
    await change(page, canvas, " Signed out.");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.getByRole("alert")).toContainText("You are signed out. Your changes are still here.");
    const link = page.getByRole("link", { name: "Sign in" });
    await expect(link).toHaveAttribute("target", "_blank");
    // Publishing says the same, and leaves the page as it is.
    await page.route(`**${PATH}`, (route) => (route.request().method() === "POST" && !signedIn ? route.fulfill({ status: 401, json: { error: { message: "Sign in" } } }) : route.fallback()));
    // Refused before the person is signed in again: a publishing that arrives later is taken, and then nothing is left to save.
    const refused = page.waitForResponse((answer) => answer.request().method() === "POST" && new URL(answer.url()).pathname === PATH);
    await page.getByRole("button", { name: "Publish", exact: true }).click();
    expect((await refused).status()).toBe(401);
    await expect(part(canvas, "last")).toHaveText("See you soon. Signed out.");
    signedIn = true;
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await expect.poll(() => saves.drafts.length).toBe(1);
    expect(lastWords(saves.drafts[0]?.value)).toContain("Signed out.");
    await expect(page.getByRole("alert")).toHaveText("");
  });

  test("beside a second editor: their version stays, the draft is kept, and the person chooses", async ({ page }) => {
    const { canvas, saves } = await open(page);
    saves.answers.push((route) => route.fulfill({ status: 422, json: { error: { message: "Invalid", fields: { revision_id: ["This content was changed by someone else."] } } } }));
    await change(page, canvas, " Mine.");
    await page.getByRole("button", { name: "Publish", exact: true }).click();
    await expect(page.getByRole("alert")).toContainText("Someone else has changed this page.");
    expect(saves.published).toHaveLength(0);
    await expect(part(canvas, "last")).toHaveText("See you soon. Mine.");
    // What the server sends when the page is opened again: their version, and this person's draft beside it.
    const theirs: DesignedComposition = { parts: [{ kind: "heading", id: "h9", level: 2, text: [{ text: "Their page" }] }], design: { version: 1 } };
    const newer = "0190a000-0000-7000-8000-0000000000c9";
    const mine = JSON.parse(JSON.stringify(BAKERY).replace("See you soon.", "See you soon. Mine.")) as DesignedComposition;
    site.show(props(theirs, { revision_id: newer, working_copy: { value: mine, updated_at: "2026-12-21T09:00:00Z", conflict: true } }));
    await page.getByRole("button", { name: "Open the new version" }).click();
    const dialog = page.getByRole("dialog", { name: "Continue with your draft?" });
    await expect(dialog).toContainText("Publishing your draft replaces their changes.");
    // It was kept before the page was opened again.
    expect(lastWords(saves.drafts.at(-1)?.value)).toContain("Mine.");
    await expect(canvas.getByRole("heading", { name: "Their page" })).toBeVisible();
    await dialog.getByRole("button", { name: "Continue with my draft" }).click();
    await expect(part(canvas, "last")).toHaveText("See you soon. Mine.");
    await page.getByRole("button", { name: "Publish", exact: true }).click();
    await expect.poll(() => saves.published.length).toBe(1);
    expect(saves.published[0]).toMatchObject({ revision_id: newer, published: true });
    await expect(said(page)).toHaveText("Published");
    // The next one goes over the revision this one made.
    await change(page, canvas, " Again.");
    await page.getByRole("button", { name: "Publish", exact: true }).click();
    await expect.poll(() => saves.published.at(-1)?.revision_id).toBe("0190a000-0000-7000-8000-0000000000b2");
  });

  test("leaving: saved first, and asked when that fails", async ({ page }) => {
    const { canvas, saves } = await open(page);
    saves.answers.push((route) => route.abort("connectionfailed"));
    await change(page, canvas, " Leaving.");
    await page.getByRole("link", { name: "Close the designer" }).click();
    const dialog = page.getByRole("dialog", { name: "Leave without saving?" });
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(part(canvas, "last")).toHaveText("See you soon. Leaving.");
    // The browser asks too when the window is closed.
    expect(await page.evaluate(() => !window.dispatchEvent(new Event("beforeunload", { cancelable: true })))).toBe(true);
    await page.keyboard.press("ControlOrMeta+s");
    await expect.poll(() => saves.drafts.length).toBe(1);
    await expect.poll(() => page.evaluate(() => window.dispatchEvent(new Event("beforeunload", { cancelable: true })))).toBe(true);
  });
});

for (const scheme of ["light", "dark"] as const) {
  test(`axe finds nothing: ${scheme}, a part selected, its menu, its text, the dialogs`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    const { canvas } = await open(page);
    const check = async (what: string) => {
      const report = await new AxeBuilder({ page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).analyze();
      expect(report.violations.map((violation) => `${violation.id}: ${violation.nodes.map((node) => node.target.join(" ")).join(", ")}`), what).toEqual([]);
    };
    await check("nothing selected");
    await part(canvas, "h1").click();
    await unfold(page, "Background");
    await page.getByRole("button", { name: "Add a gradient" }).click();
    await check("a part selected");
    await part(canvas, "h1").click();
    await page.keyboard.press("Shift+F10");
    await check("the menu");
    await page.getByRole("menuitem", { name: "Move to…" }).click();
    await check("Move to…");
    await page.keyboard.press("Escape");
    await part(canvas, "h1").dblclick();
    await check("editing");
    await page.keyboard.press("Escape");
    await structure(page);
    await check("the structure");
  });
}

test("from right to left, and at 200 % text, everything can be reached", async ({ page }) => {
  const { canvas } = await open(page, props(BAKERY, { item: { ...props().item, language: "ar" } }), "rtl");
  await part(canvas, "h1").click();
  // The arrows go the way the page is written.
  await page.keyboard.press("ArrowRight");
  expect(await chosen(page)).toBe("hero");
  await page.keyboard.press("ArrowLeft");
  expect(await chosen(page)).toBe("h1");
  const edge = await boxOf(canvas.getByRole("separator"));
  const box = await boxOf(part(canvas, "h1"));
  expect(Math.abs(edge.x + edge.width / 2 - box.x)).toBeLessThan(3);
  const report = await new AxeBuilder({ page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).analyze();
  expect(report.violations.map((violation) => violation.id)).toEqual([]);
  // 200 % of a 1440 px window is one of 720.
  await page.setViewportSize({ width: 720, height: 450 });
  const bringOut = (name: string) => page.getByRole("group", { name: "The selected part" }).getByRole("button", { name }).click();
  for (const [target, panel] of [[page.getByRole("button", { name: "Publish", exact: true })], [page.getByRole("button", { name: "Edit text" }), "Settings"], [page.getByRole("button", { name: "Keyboard shortcuts" })], [page.getByRole("tab", { name: "Structure" }), "Parts"]] as const) {
    if (panel !== undefined) {
      await bringOut(panel);
    }
    await target.scrollIntoViewIfNeeded();
    await expect(target).toBeInViewport();
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
});

test("the parts are the public page's own: pictures show, and nothing plays, opens or leads away", async ({ page, context }) => {
  const film = "0190a000-0000-7000-8000-0000000000fb";
  const base = props();
  const parts: DesignedPart[] = [
    { kind: "image", id: "pic", file: LOAF, alt: "A loaf", opens_large: true },
    { kind: "heading", id: "linked", level: 2, text: [{ text: "Our shop" }], link: { path: "/shop" } },
    { kind: "box", id: "card", link: { web: "https://example.org/" }, parts: [{ kind: "paragraph", id: "inside", text: [{ text: "All of this box is a link." }] }] },
    { kind: "button", id: "go", text: "Order", link: { path: "/order" }, icon: { name: "arrow-right" } },
    { kind: "notice", id: "note", tone: "warning", text: [{ text: "Closed on Sunday." }], closes: true },
    { kind: "video", id: "film", source: { file: film }, title: "Baking", plays_itself: true },
    { kind: "compare", id: "both", before: { file: LOAF, alt: "Dough", label: "Before" }, after: { file: LOAF, alt: "Bread", label: "After" } },
    { kind: "gallery", id: "many", opens_large: true, items: [{ id: "m1", file: LOAF, alt: "One" }, { id: "m2", file: LOAF, alt: "Two" }] },
  ];
  const design = { version: 1 as const, parts: { card: { styles: { self: { base: { background: [{ picture: { file: LOAF } }] } } } } } };
  const media = { ...base.canvas.files, [film]: { ...base.canvas.files[LOAF], id: film, filename: "baking.mp4", mime: "video/mp4", image: false, url: "/files/film" } } as DesignEditProps["canvas"]["files"];
  const errors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error" && /React|Content.Security/i.test(message.text())) {
      errors.push(message.text());
    }
  });
  const { canvas } = await open(page, props({ parts, design }, { canvas: { ...base.canvas, files: media } }));
  const loaded = (selector: string) => canvas.locator(selector).first().evaluate((node) => (node as HTMLImageElement).complete && (node as HTMLImageElement).naturalWidth);
  for (const selector of ['[data-part="pic"] img', ".part-behind img", '[data-part="many"] img']) {
    await canvas.locator(selector).first().scrollIntoViewIfNeeded();
    await expect.poll(() => loaded(selector), selector).toBe(240);
  }
  // The looks of the public page, and one sheet for them.
  await expect(part(canvas, "go")).toHaveCSS("display", "flex");
  expect(await canvas.locator('link[href*="parts-basic"]').count()).toBe(1);
  // Pressed anywhere, by any button of the mouse, a part is selected and that is all.
  for (const id of ["pic", "linked", "inside", "go", "note", "film", "both", "many"]) {
    await part(canvas, id).click();
    expect(await chosen(page), id).toBe(id);
    await part(canvas, id).click({ button: "middle" });
  }
  await part(canvas, "note").getByRole("button").click();
  // Its words are edited though the heading is a link, which a press then does not follow.
  await part(canvas, "linked").dblclick();
  await expect(canvas.getByRole("textbox")).toBeFocused();
  await page.keyboard.press("End");
  await page.keyboard.type(" is open");
  await canvas.getByRole("textbox").click();
  await page.keyboard.press("Escape");
  await expect(part(canvas, "linked")).toHaveText("Our shop is open");
  await part(canvas, "go").dblclick();
  await page.keyboard.press("End");
  await page.keyboard.type(" now");
  await page.keyboard.press("Enter");
  await expect(part(canvas, "go")).toHaveText("Order now");
  await expect(part(canvas, "go").locator("svg")).toBeAttached();
  await expect(part(canvas, "note")).toContainText("Closed on Sunday.");
  await expect(canvas.locator("dialog")).toHaveCount(0);
  expect(await canvas.locator("video").evaluate((video) => (video as HTMLVideoElement).paused)).toBe(true);
  expect(new URL(page.url()).pathname).toBe(PATH);
  expect(context.pages()).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("a large page: section 6.3, measured", async ({ page, browserName }) => {
  test.setTimeout(120_000);
  // 1,000 parts of eight kinds, drawn as on the public page: 40 boxes of 24, no two looks alike.
  const parts: DesignedPart[] = [];
  const looks: Record<string, object> = {};
  for (let box = 0; box < 40; box += 1) {
    const inside: DesignedPart[] = [];
    for (let index = 0; index < 24; index += 1) {
      const id = `p${box}-${index}`;
      const other: DesignedPart[] = [
        { kind: "heading", id, level: 3, text: [{ text: `Heading ${box}.${index}` }] },
        { kind: "image", id, file: LOAF, alt: "A loaf" },
        { kind: "button", id, text: `Button ${box}.${index}`, link: { path: "/shop" }, icon: { name: "arrow-right" } },
        { kind: "list", id, ordered: false, items: [[{ text: "Rye" }], [{ text: "Wheat" }]] },
        { kind: "notice", id, tone: "information", title: "Note", text: [{ text: `Something to know, ${box}.${index}.` }] },
        { kind: "separator", id },
      ];
      inside.push(index % 4 === 0 ? (other[index / 4] ?? { kind: "spacer", id }) : { kind: "paragraph", id, text: [{ text: `Some words of paragraph ${box}.${index}, long enough to be a line of text.` }] });
      looks[id] = { styles: { self: { base: { padding: [{ length: (box * 24 + index) * 10, unit: "px" }] }, at: { phone: { text_align: "centre" } } } } };
    }
    parts.push({ kind: "box", id: `box${box}`, parts: inside });
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  site.show(props({ parts, design: { version: 1, parts: looks } }));
  await answerSaves(page);
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator("iframe");
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  const opened = await page.evaluate(() => performance.now());
  await expect(canvas.locator('[data-part="p39-23"]')).toBeAttached();
  await expect(page.getByText("1,000 parts")).toBeVisible();

  /** The work of each event: its handler, React's drawing, style and layout. */
  const timed = (kind: "key" | "slider" | "drag") =>
    page.evaluate(async (what) => {
      const frame = document.querySelector("iframe");
      const view = frame?.contentWindow as (Window & typeof globalThis) | null | undefined;
      const doc = frame?.contentDocument;
      if (view === null || view === undefined || doc === null || doc === undefined) {
        throw new Error("no canvas");
      }
      const times: number[] = [];
      const nextFrame = () => new Promise((done) => requestAnimationFrame(done));
      const channel = new MessageChannel();
      /** Until React has drawn what the event changed — it does so after the handler — and the browser has laid it out. */
      const drawn = async () => {
        await new Promise((done) => {
          channel.port1.onmessage = done;
          channel.port2.postMessage(null);
        });
        return doc.body.offsetHeight;
      };
      if (what === "key") {
        const text = doc.querySelector<HTMLElement>(".composer__text");
        if (text === null) {
          throw new Error("no text is being edited");
        }
        for (let step = 0; step < 40; step += 1) {
          text.append("x");
          const start = performance.now();
          text.dispatchEvent(new view.InputEvent("input", { bubbles: true, inputType: "insertText", data: "x" }));
          await drawn();
          times.push(performance.now() - start);
          await nextFrame();
        }
      } else if (what === "slider") {
        const slider = document.querySelector<HTMLInputElement>('[data-property="padding"] input[type="range"]');
        if (slider === null) {
          throw new Error("no slider");
        }
        for (let step = 1; step <= 40; step += 1) {
          // As a person's change arrives: past the setter React puts on the element.
          Reflect.set(HTMLInputElement.prototype, "value", String(step), slider);
          const start = performance.now();
          slider.dispatchEvent(new Event("input", { bubbles: true }));
          await drawn();
          times.push(performance.now() - start);
          await nextFrame();
        }
      } else {
        // The work of a drag is asked for a frame at a time: what the editor asks is timed.
        const ask = view.requestAnimationFrame.bind(view);
        view.requestAnimationFrame = (work) =>
          ask((now) => {
            const start = performance.now();
            work(now);
            doc.body.getBoundingClientRect();
            times.push(performance.now() - start);
          });
        const pressed = doc.querySelector('[data-part="p0-1"]');
        const box = pressed?.getBoundingClientRect();
        if (pressed === null || box === undefined) {
          throw new Error("no part");
        }
        const at = (type: string, x: number, y: number, target: EventTarget) => target.dispatchEvent(new view.PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", button: type === "pointermove" ? -1 : 0, buttons: 1, clientX: x, clientY: y, isPrimary: true }));
        const page = doc.querySelector<HTMLElement>(".canvas-page");
        if (page === null) {
          throw new Error("no page");
        }
        // Events made by a script hold no pointer.
        page.setPointerCapture = () => undefined;
        at("pointerdown", box.left + 20, box.top + 5, pressed);
        const start = performance.now();
        at("pointermove", box.left + 40, box.top + 20, page);
        const begun = performance.now() - start;
        for (let step = 0; step < 40; step += 1) {
          at("pointermove", box.left + 40, box.top + 20 + step * 12, page);
          await nextFrame();
          await nextFrame();
        }
        at("pointerup", box.left + 40, box.top + 60, page);
        view.requestAnimationFrame = ask;
        times.sort((a, b) => a - b);
        return { median: times[Math.floor(times.length / 2)] ?? -1, high: times[Math.floor(times.length * 0.95)] ?? -1, count: times.length, begun };
      }
      times.sort((a, b) => a - b);
      return { median: times[Math.floor(times.length / 2)] ?? -1, high: times[Math.floor(times.length * 0.95)] ?? -1, count: times.length, begun: 0 };
    }, kind);

  await canvas.locator('[data-part="p0-0"]').dblclick();
  await expect(canvas.getByRole("textbox")).toBeFocused();
  const key = await timed("key");
  await page.keyboard.press("Escape");
  await unfold(page, "Space");
  const slider = await timed("slider");
  await expect(canvas.locator('[data-part="p0-0"]')).toHaveCSS("padding-top", "40px");
  const dragged = await timed("drag");
  expect(dragged.count).toBeGreaterThan(20);
  await expect(said(page)).toContainText("moved");
  const numbers = { opened: Math.round(opened), key, slider, drag: dragged };
  test.info().annotations.push({ type: "numbers", description: JSON.stringify(numbers) });
  console.log(browserName, JSON.stringify(numbers));
  expect(opened).toBeLessThan(1500);
  expect(key.median).toBeLessThan(16);
  expect(slider.median).toBeLessThan(16);
  expect(dragged.median).toBeLessThan(16);
});
