/**
 * The designer's settings in Chromium, Firefox and WebKit, under the production policy: every
 * control by keyboard, dragging as one step, contrast as it is drawn, axe with everything open in
 * light and dark, and the styles of the site. It brings its own server (`design-editor/site.ts`).
 */
import AxeBuilder from "@axe-core/playwright";
import type { FrameLocator, Locator, Page } from "@playwright/test";
import { TABLE } from "../src/design/compile/compile";
import { NO_SITE } from "../src/design/controls/surroundings";
import { BAKERY } from "../src/test/design";
import type { DesignEditProps, SiteStyles } from "../src/types/design";
import { answerLists, answerSaves, designSite, paste, PATH, props, type DesignSite, type Saves } from "./design-editor/site";
import { expect, test } from "./support";

const MAY = { design: true, overlay: true, site_styles: true, starters: true };
const SITE: SiteStyles = {
  ...NO_SITE,
  colours: [{ name: "moss", title: "Moss", colour: { hex: "#2f6f4f" } }],
  shared: [{ name: "card", title: "Card", styles: { base: { padding: [{ size: "l" }], radius: [{ size: "m" }] } } }],
};

let site: DesignSite;
test.beforeAll(async () => {
  site = await designSite();
});
test.afterAll(async () => {
  await site.close();
});

async function open(page: Page, given: DesignEditProps = props(BAKERY, { may: MAY, site_styles: SITE }), dir?: "ltr" | "rtl"): Promise<{ canvas: FrameLocator; saves: Saves }> {
  await page.setViewportSize({ width: 1440, height: 900 });
  site.show(given, dir);
  const saves = await answerSaves(page);
  await answerLists(page);
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return { canvas, saves };
}
const part = (canvas: FrameLocator, id: string) => canvas.locator(`[data-part="${id}"]`);
const settings = (page: Page) => page.getByRole("region", { name: "Settings of the selected part" });
const property = (page: Page, name: string) => settings(page).locator(`[data-property="${name}"]`);
const from = (page: Page, name: string) => property(page, name).locator(".design-property__from");

/** Every group open, and what is behind the second press too. */
async function unfoldAll(page: Page, region = settings(page)) {
  const closed = region.locator('.design-fold > h3 > button[aria-expanded="false"], .design-fold--small > button[aria-expanded="false"]');
  while ((await closed.count()) > 0) {
    await closed.first().click();
  }
}
async function check(page: Page, what: string) {
  const report = await new AxeBuilder({ page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).analyze();
  expect(report.violations.map((violation) => `${violation.id}: ${violation.nodes.map((node) => node.target.join(" ")).join(", ")}`), what).toEqual([]);
}

test("the Tab key goes through every control of every property, and nothing is passed over", async ({ page, browserName }) => {
  test.setTimeout(90_000);
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  await page.keyboard.press("Escape");
  await unfoldAll(page);
  // A box takes all but what only a picture does.
  const shown = await settings(page).locator("[data-property]").evaluateAll((all) => all.map((one) => one.getAttribute("data-property")));
  expect([...shown].sort()).toEqual(TABLE.properties.filter((one) => one.for.some((group) => ["box", "holder", "text"].includes(group))).map(({ name }) => name).sort());
  // Each stop is numbered; a group of radio buttons is one.
  const stops = await settings(page).evaluate((region) => {
    const groups = new Set<string>();
    const all = [...region.querySelectorAll<HTMLElement>("button, input, select, [tabindex='0']")].filter((one) => {
      if ((one as HTMLButtonElement).disabled || one.tabIndex < 0) {
        return false;
      }
      const radio = one instanceof HTMLInputElement && one.type === "radio" ? one.name : null;
      if (radio !== null && groups.has(radio)) {
        return false;
      }
      groups.add(radio ?? "");
      return true;
    });
    all.forEach((one, index) => {
      const group = one instanceof HTMLInputElement && one.type === "radio" ? one.closest("[role=radiogroup]") : one;
      group?.setAttribute("data-stop", String(index));
    });
    return all.length;
  });
  expect(stops).toBeGreaterThan(100);
  await settings(page).locator('[data-stop="0"]').focus();
  // Safari goes through buttons with Alt.
  const key = browserName === "webkit" ? "Alt+Tab" : "Tab";
  const reached = new Set<string>(["0"]);
  for (let step = 0; step < stops + 5; step += 1) {
    await page.keyboard.press(key);
    const at = await page.evaluate(() => document.activeElement?.closest("[data-stop]")?.getAttribute("data-stop") ?? null);
    if (at === null) {
      break;
    }
    reached.add(at);
  }
  const missed = await settings(page).evaluate((region, seen) => [...region.querySelectorAll("[data-stop]")].filter((one) => !seen.includes(one.getAttribute("data-stop") ?? "")).map((one) => one.outerHTML.slice(0, 160)), [...reached]);
  expect(missed).toEqual([]);
});

test("by keys alone: a colour, a choice, a slider, a number, and put back", async ({ page }) => {
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  // The canvas is asked what it draws when something changed, not over and over.
  // As the parts' stylesheet has it on public pages: 2.125rem at this width.
  await expect(property(page, "font_size").getByRole("spinbutton")).toHaveAttribute("placeholder", "34");
  // Problems are looked for on the canvas once more when everything is there.
  await page.waitForTimeout(3000);
  const asked = await canvas.locator("body").evaluate(async () => {
    const own = window.getComputedStyle.bind(window);
    let times = 0;
    window.getComputedStyle = (...given) => {
      times += 1;
      return own(...given);
    };
    await new Promise((done) => setTimeout(done, 600));
    window.getComputedStyle = own;
    return times;
  });
  expect(asked).toBe(0);
  const colour = property(page, "text_colour").getByRole("button", { name: /^Text colour:/ });
  await colour.focus();
  await page.keyboard.press("Enter");
  await property(page, "text_colour").getByRole("button", { name: "Accent", exact: true }).press("Enter");
  await expect(part(canvas, "h1")).toHaveCSS("color", "rgb(14, 90, 99)");
  await expect(from(page, "text_colour")).toContainText("Wide screen");
  await property(page, "text_colour").getByRole("button", { name: "Another colour" }).press("Enter");
  await property(page, "text_colour").getByRole("slider", { name: "Strength and brightness" }).press("Shift+ArrowUp");
  await expect(part(canvas, "h1")).not.toHaveCSS("color", "rgb(14, 90, 99)");

  await property(page, "text_align").getByRole("radio", { name: "Start" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(part(canvas, "h1")).toHaveCSS("text-align", "center");

  await property(page, "font_size").getByRole("slider").press("ArrowRight");
  await expect(part(canvas, "h1")).toHaveCSS("font-size", "35px");
  await property(page, "font_size").getByRole("spinbutton").fill("40");
  await expect(part(canvas, "h1")).toHaveCSS("font-size", "40px");
  await page.getByRole("button", { name: "Put Letter size back" }).press("Enter");
  await expect(part(canvas, "h1")).toHaveCSS("font-size", "34px");
  await expect(property(page, "font_size").getByRole("slider")).toBeFocused();
  await expect(page.getByTestId("design-said")).toHaveText("Letter size put back. Now: Theme");
});

test("dragging a slider or a colour, however slowly, is one step of undo", async ({ page }) => {
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  const slide = async (target: ReturnType<Page["locator"]>, points: [number, number][]) => {
    const box = await target.boundingBox();
    if (box === null) {
      throw new Error("it is not drawn");
    }
    const at = ([x, y]: [number, number]) => [box.x + box.width * x, box.y + box.height * y] as const;
    await page.mouse.move(...at(points[0]!));
    await page.mouse.down();
    for (const point of points.slice(1)) {
      await page.mouse.move(...at(point), { steps: 4 });
      // Longer than changes of one setting wait for one another.
      await page.waitForTimeout(900);
    }
    await page.mouse.up();
  };
  const size = () => part(canvas, "h1").evaluate((node) => getComputedStyle(node).fontSize);
  const slider = property(page, "font_size").getByRole("slider");
  await slide(slider, [[0.15, 0.5], [0.4, 0.5], [0.6, 0.5]]);
  const first = await size();
  expect(Number.parseFloat(first)).toBeGreaterThan(50);
  // Another drag is another step.
  await slide(slider, [[0.6, 0.5], [0.8, 0.5]]);
  expect(await size()).not.toBe(first);
  await page.getByRole("button", { name: /^Undo:/ }).click();
  expect(await size()).toBe(first);
  await page.getByRole("button", { name: /^Undo:/ }).click();
  expect(await size()).toBe("34px");
  await expect(page.getByRole("button", { name: "Undo", exact: true })).toBeDisabled();

  await property(page, "text_colour").getByRole("button", { name: /^Text colour:/ }).click();
  await property(page, "text_colour").getByRole("button", { name: "Another colour" }).click();
  const before = await part(canvas, "h1").evaluate((node) => getComputedStyle(node).color);
  await slide(settings(page).locator(".design-colour-field"), [[0.3, 0.3], [0.5, 0.5], [0.9, 0.2]]);
  await expect(part(canvas, "h1")).not.toHaveCSS("color", before);
  await page.getByRole("button", { name: /^Undo:/ }).click();
  await expect(part(canvas, "h1")).toHaveCSS("color", before);
  await expect(page.getByRole("button", { name: "Undo", exact: true })).toBeDisabled();
});

test("each screen and state has its own, and says whose it shows", async ({ page }) => {
  const { canvas, saves } = await open(page);
  await part(canvas, "h1").click();
  await property(page, "font_size").getByRole("spinbutton").fill("40");
  await page.getByRole("button", { name: "Tablet" }).click();
  await expect(from(page, "font_size")).toHaveText("Value: From Wide screen");
  await property(page, "font_size").getByRole("spinbutton").fill("30");
  await page.getByRole("button", { name: "Phone" }).click();
  await expect(from(page, "font_size")).toHaveText("Value: From Tablet");
  await expect(part(canvas, "h1")).toHaveCSS("font-size", "30px");
  await settings(page).getByRole("combobox", { name: "When" }).selectOption("hover");
  await property(page, "text_colour").getByRole("button", { name: /^Text colour:/ }).click();
  await property(page, "text_colour").getByRole("button", { name: "Links", exact: true }).click();
  await expect(from(page, "text_colour")).toHaveText("Set for Phone · Pointed at");
  await part(canvas, "h1").hover();
  await expect(part(canvas, "h1")).toHaveCSS("color", "rgb(11, 93, 143)");
  await page.keyboard.press("ControlOrMeta+s");
  await expect.poll(() => saves.drafts.at(-1)?.value.design).toMatchObject({ parts: { h1: { styles: { self: { base: { font_size: { length: 40_000 } }, at: { tablet: { font_size: { length: 30_000 } } }, hover: { at: { phone: { text_colour: { token: "link" } } } } } } } } });
});

test("the note about contrast is in sight and moves no control when it comes", async ({ page }) => {
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  await unfoldAll(page);
  const places = () => settings(page).evaluate((panel) => [...panel.querySelectorAll("[data-property]")].map((one) => Math.round(one.getBoundingClientRect().top)));
  const note = settings(page).getByText(/^Hard to read/);
  const colour = property(page, "text_colour");
  await colour.getByRole("button", { name: /^Text colour:/ }).click();
  await colour.getByRole("button", { name: "Another colour" }).click();
  // The chooser grows when it is first used; that is the reader's own press, not the note.
  await colour.getByRole("button", { name: "Text", exact: true }).press("Enter");
  await expect(from(page, "text_colour")).not.toHaveText("Value: Theme");
  const before = await places();
  await expect(note).toHaveCount(0);
  await colour.getByRole("button", { name: "Page", exact: true }).press("Enter");
  await expect(note).toBeInViewport({ ratio: 1 });
  expect(await places()).toEqual(before);
});

test("contrast is judged on what is drawn: the theme's page, a box, a gradient", async ({ page }) => {
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  const warning = settings(page).getByText(/^Hard to read/);
  await expect(from(page, "text_colour")).toHaveText("Value: Theme");
  await expect(warning).toHaveCount(0);
  const choose = async (name: string, colour: string) => {
    const toggle = property(page, name).getByRole("button", { expanded: false }).first();
    if (await toggle.isVisible()) {
      await toggle.click();
    }
    await property(page, name).getByRole("button", { name: colour, exact: true }).click();
  };
  await choose("text_colour", "Page");
  // The page's own colour on the box's surface, two steps up.
  await expect(warning).toContainText("1.");
  await part(canvas, "h1").click();
  await page.keyboard.press("Escape");
  await choose("background", "Accent");
  await part(canvas, "h1").click();
  await expect(from(page, "text_colour")).toContainText("Wide screen");
  await expect(warning).toHaveCount(0);
});

test("named sizes and site colours are drawn, before and after a change of the site", async ({ page }) => {
  const { canvas } = await open(page);
  const saved: { value: SiteStyles; before: SiteStyles }[] = [];
  await page.route("**/admin/design/site-styles", async (route) => {
    saved.push(route.request().postDataJSON() as (typeof saved)[number]);
    await route.fulfill({ json: { saved_at: new Date().toISOString() } });
  });
  await part(canvas, "h1").click();
  await page.keyboard.press("Escape");
  await property(page, "padding").getByRole("combobox").selectOption({ label: "Large" });
  await expect(part(canvas, "hero")).toHaveCSS("padding-top", "24px");
  await property(page, "background").getByRole("button", { name: /^Background:/ }).click();
  await property(page, "background").getByRole("button", { name: "Moss" }).click();
  await expect(part(canvas, "hero")).toHaveCSS("background-color", "rgb(47, 111, 79)");

  await page.getByRole("tab", { name: "Site styles" }).click();
  await page.getByRole("button", { name: /^Site colours/ }).click();
  await page.getByRole("button", { name: "Change the colour of Moss" }).click();
  const panel = page.getByRole("region", { name: "Parts and structure" });
  await panel.getByRole("textbox", { name: "Code" }).fill("#102030");
  await expect(part(canvas, "hero")).toHaveCSS("background-color", "rgb(16, 32, 48)");
  // The page's undo leaves the site alone, and the other way round.
  await panel.getByRole("button", { name: "Undo in site styles" }).click();
  await expect(part(canvas, "hero")).toHaveCSS("background-color", "rgb(47, 111, 79)");
  await panel.getByRole("button", { name: "Redo in site styles" }).click();
  // Leaving asks first.
  await page.getByRole("link", { name: "Close the designer" }).click();
  const dialog = page.getByRole("dialog", { name: "Leave without saving the site styles?" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await panel.getByRole("button", { name: "Save for the whole site" }).click();
  await expect(panel.getByRole("button", { name: "Save for the whole site" })).toBeDisabled();
  expect(saved).toHaveLength(1);
  expect(saved[0]?.before.colours[0]?.colour.hex).toBe("#2f6f4f");
  expect(saved[0]?.value.colours[0]?.colour.hex).toBe("#102030");
});

for (const scheme of ["light", "dark"] as const) {
  test(`axe finds nothing with everything open: ${scheme}`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.emulateMedia({ colorScheme: scheme });
    const { canvas } = await open(page);
    await part(canvas, "h1").click();
    // A warning, a colour and a gradient open.
    await property(page, "text_colour").getByRole("button", { name: /^Text colour:/ }).click();
    await property(page, "text_colour").getByRole("button", { name: "Page", exact: true }).click();
    await property(page, "text_colour").getByRole("button", { name: "Another colour" }).click();
    await expect(settings(page).getByText(/^Hard to read/)).toBeVisible();
    await unfoldAll(page);
    await page.getByRole("button", { name: "Add a gradient" }).click();
    await page.getByRole("button", { name: "Add a picture" }).click();
    for (const name of ["filter", "transform", "text_shadow"]) {
      await property(page, name).getByRole("button", { name: /^Add/ }).click();
    }
    await property(page, "padding").getByRole("button", { name: "Inner space: each side on its own" }).click();
    await property(page, "margin").getByRole("combobox").selectOption("between");
    await property(page, "shadow").getByRole("combobox").selectOption("own");
    await check(page, "every setting of a heading");
    await page.getByRole("button", { name: "Phone" }).click();
    await settings(page).getByRole("combobox", { name: "When" }).selectOption("focus");
    await check(page, "a state on a phone");
    await part(canvas, "pic").click();
    await check(page, "a picture");
    for (const tab of ["Content", "More"]) {
      await settings(page).getByRole("tab", { name: tab }).click();
      await check(page, tab);
    }
    await page.getByRole("tab", { name: "Site styles" }).click();
    const panel = page.getByRole("region", { name: "Parts and structure" });
    await unfoldAll(page, panel);
    await panel.getByRole("button", { name: "Change the colour of Moss" }).click();
    await panel.getByRole("button", { name: "Change the look of Card" }).click();
    await check(page, "the site's styles");
  });
}

test("on a small laptop, from right to left and with large text, nothing is cut off", async ({ page }) => {
  const { canvas } = await open(page, props(BAKERY, { may: MAY, site_styles: SITE, item: { ...props().item, language: "ar" } }), "rtl");
  await part(canvas, "h1").click();
  await page.keyboard.press("Escape");
  await property(page, "padding").getByRole("button", { name: "Inner space: each side on its own" }).click();
  // The page is written from the right: its start is there.
  await property(page, "padding").getByRole("spinbutton", { name: "Right" }).fill("50");
  await expect(part(canvas, "hero")).toHaveCSS("padding-right", "50px");
  await unfoldAll(page);
  const wide = () => settings(page).evaluate((region) => region.scrollWidth - region.clientWidth);
  expect(await wide()).toBeLessThanOrEqual(0);
  for (const size of [{ width: 1024, height: 768 }, { width: 720, height: 450 }]) {
    await page.setViewportSize(size);
    if (size.width < 896) {
      // One panel is open at a time there, and none at first.
      await page.getByRole("group", { name: "The selected part" }).getByRole("button", { name: "Settings" }).click();
    }
    expect(await wide()).toBeLessThanOrEqual(0);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    const field = property(page, "speed").getByRole("slider").first();
    await field.scrollIntoViewIfNeeded();
    await expect(field).toBeInViewport();
  }
});

test("beside the tools: words a problem asks for, two kinds of undo, a pasted look, a hidden part", async ({ page }) => {
  const words = { ...BAKERY, parts: BAKERY.parts.map((one) => (one.kind === "image" ? { ...one, alt: "" } : one)) };
  const { canvas } = await open(page, props(words, { may: MAY, site_styles: SITE }));
  // A problem brings out the field that puts it right, and goes once it is.
  await page.getByRole("button", { name: /^Problems: / }).click();
  const problem = page.getByRole("button", { name: /no words for people who cannot see it/ });
  await problem.click();
  const alt = settings(page).locator('[data-field="alt"] input');
  await expect(alt).toBeFocused();
  await page.keyboard.type("Loaves on a shelf");
  await expect(problem).toHaveCount(0);
  await page.getByRole("button", { name: "Close Problems" }).click();

  // Undo by keys: the site's in its panel, the page's everywhere else.
  await part(canvas, "h1").click();
  await settings(page).getByRole("tab", { name: "Style" }).click();
  await property(page, "text_align").getByRole("radio", { name: "Centred" }).press("Space");
  await page.getByRole("tab", { name: "Site styles" }).click();
  const left = page.getByRole("region", { name: "Parts and structure" });
  await left.getByRole("button", { name: /^Site colours/ }).click();
  await left.getByRole("button", { name: "Add a site colour" }).click();
  await expect(left.getByRole("button", { name: /^Change the colour of/ })).toHaveCount(2);
  await left.getByRole("button", { name: "Add a site colour" }).press("ControlOrMeta+z");
  await expect(left.getByRole("button", { name: /^Change the colour of/ })).toHaveCount(1);
  await expect(part(canvas, "h1")).toHaveCSS("text-align", "center");
  await left.getByRole("button", { name: "Add a site colour" }).press("ControlOrMeta+z");
  await expect(part(canvas, "h1")).toHaveCSS("text-align", "center");
  await property(page, "text_align").getByRole("radio", { name: "Centred" }).press("ControlOrMeta+z");
  await expect(part(canvas, "h1")).not.toHaveCSS("text-align", "center");
  await property(page, "text_align").getByRole("radio", { name: "Centred" }).press("Space");

  // A look that is pasted is in the settings at once.
  const look = JSON.stringify({ corlith: "look", version: 1, site: "https://elsewhere.example", look: { styles: { self: { base: { font_size: { length: 33_000, unit: "px" } } } } } });
  await part(canvas, "p1").click();
  await paste(page, { "text/plain": look });
  await expect(property(page, "font_size").getByRole("spinbutton")).toHaveValue("33");
  await expect(from(page, "font_size")).toHaveText("Set for Wide screen");

  // Hidden while editing is no look: its settings say what visitors see.
  await canvas.locator(".canvas-focus").press("h");
  await expect(part(canvas, "p1")).toHaveCSS("opacity", "0.2");
  await settings(page).getByRole("button", { name: "Effects" }).click();
  await expect(property(page, "opacity").getByRole("spinbutton")).toHaveAttribute("placeholder", "100");
  await expect(from(page, "opacity")).toHaveText("Value: Theme");
});

test("at 1024 wide everything in the top bar is there and none of it covers another", async ({ page }) => {
  await open(page);
  await page.setViewportSize({ width: 1024, height: 768 });
  const covered = await page.locator('[data-region="bar"]').evaluate((bar) => {
    const all = [...bar.querySelectorAll<HTMLElement>("a, button")].filter((one) => one.getClientRects().length > 0).map((one) => ({ name: one.getAttribute("aria-label") ?? one.textContent, box: one.getBoundingClientRect() }));
    return all.flatMap((one, index) => [
      ...(one.box.left < 0 || one.box.right > window.innerWidth ? [`${one.name} is cut off`] : []),
      ...all.slice(index + 1).filter(({ box }) => box.left < one.box.right - 1 && box.right > one.box.left + 1 && box.top < one.box.bottom - 1 && box.bottom > one.box.top + 1).map(({ name }) => `${one.name} covers ${name}`),
    ]);
  });
  expect(covered).toEqual([]);
});

/** Go to `target` and press it, with keys alone. */
async function press(target: Locator) {
  await target.focus();
  await expect(target).toBeFocused();
  await target.press("Enter");
}

test("a gallery is asked for its pictures, and put in order, by keys alone", async ({ page }) => {
  const { canvas, saves } = await open(page);
  await part(canvas, "last").click();
  await press(page.getByRole("list", { name: "Parts to add" }).getByRole("button", { name: "Gallery", exact: true }));
  const ask = page.getByRole("dialog", { name: "New: Gallery" });
  await press(ask.getByRole("button", { name: "Add to the page" }));
  await expect(ask.getByRole("alert")).toHaveText("Still needed: Pictures");
  await press(ask.getByRole("button", { name: "Add pictures" }));
  const library = page.getByRole("dialog", { name: "Add pictures" });
  await press(library.getByRole("button", { name: "old.jpg" }));
  await press(library.getByRole("button", { name: "bread.jpg" }));
  // Escape closes the library alone; what was asked for stays open.
  await page.keyboard.press("Escape");
  await expect(library).toBeHidden();
  await expect(ask).toBeVisible();
  await press(ask.getByRole("button", { name: "Add pictures" }));
  await press(library.getByRole("button", { name: "old.jpg" }));
  await press(library.getByRole("button", { name: "bread.jpg" }));
  await press(library.getByRole("button", { name: /^Add the chosen/ }));
  await ask.getByRole("textbox", { name: "What it shows" }).first().fill("The old oven");
  await ask.getByRole("textbox", { name: "What it shows" }).last().fill("A loaf");
  await press(ask.getByRole("button", { name: "Add to the page" }));
  await expect(ask).toBeHidden();
  await settings(page).getByRole("tab", { name: "Content" }).click();
  await press(settings(page).getByRole("button", { name: "Move The old oven down" }));
  await expect(settings(page).getByRole("button", { name: "Move The old oven up" })).toBeFocused();
  await expect.poll(() => saves.drafts.at(-1)?.value.parts.at(-1)).toMatchObject({ kind: "gallery", items: [{ alt: "A loaf" }, { alt: "The old oven" }] });
});

test("several parts get one look in one step, and a box around them", async ({ page }) => {
  const { canvas } = await open(page);
  await part(canvas, "h1").click();
  await part(canvas, "p1").click({ modifiers: ["Shift"] });
  await expect(settings(page).getByRole("heading", { name: "2 parts" })).toBeVisible();
  const slider = property(page, "font_size").getByRole("slider");
  await slider.focus();
  await page.keyboard.press("End");
  const sizes = () => canvas.locator("[data-part=h1], [data-part=p1]").evaluateAll((all) => all.map((one) => getComputedStyle(one).fontSize));
  await expect.poll(async () => new Set(await sizes()).size).toBe(1);
  await page.getByRole("button", { name: "Undo: look of several parts" }).click();
  await expect.poll(async () => new Set(await sizes()).size).toBe(2);
  await press(settings(page).getByRole("button", { name: "Wrap in a box" }));
  await expect(canvas.locator("[data-part=hero] > [data-part] > [data-part=h1] ~ [data-part=p1]")).toBeVisible();
  await expect(settings(page).getByRole("heading", { name: "Box" })).toBeVisible();
});

for (const scheme of ["light", "dark"] as const) {
  test(`axe finds nothing where things are chosen: ${scheme}`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.emulateMedia({ colorScheme: scheme });
    const { canvas } = await open(page);
    const list = page.getByRole("list", { name: "Parts to add" });
    for (const name of ["Map", "Picture comparison", "Video", "Icon", "Menu"]) {
      await list.getByRole("button", { name, exact: true }).click();
      const ask = page.getByRole("dialog", { name: `New: ${name}` });
      if (name === "Map") {
        // The note about a paste floats over the page; a help text must not.
        await expect(ask.getByText(/^In degrees/)).toHaveCSS("position", "static");
      }
      if (name === "Icon") {
        await ask.getByRole("button", { name: "Icon: Star" }).click();
      }
      if (name === "Menu") {
        await expect(ask.getByRole("combobox", { name: "Menu" })).toBeVisible();
      }
      await check(page, name);
      await ask.getByRole("button", { name: "Cancel" }).click();
    }
    await part(canvas, "pic").click();
    await settings(page).getByRole("tab", { name: "Content" }).click();
    await settings(page).getByRole("button", { name: "Choose another" }).click();
    await expect(page.getByRole("button", { name: "old.jpg" })).toBeVisible();
    await check(page, "the library");
    await page.getByRole("button", { name: "Cancel" }).click();
    await part(canvas, "h1").click();
    await part(canvas, "p1").click({ modifiers: ["Shift"] });
    await unfoldAll(page);
    await check(page, "several parts");
  });
}
