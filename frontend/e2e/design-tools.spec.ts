/**
 * The Page Designer's tools in Chromium, Firefox and WebKit: adding, the structure, the clipboard
 * with what people really paste, finding, history and versions, problems and preferences. Its
 * server is `design-editor/site.ts`; the saved versions, which the site does not serve yet, are
 * answered here as `src/design/history/revisions.ts` expects them.
 */
import AxeBuilder from "@axe-core/playwright";
import type { FrameLocator, Page } from "@playwright/test";
import { BAKERY } from "../src/test/design";
import type { DesignedComposition, DesignEditProps } from "../src/types/design";
import { answerSaves, designSite, PATH, props, type DesignSite, paste } from "./design-editor/site";
import { expect, test } from "./support";

let site: DesignSite;
test.beforeAll(async () => {
  site = await designSite();
});
test.afterAll(async () => {
  await site.close();
});

/** An older version: other words, no columns, the last text first, and a list that is gone since. */
const EARLIER: DesignedComposition = {
  parts: [
    { kind: "paragraph", id: "last", text: [{ text: "See you soon." }] },
    { ...BAKERY.parts[0], parts: [{ kind: "heading", id: "h1", level: 2, text: [{ text: "Bread and cakes" }] }, { kind: "button", id: "b1", text: "See the shop", link: { path: "/shop" } }] } as DesignedComposition["parts"][number],
    { kind: "list", id: "gone", ordered: false, items: [[{ text: "Rye" }], [{ text: "Wheat" }]] },
    BAKERY.parts[3]!,
  ],
  design: BAKERY.design,
};
/** A page with something wrong of several kinds. */
const TROUBLED: DesignedComposition = {
  parts: [
    { kind: "box", id: "dark", parts: [{ kind: "heading", id: "h", level: 3, text: [{ text: "Our bread" }] }, { kind: "paragraph", id: "faint", text: [{ text: "Hard to read." }] }] },
    { kind: "image", id: "pic", file: "0190a000-0000-7000-8000-0000000000aa", alt: "" },
    { kind: "button", id: "go", text: "Order" },
    { kind: "box", id: "empty", parts: [] },
  ],
  design: { version: 1, parts: { dark: { styles: { self: { base: { background: [{ colour: { hex: "#777777" } }], padding: [{ length: 32000, unit: "px" }] } } } }, faint: { styles: { self: { base: { text_colour: { hex: "#8a8a8a" } } } } } } },
};

async function open(page: Page, given: DesignEditProps = props(), dir?: "ltr" | "rtl"): Promise<FrameLocator> {
  await page.setViewportSize({ width: 1440, height: 900 });
  site.show(given, dir);
  await answerSaves(page);
  await page.route(`**${PATH}/revisions**`, async (route) => {
    await route.fulfill({
      json: route.request().url().includes("/revisions/")
        ? { value: EARLIER, followed: null }
        : {
            revisions: [
              { id: "r3", created_at: "2026-12-20T15:30:00Z", author: "Ada", message: "Opening hours", current: true, pending: false },
              { id: "r2", created_at: "2026-12-12T09:05:00Z", author: "Grace", message: "", current: false, pending: false },
            ],
          },
    });
  });
  await page.route("**/admin/references?**", (route) => route.fulfill({ json: { items: [{ id: "c1", title: "Opening hours", subtype: "page", published: true }] } }));
  await page.goto(site.origin + PATH);
  const canvas = page.frameLocator('iframe[title="Page canvas"]');
  await expect(canvas.locator(".canvas-focus")).toBeAttached();
  await expect.poll(() => canvas.locator(".corlith-site").evaluate((node) => getComputedStyle(node).getPropertyValue("--corlith-accent").trim())).not.toBe("");
  return canvas;
}

const part = (canvas: FrameLocator, id: string) => canvas.locator(`[data-part="${id}"]`);
const row = (page: Page, id: string) => page.locator(`#design-row-${id}`);
const said = (page: Page) => page.getByTestId("design-said");
const ids = (page: Page) => page.evaluate(() => [...(document.querySelector<HTMLIFrameElement>('iframe[title="Page canvas"]')?.contentDocument?.querySelectorAll("[data-part]") ?? [])].map((one) => one.getAttribute("data-part")));

test("parts are copied, cut and pasted with the browser's own keys", async ({ page }) => {
  const canvas = await open(page);
  await part(canvas, "h1").click();
  await page.keyboard.press("ControlOrMeta+c");
  await expect(said(page)).toHaveText("Heading copied");
  await part(canvas, "last").click();
  await page.keyboard.press("ControlOrMeta+v");
  await expect(said(page)).toContainText("Heading pasted after Paragraph");
  expect(await ids(page)).toHaveLength(13);
  await page.keyboard.press("ControlOrMeta+x");
  await expect(said(page)).toHaveText("Heading cut");
  expect(await ids(page)).toHaveLength(12);
  await page.keyboard.press("ControlOrMeta+z");
  expect(await ids(page)).toHaveLength(13);
});

test("what is pasted from elsewhere is read, never run, and what is left out is shown", async ({ page }) => {
  const alarms: string[] = [];
  page.on("dialog", (dialog) => { alarms.push(dialog.message()); void dialog.dismiss(); });
  const outside: string[] = [];
  page.on("request", (request) => { if (!request.url().startsWith(site.origin)) { outside.push(request.url()); } });
  const canvas = await open(page);
  await part(canvas, "last").click();
  const evil = [
    "<img src='https://evil.example/pixel.png' onerror=alert(1)>",
    "<svg onload=alert(1)><script>alert(1)</script></svg>",
    "<math><mtext><table><mglyph><style><!--</style><img title='--&gt;&lt;img src=1 onerror=alert(1)&gt;'>",
    "<iframe srcdoc='<script>parent.alert(1)</script>'></iframe><link rel=stylesheet href='https://evil.example/x.css'><style>@import 'https://evil.example/y.css'</style>",
    "<form action='https://evil.example'><input name=childNodes></form><a href='javascript:alert(1)'>press</a><span style='display:none'>secret</span>",
  ].join("");
  await paste(page, { "text/plain": "x", "text/html": `<h2>Clean</h2>${evil}` });
  const note = page.getByRole("group", { name: "What was pasted" });
  await expect(note).toContainText("Left out:");
  await note.getByRole("button", { name: "Keep headings, lists, bold and links" }).click();
  await expect(canvas.getByRole("heading", { name: "Clean" })).toBeVisible();
  const markup = await canvas.locator(".composition").innerHTML();
  expect(markup).not.toMatch(/evil|onerror|onload|javascript:|secret|<script|<style|<form/);
  // Depth and size: the page stays usable.
  await paste(page, { "text/plain": "x", "text/html": `${"<div><b>".repeat(5000)}deep` });
  await paste(page, { "text/plain": "x", "text/html": "<p>a</p>".repeat(3000) });
  await expect(said(page)).toContainText("A page can have at most 1,000 parts.");
  expect(alarms).toEqual([]);
  expect(outside).toEqual([]);
});

test("the add list: the common parts first, found by other names, favourites kept", async ({ page }) => {
  const canvas = await open(page);
  const list = page.getByRole("list", { name: "Parts to add" });
  await expect(list.locator(".design-add__part").first()).toHaveText("Heading");
  await part(canvas, "last").click();
  await page.getByRole("searchbox", { name: "Find a part" }).fill("carousel");
  await expect(list.locator(".design-add__part")).toHaveText(["Slides"]);
  await page.keyboard.press("Enter");
  await expect(said(page)).toContainText("Slides added after Paragraph");
  await list.getByRole("button", { name: "Heading", exact: true }).focus();
  await page.keyboard.press("ArrowDown");
  await expect(list.getByRole("button", { name: "Picture", exact: true })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await page.reload();
  await expect(page.getByRole("list", { name: "Favourites" }).locator(".design-add__part")).toHaveText(["Button"]);
});

test("the structure by keys alone: rename, hide, move", async ({ page }) => {
  const canvas = await open(page);
  await page.getByRole("tab", { name: "Add" }).focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("F6");
  await page.keyboard.press("Shift+F6");
  const tree = page.getByRole("tree", { name: "Structure" });
  await expect(tree).toBeFocused();
  await page.keyboard.press("End");
  await page.keyboard.press("F2");
  await page.keyboard.type("Goodbye");
  await page.keyboard.press("Enter");
  await expect(row(page, "last")).toContainText("Goodbye");
  await expect(tree).toBeFocused();
  await page.keyboard.press("h");
  await expect(part(canvas, "last")).toHaveCSS("opacity", "0.2");
  await expect(page.getByText("1 part is hidden here; visitors still see it.")).toBeVisible();
  await page.keyboard.press("h");
  await expect(part(canvas, "last")).toHaveCSS("opacity", "1");
  await page.keyboard.press("Alt+ArrowUp");
  expect((await ids(page)).slice(-2)).toEqual(["last", "pic"]);
});

test("the finder: any part, command, part to add or page", async ({ page }) => {
  await open(page);
  await page.keyboard.press("F6");
  await page.keyboard.press("ControlOrMeta+k");
  const field = page.getByRole("combobox", { name: "Find a part, a command or a page" });
  await expect(field).toBeFocused();
  await field.fill("apple");
  await expect(page.getByRole("listbox").getByRole("option")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await expect(said(page)).toContainText("Apple, three euros.");
  await page.getByRole("button", { name: "Find anything" }).click();
  await field.fill("opening");
  await expect(page.getByRole("listbox").getByRole("option", { name: /Opening hours/ })).toBeVisible();
  await field.fill("history");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "History" })).toBeFocused();
});

test("two versions are compared, and one is brought back without losing the present work", async ({ page }) => {
  const canvas = await open(page);
  await part(canvas, "pic").click();
  await page.keyboard.press("Delete");
  const present = await ids(page);
  await page.getByRole("button", { name: "History" }).click();
  await page.getByRole("button", { name: /Grace/ }).click();
  await expect(page.getByText(/^\d+ differences$/)).toBeVisible();
  const older = page.frameLocator('iframe[title^="Version of"]');
  await expect(older.getByRole("heading", { name: "Bread and cakes" })).toBeVisible();
  await expect(part(older, "h1")).toHaveCSS("outline-style", "solid");
  await expect(part(older, "hero")).toHaveCSS("padding-top", "32px");
  await page.getByRole("button", { name: /List.*removed/ }).click();
  await expect(part(older, "gone")).toBeInViewport();
  // A part only the present work has brings that side out.
  await page.getByRole("button", { name: /Columns.*added/ }).click();
  await expect(page.getByRole("radio", { name: "Your present work" })).toBeChecked();
  await page.getByLabel("Compare with").selectOption({ index: 1 });
  await expect(page.getByText("No differences")).toBeVisible();
  await page.getByLabel("Compare with").selectOption({ index: 0 });
  await page.getByRole("button", { name: "Bring this version back" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Bring this version back" }).click();
  await expect(said(page)).toContainText("Undo brings your work back.");
  expect(await ids(page)).toEqual(["last", "hero", "h1", "b1", "gone", "pic"]);
  await page.getByRole("button", { name: /^Undo: bring back/ }).click();
  expect(await ids(page)).toEqual(present);
});

test("problems are found as the page is drawn, and each leads to its part", async ({ page }) => {
  const canvas = await open(page, props(TROUBLED));
  await page.getByRole("button", { name: "Problems: 5" }).click();
  const settings = page.getByRole("region", { name: "Settings of the selected part" });
  const places = [
    [/contrast is [\d.]+ to 1/, "faint", settings.getByRole("button", { name: /^Text colour/ })],
    [/no words for people who cannot see it/, "pic", settings.locator('[data-field="alt"] input')],
    [/leads nowhere/, "go", settings.getByRole("combobox", { name: "Leads to" })],
    [/first heading of the page has level 3/, "h", settings.locator('[data-field="level"] select')],
    // An empty box is put right on the page itself.
    [/nothing in this part/, "empty", canvas.locator(".canvas-focus")],
  ] as const;
  for (const [name, id, place] of places) {
    await page.getByRole("button", { name }).click();
    await expect(canvas.locator(`[data-ring="${id}"]`)).toBeAttached();
    await expect(place).toBeFocused();
  }
  // Put right, it goes by itself.
  await page.keyboard.press("Delete");
  await expect(page.getByRole("button", { name: "Problems: 4" })).toBeVisible();
});

test("preferences: the editor dark while the page keeps its own colours", async ({ page }) => {
  const canvas = await open(page);
  const ground = () => canvas.locator("body").evaluate((body) => getComputedStyle(body).backgroundColor + String(matchMedia("(prefers-color-scheme: dark)").matches));
  const before = await ground();
  await page.getByRole("button", { name: "Preferences" }).click();
  await page.getByRole("radio", { name: "Dark" }).check();
  await page.getByRole("radio", { name: "After the page" }).check();
  await page.keyboard.press("Escape");
  await expect(page.locator(".design")).toHaveCSS("background-color", "rgb(21, 24, 28)");
  expect(await ground()).toBe(before);
  const [panel, frame] = [await page.locator("#design-left").boundingBox(), await page.locator(".design__page").boundingBox()];
  expect(panel!.x).toBeGreaterThan(frame!.x);
  await page.reload();
  await expect(page.locator(".design")).toHaveCSS("background-color", "rgb(21, 24, 28)");
});

for (const scheme of ["light", "dark"] as const) {
  test(`axe finds nothing in the tools: ${scheme}`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.emulateMedia({ colorScheme: scheme });
    const canvas = await open(page, props(TROUBLED));
    const check = async (what: string) => {
      const report = await new AxeBuilder({ page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).exclude('iframe[title="Page canvas"]').exclude('iframe[title^="Version of"]').analyze();
      expect(report.violations.map((violation) => `${violation.id}: ${violation.nodes.map((node) => node.target.join(" ")).join(", ")}`), what).toEqual([]);
    };
    await check("the add list");
    await page.getByRole("searchbox", { name: "Find a part" }).fill("te");
    await check("parts found");
    await page.getByRole("tab", { name: "Structure" }).click();
    await part(canvas, "go").click();
    await page.keyboard.press("h");
    await page.keyboard.press("Shift+F10");
    await page.getByRole("menuitem", { name: "Rename" }).click();
    await check("renaming, with a hidden part");
    await page.keyboard.press("Enter");
    await page.getByRole("button", { name: /^Problems/ }).click();
    await check("problems");
    await page.getByRole("button", { name: "History" }).click();
    await expect(page.getByRole("button", { name: /Grace/ })).toBeVisible();
    await check("history");
    await page.getByRole("button", { name: /Grace/ }).click();
    await expect(page.getByText(/differences$/)).toBeVisible();
    await check("comparing");
    await page.getByRole("button", { name: "Close History" }).click();
    await paste(page, { "text/plain": "a", "text/html": "<h2>a</h2><script>1</script>" });
    await check("the note of a paste");
    await page.getByRole("button", { name: "Find anything" }).click();
    await page.getByRole("combobox", { name: "Find a part, a command or a page" }).fill("he");
    await check("the finder");
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "Preferences" }).click();
    await check("preferences");
    await page.keyboard.press("Escape");
    await page.getByRole("tab", { name: "Add" }).click();
    await page.getByRole("list", { name: "Parts to add" }).getByRole("button", { name: "Picture", exact: true }).click();
    await check("a new picture");
  });
}
