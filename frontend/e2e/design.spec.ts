import AxeBuilder from "@axe-core/playwright";
import type { Browser, FrameLocator, Locator, Page } from "@playwright/test";
import { deflateSync, crc32 } from "node:zlib";
import { documentsOf, expect, login, submit, test, unique, watchCsp } from "./support";

/**
 * The Page Designer against the real server, as a site's owner uses it: an administrator turns
 * designing on for a field; a page is built from nothing, styled, looked at on three screens and
 * published; visitors get what the canvas showed; an old version comes back; a style of the site
 * changes every page; and the design is switched off and on. The other `design-*` specs hold the
 * editor to its details with a server of their own.
 */

const token = unique("d").slice(2);
const title = `Bakery ${token}`;
const COLOUR = `Moss ${token}`;

/** A PNG of one colour, made here so that the spec needs no file. */
function png(width: number, height: number): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const sum = Buffer.alloc(4);
    sum.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, sum]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(width * 3, Buffer.from([176, 120, 64]))]);
  const rows = Buffer.concat(Array.from({ length: height }, () => row));
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", header), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0))]);
}

const frame = (page: Page): FrameLocator => page.frameLocator('iframe[title="Page canvas"]');
const settings = (page: Page): Locator => page.getByRole("region", { name: "Settings of the selected part" });
const said = (page: Page): Locator => page.getByTestId("design-said");
const add = (page: Page, name: string) => page.getByRole("list", { name: "Parts to add" }).getByRole("button", { name, exact: true }).click();
const device = (page: Page, name: string) => page.getByRole("group", { name: "Screen size" }).getByRole("button", { name }).click();

/** Open the designer on the page made here, and wait until its canvas is drawn. */
async function design(page: Page, address: string): Promise<FrameLocator> {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(address);
  await expect(frame(page).locator(".canvas-focus")).toBeAttached();
  return frame(page);
}

/** Write `text` into the selected part, on the page itself. */
async function write(page: Page, text: string) {
  await page.keyboard.press("Enter");
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type(text);
  await page.keyboard.press("Escape");
}

/** Set a size, in pixels, of the selected part. */
async function amount(page: Page, property: string, pixels: number) {
  const field = settings(page).locator(`[data-property="${property}"]`).getByRole("spinbutton").first();
  await field.fill(String(pixels));
  await field.press("Tab");
}

/** Give the selected part one of the theme's colours. */
async function colour(page: Page, setting: string, name: string) {
  const open = settings(page).getByRole("button", { name: new RegExp(`^${setting}:`) });
  await open.click();
  await settings(page).getByRole("button", { name, exact: true }).click();
  await open.click();
}

/** What the browser makes of these properties. */
const styles = (element: Locator, names: string[]) =>
  element.evaluate((node, wanted) => {
    const computed = getComputedStyle(node);
    return Object.fromEntries(wanted.map((name) => [name, computed.getPropertyValue(name)]));
  }, names);

/** Select one of the parts that hold the selected one. */
const trail = (page: Page, name: string) => page.getByRole("navigation", { name: "Selected part" }).getByRole("button", { name }).click();

/** Publish, and wait for the server to have it. */
async function publish(page: Page) {
  const answer = page.waitForResponse((response) => response.url().endsWith("/design") && response.request().method() === "POST");
  await page.getByRole("button", { name: "Publish", exact: true }).click();
  expect((await answer).status()).toBe(200);
  await expect(page.getByText(/^Published \S/)).toBeVisible();
}

/** The public page as a visitor gets it, who has no account and no cookie. */
async function visit(browser: Browser, address: string, width = 1280): Promise<{ page: Page; close: () => Promise<void> }> {
  const context = await browser.newContext({ viewport: { width, height: 900 } });
  const page = await context.newPage();
  const violations = await watchCsp(page);
  await page.goto(address);
  return {
    page,
    close: async () => {
      expect(violations, "Content Security Policy violations").toEqual([]);
      // Reading a page is no reason for a cookie.
      expect(await context.cookies()).toEqual([]);
      await context.close();
    },
  };
}

async function headers(page: Page): Promise<Record<string, string>> {
  const token_ = (await page.context().cookies()).find((cookie) => cookie.name === "XSRF-TOKEN")?.value ?? "";
  return { "X-XSRF-TOKEN": decodeURIComponent(token_), Referer: page.url(), Accept: "application/json" };
}

/** Put a file into the media library; its id. */
async function store(page: Page, name: string, mimeType: string, buffer: Buffer): Promise<string> {
  const answer = await page.request.post("/admin/media", { headers: await headers(page), multipart: { visibility: "public", file: { name, mimeType, buffer } } });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as { file: { id: string } }).file.id;
}

/** Save a new item with the content form; its id. */
async function create(page: Page, subtype: string, named: string, published = false): Promise<string> {
  await page.goto(`/admin/content/content/new/${subtype}`);
  await page.getByLabel("Title", { exact: true }).fill(named);
  if (published) {
    await page.getByRole("checkbox", { name: "Published" }).check();
  }
  await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
  await page.goto("/admin/content/content");
  await page.getByRole("link", { name: named }).first().click();
  await page.waitForURL(/\/content\/[0-9a-f-]{36}/);
  return /[0-9a-f-]{36}/.exec(page.url())?.[0] ?? "";
}

/** The parts that show what the site holds: the listing, menu and terms called `site`. */
function liveKinds(site: string) {
  return [
    { kind: "listing", id: "v1", listing: site, layout: "cards", across: 3, limit: 2, shows: ["title", "date", "more"], pages: "numbered" },
    { kind: "listing", id: "v2", listing: site, layout: "timeline", limit: 1, shows: ["title"], pages: "more" },
    { kind: "listing", id: "v3", listing: site, limit: 1 },
    { kind: "listing", id: "v13", listing: site, limit: 2, layout: "ticker" },
    { kind: "menu", id: "v4", menu: site, button_on: "phone", marked: "line" },
    { kind: "menu", id: "v5", menu: site, down: true, marked: "filled" },
    { kind: "terms", id: "v6", vocabulary: site, counts: true },
    { kind: "search", id: "v7", label: "Find" },
    { kind: "search", id: "v8", behind_icon: true },
    { kind: "trail", id: "v9", icon: { name: "home" }, between: { name: "chevron-right" } },
    { kind: "site", id: "v10", shows: "name", links_home: true },
    { kind: "item", id: "v11", field: "title", level: 2 },
    { kind: "item", id: "v12", field: "date" },
  ];
}

/** A listing, a menu with links below one another and a set of terms, all called `name`. */
async function siteThings(page: Page, name: string, subtype: string) {
  const send = async (method: "post" | "put", address: string, data: object) => {
    const answer = await page.request[method](address, { headers: await headers(page), data, maxRedirects: 0 });
    expect([200, 201, 302, 303], `${address}: ${await answer.text()}`).toContain(answer.status());
  };
  await page.goto("/admin/menus");
  await send("post", "/admin/menus", { name, label: `Ways ${name}` });
  const link = (id: string, title: string, children: object[] = []) => ({ id, title, target: { kind: "path", path: `/${id}` }, enabled: true, children });
  await send("put", `/admin/menus/${name}`, { label: `Ways ${name}`, links: [link("bread", "Bread", [link("rye", "Rye")]), link("visit", "Visit")] });
  await send("post", "/admin/terms", { name, label: `Kinds ${name}` });
  await page.goto(`/admin/content/term/new/${name}`);
  await page.getByLabel("Title", { exact: true }).fill(`Sourdough ${name}`);
  await page.getByRole("checkbox", { name: "Published" }).check();
  await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
  await page.goto("/admin/listings/new");
  await page.getByRole("textbox", { name: "Name shown" }).fill(`All ${name}`);
  await page.getByRole("textbox", { name: "Key", exact: true }).fill(name);
  await page.getByRole("checkbox", { name: subtype }).check();
  await page.getByRole("button", { name: "Save the listing" }).click();
  await expect(page.getByText(/Created the listing/)).toBeVisible();
}

/** One part of every kind that is drawn, with what each may have. */
function everyKind({ picture, tall, tone, item, site }: { picture: string; tall: string; tone: string; item: string; site: string }) {
  const words = (text: string) => [{ text: `${text} ` }, { text: "with weight", marks: ["strong"] }];
  const inside = (id: string) => [{ kind: "paragraph", id, text: words("Inside") }];
  return {
    parts: [
      { kind: "paragraph", id: "k1", text: words("We bake through the night, so the shop smells right when you open the door in the morning.") },
      { kind: "heading", id: "k2", level: 2, text: words("Bread"), link: { path: "/a" } },
      { kind: "heading", id: "k3", level: 0, text: words("As large as a title") },
      { kind: "list", id: "k4", ordered: false, items: [words("Rye"), words("Wheat")], icon: { name: "check" } },
      { kind: "list", id: "k5", ordered: true, items: [words("Knead"), words("Bake")] },
      { kind: "quote", id: "k6", text: words("The best"), citation: "A neighbour" },
      { kind: "code", id: "k7", text: "flour = 500\nwater = 350" },
      { kind: "separator", id: "k8" },
      { kind: "separator", id: "k9", text: "Our breads", icon: { name: "star" } },
      { kind: "separator", id: "k10" },
      { kind: "image", id: "k11", file: picture, alt: "A loaf", caption: words("Fresh"), opens_large: true },
      { kind: "file", id: "k12", file: tone },
      { kind: "embed", id: "k13", entity_type: "content", item },
      { kind: "table", id: "k14", header: true, rows: [[words("Bread"), words("Price")], [words("Rye"), words("4")]] },
      { kind: "columns", id: "k15", columns: [{ parts: inside("k15a") }, { parts: [...inside("k15b"), { kind: "image", id: "k15c", file: picture, alt: "A loaf" }] }] },
      { kind: "group", id: "k16", label: "Aside", parts: inside("k16a") },
      { kind: "box", id: "k17", parts: [{ kind: "heading", id: "k17a", level: 3, text: words("In a box") }, ...inside("k17b"), { kind: "button", id: "k17c", text: "Go", link: { path: "/b" } }] },
      { kind: "spacer", id: "k18" },
      { kind: "button", id: "k19", text: "See the shop", second_text: "Open now", icon: { name: "star" }, link: { path: "/shop" } },
      { kind: "icon", id: "k20", icon: { name: "star" }, alt: "Star" },
      { kind: "icon", id: "k44", icon: { name: "sun" }, draws: { when: "seen", filled: "after" } },
      { kind: "icon_list", id: "k21", items: [{ id: "k21a", icon: { name: "star" }, text: words("Open daily") }, { id: "k21b", text: words("Closed on Monday") }] },
      { kind: "video", id: "k22", source: { outside: "vimeo", code: "76979871" }, title: "A film", picture },
      { kind: "audio", id: "k23", file: tone, title: "A tone" },
      { kind: "shape_text", id: "k24", line: "wave", text: "Up and down it goes" },
      { kind: "notice", id: "k25", tone: "warning", title: "Mind", text: words("Hot") },
      { kind: "gallery", id: "k26", items: [{ id: "k26a", file: picture, alt: "One", caption: words("One") }, { id: "k26b", file: picture, alt: "Two" }, { id: "k26c", file: picture, alt: "Three" }] },
      { kind: "compare", id: "k27", before: { file: picture, alt: "Old", label: "Before" }, after: { file: picture, alt: "New", label: "After" } },
      { kind: "map", id: "k28", zoom: 12, places: [{ name: "Shop", latitude: 48_856_600, longitude: 2_352_200, text: "Open daily" }] },
      { kind: "tabs", id: "k29", label: "Breads", folds_on: "phone", items: [{ id: "k29a", title: "Rye", icon: { name: "star" }, parts: inside("k29b") }, { id: "k29c", title: "Wheat", parts: inside("k29d") }] },
      { kind: "tabs", id: "k30", label: "Hours", at_side: true, items: [{ id: "k30a", title: "Summer", parts: inside("k30b") }, { id: "k30c", title: "Winter", parts: inside("k30d") }] },
      { kind: "accordion", id: "k31", level: 3, one_open: true, items: [{ id: "k31a", title: "Do you deliver?", open: true, parts: inside("k31b") }, { id: "k31c", title: "Do you bake cakes?", parts: inside("k31d") }] },
      { kind: "slides", id: "k32", label: "The bakery", arrows: true, dots: true, plays_every: 60_000, items: [{ id: "k32a", title: "Oven", parts: inside("k32b") }, { id: "k32c", title: "Shop", parts: [...inside("k32d"), ...inside("k32e")] }] },
      { kind: "accordion", id: "k45", level: 3, strips: true, questions: true, items: [{ id: "k45a", title: "Rye", picture, open: true, parts: inside("k45b") }, { id: "k45c", title: "Wheat", picture, parts: inside("k45d") }, { id: "k45e", title: "Spelt", parts: inside("k45f") }] },
      { kind: "slides", id: "k46", label: "Side by side", arrows: true, dots: true, across: 3, across_on: { tablet: 2, phone: 1 }, items: ["a", "b", "c", "d"].map((at) => ({ id: `k46${at}`, title: at, parts: inside(`k46${at}p`) })) },
      { kind: "flip", id: "k33", turns: "sideways", items: [{ id: "k33a", title: "Front", parts: inside("k33b") }, { id: "k33c", title: "Back", parts: [{ kind: "button", id: "k33d", text: "Order", link: { path: "/order" } }] }] },
      { kind: "side_panel", id: "k34", button: "All breads", icon: { name: "menu" }, side: "end", label: "Breads", parts: inside("k34a") },
      { kind: "hint", id: "k35", text: "Baked twice", parts: inside("k35a") },
      { kind: "counter", id: "k36", from: 0, to: 1_250_000, after: " loaves", label: "since spring" },
      { kind: "progress", id: "k37", value: 62_500, label: "Sold", form: "bar" },
      { kind: "progress", id: "k38", value: 62_500, label: "Baked", form: "half_ring" },
      { kind: "rating", id: "k39", value: 4_500, of: 5_000, label: "from our guests" },
      { kind: "countdown", id: "k40", until: new Date(Date.now() + 40 * 86_400_000).toISOString().replace(/\.\d+/, ""), units: ["days", "hours", "minutes", "seconds"], then: { hide: true } },
      { kind: "chart", id: "k41", form: "bars", title: "A day", rows: [{ label: "Rye", value: 40_000 }, { label: "Wheat", value: 60_000 }] },
      { kind: "chart", id: "k42", form: "ring", title: "A week", rows: [{ label: "Rye", value: 40_000 }, { label: "Wheat", value: 60_000 }] },
      { kind: "changing_text", id: "k43", level: 2, before: "Bread for", words: ["breakfast", "a long evening"], how: "faded", loop: true },
      ...liveKinds(site),
      // What a visitor is sent of these the server makes from names of files and screens.
      { kind: "paragraph", id: "w1", text: words("Large at its beginning, and long enough that the lines beside the first letter are more than one in every window that this page is looked at in, also the widest.") },
      { kind: "code", id: "w2", text: "let bread = bake();\neat(bread);", file_name: "bread.rs", numbers: true, copies: true },
      { kind: "image", id: "w3", file: picture, alt: "Wide or tall", small: { file: tall, on: "phone" } },
      // No file of a site that takes no films can be one: its picture stands there, as where it cannot be played.
      { kind: "box", id: "w4", parts: inside("w4a") },
      { kind: "group", id: "w5", parts: inside("w5a") },
    ],
    design: {
      version: 1,
      page: { reading_bar: true, to_top: "ring" },
      parts: {
        // It has come to its place when it is measured, and nothing moves on the canvas.
        k2: { motion: { name: "rise", when: "load", time: 100 } },
        w1: { styles: { first_letter: { base: { font_size: { length: 64_000, unit: "px" }, drop: "yes" } } } },
        w3: { loads: "first" },
        // Of two that are the same, one is called something else by its author.
        v5: { label: "Ways, once more" },
        v9: { label: "The way here" },
        w4: { styles: { self: { base: { background: [{ film: { file: tone, picture, not_on: ["phone"] } }] } } } },
        w5: { styles: { self: { base: { background: [{ slideshow: { files: [picture, tall], every: 2000 } }] } } } },
        k10: { pattern: { name: "wave", height: 12, weight: 2 } },
        k17: { edges: { bottom: { shape: "curve" } }, styles: { self: { base: { padding: [{ length: 40_000, unit: "px" }], background: [{ colour: { token: "surface" } }] }, at: { phone: { padding: [{ length: 12_000, unit: "px" }] } } } } },
      },
    },
  };
}

interface Stands {
  what: string;
  /** Left, top, width and height in the page, in pixels. */
  box: number[];
}

/**
 * Where everything of a page is: what the site has round it, and each element that is a part (on
 * the canvas they are marked; on the public page `paths`, their places in the tree, find them).
 */
function whereItStands(composition: Element, paths: string[] | null): { round: Stands[]; parts: Stands[]; paths: string[] } {
  const doc = composition.ownerDocument;
  const view = doc.defaultView!;
  // The canvas has its stylesheet in the head alone, and nothing on it moves, or is stopped by a button.
  const children = (element: Element) => [...element.children].filter((child) => child.tagName !== "LINK" && !child.matches(".part-moving__switch"));
  const boxOf = (element: Element) => {
    const { left, top, width, height } = element.getBoundingClientRect();
    return [left + view.scrollX, top + view.scrollY, width, height].map((length) => Math.round(length * 10) / 10);
  };
  const pathOf = (element: Element): string => {
    const steps: number[] = [];
    for (let now = element; now !== composition; now = now.parentElement!) {
      steps.unshift(children(now.parentElement!).indexOf(now));
    }
    return steps.join(".");
  };
  const at = (path: string): Element | undefined => path.split(".").reduce<Element | undefined>((now, step) => (now === undefined ? undefined : children(now)[Number(step)]), composition);
  const found = paths ?? [...composition.querySelectorAll("[data-part]")].map(pathOf);
  const round = [".site-header", ".site-branding__link", ".account-nav", ".breadcrumbs", ".entity__header h1", ".teaser__meta", ".composition"].flatMap((name) => {
    const element = doc.querySelector(name);
    return [{ what: name === ".teaser__meta" ? `${name} ${element?.textContent ?? ""}` : name, box: element === null ? [] : boxOf(element) }];
  });
  return {
    paths: found,
    round,
    parts: found.map((path) => {
      const element = at(path);
      return { what: `${path} ${element?.tagName ?? "nothing"}`, box: element === undefined ? [] : boxOf(element) };
    }),
  };
}

/** What stands more than half a pixel elsewhere on the public page than on the canvas. */
function moved(canvas: readonly Stands[], shown: readonly Stands[]): string[] {
  return canvas.flatMap(({ what, box }, index) => {
    const there = shown[index];
    // Missing on both sides is not the same.
    const same = there?.what === what && box.length === 4 && box.length === there.box.length && box.every((length, side) => Math.abs(length - (there.box[side] ?? Infinity)) <= 0.5);
    return same ? [] : [`${what} ${box.join(",")} on the canvas; ${there?.what ?? "nothing"} ${there?.box.join(",") ?? ""} for visitors`];
  });
}

test.describe.serial("the Page Designer on a real site", () => {
  let subtype = "";
  let label = "";
  /** The item's address in the admin; its public one is `/content/<id>`. */
  let id = "";
  /** The item with every kind of part, and what the site's own things on it are called. */
  let every = "";
  let site = "";
  const address = () => `/content/${id}`;
  const designer = () => `/admin/content/content/${id}/design?field=page`;

  /** Faults of the page's own script: nobody sees them, and something did not happen. */
  let faults: string[] = [];
  test.beforeEach(async ({ page }) => {
    faults = [];
    page.on("pageerror", (error) => {
      // Firefox and WebKit say so when the test goes on before a page has fetched its own part of
      // the script. One that is really missing leaves its page undrawn, which every test here sees.
      if (!/dynamically imported module|Importing a module script failed/.test(error.message)) {
        faults.push(error.message);
      }
    });
    await login(page);
  });
  test.afterEach(() => {
    expect(faults).toEqual([]);
  });

  test("an administrator turns designing on, and an owner opens the designer from the form", async ({ page }) => {
    await page.goto("/admin/structure/content/new");
    label = unique("Designed");
    await page.locator("#label").fill(label);
    subtype = await page.locator("#name").inputValue();
    await page.getByRole("button", { name: "Add field" }).click();
    await page.locator("#def-0-label").fill("Page");
    await page.locator("#def-0-type").selectOption("composition");
    const allowed = page.getByRole("checkbox", { name: "Pages can be designed" });
    await expect(allowed).not.toBeChecked();
    await allowed.check();
    await submit(page, () => page.getByRole("button", { name: "Save subtype" }).click());

    await page.goto(`/admin/content/content/new/${subtype}`);
    const open = page.getByRole("button", { name: "Design this page" });
    // A new page is made and designed in one step; this one is saved first.
    await expect(open).toBeEnabled();
    await page.getByLabel("Title", { exact: true }).fill(title);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.goto("/admin/content/content");
    await page.getByRole("link", { name: title }).first().click();
    await page.waitForURL(/\/content\/[0-9a-f-]{36}/);
    id = /[0-9a-f-]{36}/.exec(page.url())?.[0] ?? "";
    await page.goto(`/admin/content/content/${id}/edit`);
    await expect(open).toBeVisible();
    // The designer has wording no other page is sent; in and out, no document is loaded for it.
    const documents = documentsOf(page);
    const names = /\badmin-[a-z]+-[a-z-]+/;
    await open.click();
    await page.waitForURL(`**${designer()}`);
    await expect(frame(page).locator(".canvas-focus")).toBeAttached();
    expect(await page.locator("body").innerText()).not.toMatch(names);
    await page.goBack();
    await expect(open).toBeVisible();
    expect(await page.locator("body").innerText()).not.toMatch(names);
    await page.goForward();
    await expect(frame(page).locator(".canvas-focus")).toBeAttached();
    expect(await page.locator("body").innerText()).not.toMatch(names);
    expect(documents).toEqual([]);
  });

  test("a page is built from nothing, and visitors get what the canvas showed", async ({ page, browser }) => {
    test.setTimeout(120_000);
    const canvas = await design(page, designer());
    // A box with words and a button in it.
    await canvas.getByRole("button", { name: /Add here/ }).click();
    await add(page, "Box");
    // It is selected, and empty: what is added next goes into it.
    await add(page, "Heading");
    await write(page, "Fresh bread");
    await amount(page, "font_size", 48);
    await colour(page, "Text colour", "Accent");
    await add(page, "Paragraph");
    await write(page, "We bake through the night.");
    await add(page, "Button");
    await write(page, "See the shop");
    await settings(page).getByRole("tab", { name: "Content" }).click();
    await settings(page).getByRole("combobox", { name: "Leads to" }).selectOption({ label: "Page of this site" });
    await settings(page).getByRole("textbox", { name: "Page of this site" }).fill("/shop");
    await trail(page, "Box");
    await settings(page).getByRole("tab", { name: "Style" }).click();
    await amount(page, "padding", 40);
    await colour(page, "Background", "Surface");
    // A picture under it.
    await add(page, "Picture");
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel("Picture file").setInputFiles({ name: "loaf.png", mimeType: "image/png", buffer: png(320, 160) });
    await dialog.getByRole("textbox").fill("A loaf of bread");
    await dialog.getByRole("button", { name: "Add the picture" }).click();
    await expect(dialog).toBeHidden();
    await expect(canvas.locator("[data-part]")).toHaveCount(5);
    // Its size is known at once, as visitors get it.
    await expect(canvas.getByRole("img", { name: "A loaf of bread" })).toHaveAttribute("width", "320");

    // Smaller letters and less space on a phone, and only there.
    await device(page, "Phone");
    const heading = canvas.getByRole("heading", { name: "Fresh bread" });
    await heading.click();
    await amount(page, "font_size", 28);
    await expect(heading).toHaveCSS("font-size", "28px");
    await device(page, "Tablet");
    await expect(heading).toHaveCSS("font-size", "48px");
    await device(page, "Wide screen");

    // Taken away and brought back.
    await canvas.locator("[data-part]").last().click();
    await page.keyboard.press("Delete");
    await expect(canvas.locator("[data-part]")).toHaveCount(4);
    await page.keyboard.press("ControlOrMeta+z");
    await expect(canvas.locator("[data-part]")).toHaveCount(5);

    // Kept as a draft that nobody else sees, and offered again.
    await expect(page.getByText(/^Draft saved/)).toBeVisible({ timeout: 10_000 });
    const early = await visit(browser, address());
    await expect(early.page.getByText("Fresh bread")).toHaveCount(0);
    await early.close();
    await page.reload();
    await page.getByRole("dialog").getByRole("button", { name: "Continue with my draft" }).click();
    await expect(heading).toBeVisible();
    await publish(page);

    // What the canvas shows of each part at each width is what a visitor gets.
    for (const [name, width] of [["Wide screen", 1280], ["Tablet", 1024], ["Phone", 390]] as const) {
      await device(page, name);
      const public_ = await visit(browser, address(), width);
      await expect(public_.page.getByRole("heading", { name: "Fresh bread" })).toBeVisible();
      const looks = async (within: FrameLocator | Page) => [
        await styles(within.getByRole("heading", { name: "Fresh bread" }), ["font-size", "color", "font-weight", "line-height"]),
        await styles(within.getByText("We bake through the night."), ["font-size", "color", "line-height"]),
        await styles(within.locator(".composition > *").first(), ["background-color", "padding-top", "padding-left"]),
      ];
      expect(await looks(public_.page), name).toEqual(await looks(canvas));
      expect((await looks(public_.page))[0]?.["font-size"], name).toBe(name === "Phone" ? "28px" : "48px");
      if (name === "Wide screen") {
        await expect(public_.page.getByRole("link", { name: "See the shop" })).toHaveAttribute("href", "/shop");
        const picture = public_.page.getByRole("img", { name: "A loaf of bread" });
        await expect.poll(() => picture.evaluate((image) => (image as HTMLImageElement).naturalWidth)).toBeGreaterThan(0);
        // The field is the page here, not a value with a name over it.
        await expect(public_.page.getByText("Page", { exact: true })).toHaveCount(0);
        // No trace of the editor, and nothing of how it is stored.
        expect(await public_.page.content()).not.toMatch(/data-part=|text_colour|design-bar/);
        const report = await new AxeBuilder({ page: public_.page }).options({ runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] }).analyze();
        expect(report.violations.map(({ id: rule, nodes }) => `${rule}: ${nodes.map((node) => node.target.join(" ")).join(", ")}`)).toEqual([]);
      }
      await public_.close();
    }
  });

  test("an old version is looked at and brought back", async ({ page, browser }) => {
    const canvas = await design(page, designer());
    await canvas.getByRole("heading", { name: "Fresh bread" }).click();
    await write(page, "Stale bread");
    await publish(page);
    const changed = await visit(browser, address());
    await expect(changed.page.getByRole("heading", { name: "Stale bread" })).toBeVisible();
    await changed.close();
    await page.getByRole("button", { name: "History" }).click();
    // Newest first: the live one, then the one with the right words.
    const versions = page.getByRole("region", { name: "Saved versions" }).getByRole("button");
    await expect(versions.first()).toBeVisible();
    await versions.nth(1).click();
    await expect(page.frameLocator('iframe[title^="Version of"]').getByRole("heading", { name: "Fresh bread" })).toBeVisible();
    await page.getByRole("button", { name: "Bring this version back" }).click();
    const sure = page.getByRole("dialog").getByRole("button", { name: "Bring this version back" });
    if (await sure.isVisible()) {
      await sure.click();
    }
    await expect(said(page)).toContainText("Undo brings your work back.");
    await publish(page);
    const back = await visit(browser, address());
    await expect(back.page.getByRole("heading", { name: "Fresh bread" })).toBeVisible();
    await back.close();
  });

  test("a preview shows the page, also when nothing was changed", async ({ page, context }) => {
    await design(page, designer());
    const opened = context.waitForEvent("page");
    await page.getByRole("button", { name: "Preview" }).click();
    const preview = await opened;
    await expect(preview.getByRole("heading", { name: "Fresh bread" })).toHaveCSS("font-size", "48px");
    await preview.close();
  });

  test("a colour of the site changes every page that uses it, at once", async ({ page, browser }) => {
    const canvas = await design(page, designer());
    const left = page.getByRole("region", { name: "Parts and structure" });
    const save = left.getByRole("button", { name: "Save for the whole site" });
    const styled = async () => {
      const answer = page.waitForResponse((response) => response.url().endsWith("/admin/design/site-styles"));
      await save.click();
      expect((await answer).status()).toBe(200);
      await expect(save).toBeDisabled();
    };
    const siteColours = async () => {
      await left.getByRole("tab", { name: "Site styles" }).click();
      await left.getByRole("button", { name: /^Site colours/ }).click();
    };
    await siteColours();
    await left.getByRole("button", { name: "Add a site colour" }).click();
    await left.getByRole("textbox", { name: /^Name of My colour/ }).fill(COLOUR);
    await styled();
    await canvas.getByText("We bake through the night.").click();
    await colour(page, "Text colour", COLOUR);
    await publish(page);
    const text = (visitor: Page) => visitor.getByText("We bake through the night.");
    const before = await visit(browser, address());
    await expect(text(before.page)).toHaveCSS("color", "rgb(47, 111, 79)");
    await before.close();

    // Changed for the site: no page is published again.
    await page.reload();
    await expect(canvas.locator(".canvas-focus")).toBeAttached();
    await siteColours();
    await left.getByRole("button", { name: `Change the colour of ${COLOUR}` }).click();
    await left.getByRole("textbox", { name: "Code" }).fill("#7a1f5c");
    await styled();
    await expect(canvas.getByText("We bake through the night.")).toHaveCSS("color", "rgb(122, 31, 92)");
    const after = await visit(browser, address());
    await expect(text(after.page)).toHaveCSS("color", "rgb(122, 31, 92)");
    await after.close();

    // Taken away again, so that the site is as it was.
    await left.getByRole("button", { name: `Remove ${COLOUR}` }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
    await styled();
  });

  test("a page stands alone, without the site round it and without its title", async ({ page, browser }) => {
    const canvas = await design(page, designer());
    await settings(page).getByRole("tab", { name: "More" }).click();
    const around = settings(page).getByRole("combobox", { name: "Around the page" });
    const untitled = settings(page).getByRole("checkbox", { name: "Hide the page title" });
    await around.selectOption({ label: "Nothing: no header or footer" });
    await untitled.check();
    await expect(canvas.locator(".site-header")).toHaveCount(0);
    await publish(page);
    const alone = await visit(browser, address());
    await expect(alone.page.getByRole("heading", { name: "Fresh bread" })).toBeVisible();
    await expect(alone.page.getByRole("banner")).toHaveCount(0);
    await expect(alone.page.getByRole("contentinfo")).toHaveCount(0);
    await expect(alone.page.getByRole("heading", { name: title })).toHaveCount(0);
    // From one edge of the window to the other.
    expect(await alone.page.locator(".part-box").first().evaluate((box) => box.getBoundingClientRect().width)).toBe(1280);
    await alone.close();
    await around.selectOption({ label: "The site’s header and footer" });
    await untitled.uncheck();
    await publish(page);
  });

  test("the design is switched off for visitors, and on again as it was", async ({ page, browser }) => {
    const canvas = await design(page, designer());
    await page.getByRole("navigation", { name: "Selected part" }).getByRole("button", { name: "Page" }).click();
    await settings(page).getByRole("tab", { name: "More" }).click();
    const off = settings(page).getByRole("checkbox", { name: "Show without design" });
    await off.check();
    await expect(canvas.getByRole("heading", { name: "Fresh bread" })).not.toHaveCSS("font-size", "48px");
    await publish(page);
    const plain = await visit(browser, address());
    const heading = plain.page.getByRole("heading", { name: "Fresh bread" });
    await expect(heading).toBeVisible();
    await expect(heading).not.toHaveCSS("font-size", "48px");
    await plain.close();
    await off.uncheck();
    await publish(page);
    const designed = await visit(browser, address());
    await expect(designed.page.getByRole("heading", { name: "Fresh bread" })).toHaveCSS("font-size", "48px");
    await designed.close();
  });

  test("tabs, panels and sides are worked on where visitors open them", async ({ page }) => {
    const every = await create(page, subtype, `Opened ${token}`);
    const where = `/admin/content/content/${every}/design`;
    await design(page, `${where}?field=page`);
    const { revision_id } = await page.evaluate(() => (JSON.parse(document.querySelector("script[data-page]")?.textContent ?? "{}") as { props: { revision_id: string } }).props);
    const words = (id: string, text: string) => [{ kind: "paragraph", id, text: [{ text }] }];
    const value = {
      parts: [
        { kind: "tabs", id: "t", label: "Breads", items: [{ id: "t1", title: "Rye", parts: words("t2", "Dark") }, { id: "t3", title: "Wheat", parts: words("t4", "Light") }] },
        { kind: "side_panel", id: "s", button: "All breads", side: "end", label: "Breads", parts: words("s1", "In the panel") },
      ],
    };
    const answer = await page.request.post(where, { headers: await headers(page), data: { field: "page", value, revision_id, published: true } });
    expect(answer.status(), await answer.text()).toBe(200);
    const canvas = await design(page, `${where}?field=page`);
    await expect(canvas.getByText("Light")).toBeHidden();
    await canvas.getByRole("tab", { name: "Wheat" }).click();
    await expect(canvas.getByText("Light")).toBeVisible();
    await canvas.getByRole("button", { name: "All breads" }).click();
    await canvas.getByText("In the panel").click();
    await write(page, "In the open panel");
    await expect(canvas.getByText("In the open panel")).toBeVisible();
    // Found in the structure, it is opened.
    await page.getByRole("region", { name: "Parts and structure" }).getByRole("tab", { name: "Structure" }).click();
    await page.getByRole("treeitem", { name: /Dark/ }).click();
    await expect(canvas.getByText("Dark")).toBeVisible();
  });

  test("one part of every kind stands where visitors get it, at three widths", async ({ page, browser }) => {
    test.setTimeout(120_000);
    const picture = await store(page, `loaf-${token}.png`, "image/png", png(640, 320));
    const tall = await store(page, `tall-${token}.png`, "image/png", png(320, 640));
    // A sound for the page is any file: sites take no sound files until told to.
    const tone = await store(page, `tone-${token}.txt`, "text/plain", Buffer.from(`A tone ${token}`));
    site = `site_${token}`;
    await siteThings(page, site, label);
    every = await create(page, subtype, `Every kind ${token}`);
    const where = `/admin/content/content/${every}/design`;
    await design(page, `${where}?field=page`);
    const { revision_id } = await page.evaluate(() => (JSON.parse(document.querySelector("script[data-page]")?.textContent ?? "{}") as { props: { revision_id: string } }).props);
    const answer = await page.request.post(where, { headers: await headers(page), data: { field: "page", value: everyKind({ picture, tall, tone, item: id, site }), revision_id, published: true } });
    expect(answer.status(), await answer.text()).toBe(200);

    const canvas = await design(page, `${where}?field=page`);
    await expect(canvas.locator("[data-part]")).toHaveCount(93);
    // What the site holds is asked for, and then stands there as visitors get it.
    await expect(canvas.locator(".part-listing__found")).toHaveCount(3);
    await expect(canvas.locator(".part-listing__line")).toHaveCount(1);
    await expect(canvas.locator(".canvas-card")).toHaveCount(0);
    for (const name of ["Wide screen", "Tablet", "Phone"] as const) {
      await device(page, name);
      const width = await page.locator('iframe[title="Page canvas"]').evaluate((element) => (element as HTMLIFrameElement).offsetWidth);
      const public_ = await visit(browser, `/content/${every}`, width);
      await expect(public_.page.locator(".composition")).toBeVisible();
      const read = async () => {
        const drawn = await canvas.locator(".composition").evaluate(whereItStands, null);
        const shown = await public_.page.locator(".composition").evaluate(whereItStands, drawn.paths);
        return [...moved(drawn.round, shown.round), ...moved(drawn.parts, shown.parts)];
      };
      // Pictures and icons arrive when they do.
      await expect.poll(read, { message: `${name}, ${String(width)} pixels` }).toEqual([]);
      // The six last choices are there, not only as large as they are.
      const shown = public_.page.locator(".composition");
      expect(await shown.getByText("Large at its beginning").evaluate((element) => getComputedStyle(element, "::first-letter").fontSize)).toBe("64px");
      await expect(shown.getByText("bread.rs")).toBeVisible();
      await expect(shown.getByRole("button", { name: "Copy" })).toBeVisible();
      const wide = shown.getByRole("img", { name: "Wide or tall" });
      await expect(wide).toHaveAttribute("fetchpriority", "high");
      expect(await wide.evaluate((element: HTMLImageElement) => element.naturalHeight > element.naturalWidth)).toBe(name === "Phone");
      await expect(shown.locator(".part-slides")).toHaveCount(1);
      // The film's picture; that nothing plays on a phone is its own test (`design-parts.spec.ts`).
      await expect(shown.locator(".part-behind img").first()).toBeAttached();
      await public_.close();
    }
  });

  test("what the site holds is there for visitors without scripts, by keyboard, and never stale", async ({ page, browser }) => {
    test.setTimeout(90_000);
    const address = `/content/${every}`;
    // Without scripts: the phone's menu opens, and later entries are reached by a link.
    const plain = await browser.newContext({ javaScriptEnabled: false, viewport: { width: 390, height: 800 } });
    const still = await plain.newPage();
    await still.goto(address);
    const menu = still.getByRole("navigation", { name: `Ways ${site}` }).first();
    await expect(menu.getByRole("link")).toHaveCount(0);
    await menu.getByText("Menu", { exact: true }).click();
    await expect(menu.getByRole("link")).toHaveText(["Bread", "Rye", "Visit"]);
    const cards = still.locator(".part-listing").first();
    const before = await cards.getByRole("heading").allTextContents();
    expect(before).toHaveLength(2);
    await cards.getByRole("link", { name: /^Next/ }).click();
    await expect(still).toHaveURL(/\?list=1\.2#corlith-list-1$/);
    expect(await cards.getByRole("heading").allTextContents()).not.toEqual(before);
    expect(await plain.cookies()).toEqual([]);
    await plain.close();

    const shown = await visit(browser, address);
    // Words that change are judged as they stand, not half faded in.
    await shown.page.emulateMedia({ reducedMotion: "reduce" });
    const wide = shown.page.getByRole("navigation", { name: `Ways ${site}` }).first();
    await expect(wide.getByText("Menu", { exact: true })).toBeHidden();
    const more = wide.locator("summary").first();
    // Safari draws a page with a date on it again when the scripts come (docs/ROADMAP.md): what was opened before is closed.
    await shown.page.waitForLoadState("networkidle");
    await more.focus();
    await shown.page.keyboard.press("Enter");
    await expect(wide.getByRole("link", { name: "Rye" })).toBeVisible();
    for (const width of [1280, 390]) {
      await shown.page.setViewportSize({ width, height: 800 });
      const { violations } = await new AxeBuilder({ page: shown.page }).analyze();
      expect(violations.map(({ id: rule, nodes }) => `${rule}: ${nodes.map(({ html }) => html).join()}`)).toEqual([]);
    }
    await shown.page.setViewportSize({ width: 1280, height: 800 });
    await wide.getByRole("link", { name: "Rye" }).focus();
    await shown.page.keyboard.press("Escape");
    await expect(wide.getByRole("link", { name: "Rye" })).toBeHidden();
    await expect(more).toBeFocused();

    // Another item of the listing: the kept page is not what the next visitor gets.
    const rest = Number(/of (\d+)/.exec((await shown.page.locator(".part-listing").first().locator('[aria-current="page"]').textContent()) ?? "")?.[1]);
    for (const name of ["Aa one", "Aa two"]) {
      await create(page, subtype, `${name} ${token}`, true);
    }
    await shown.page.reload();
    await expect(shown.page.locator(".part-listing").first().locator('[aria-current="page"]')).toHaveText(new RegExp(`of ${String(rest + 1)}$`));
    await shown.close();
  });

  test("files, icons, listings and menus are chosen from what the site has", async ({ page }) => {
    await page.goto("/admin/listings/new");
    await page.getByRole("textbox", { name: "Name shown" }).fill(`News ${token}`);
    await page.getByRole("textbox", { name: "Key", exact: true }).fill(`news_${token}`);
    await page.getByRole("checkbox", { name: label }).check();
    await page.getByRole("button", { name: "Save the listing" }).click();
    await expect(page.getByText(/Created the listing/)).toBeVisible();
    const canvas = await design(page, `/admin/content/content/${await create(page, subtype, `Chosen ${token}`)}/design?field=page`);
    const dialog = page.getByRole("dialog");
    const parts = canvas.locator("[data-part]");
    const ask = async (name: string) => {
      await add(page, name);
      await expect(dialog).toBeVisible();
    };
    // From the library, where the test before this one put it.
    await ask("File");
    await dialog.getByRole("button", { name: /^Choose/ }).click();
    await page.getByRole("dialog").last().getByRole("button", { name: `tone-${token}.txt` }).click();
    await dialog.getByRole("button", { name: "Add to the page" }).click();
    await expect(canvas.getByRole("link", { name: new RegExp(`tone-${token}`) })).toBeVisible();

    await ask("Icon");
    await dialog.getByRole("button", { name: /^Icon:/ }).click();
    await dialog.getByRole("button", { name: "Star", exact: true }).click();
    await dialog.getByRole("button", { name: "Add to the page" }).click();
    await expect(parts).toHaveCount(2);

    // The main menu is there on every site.
    await ask("Menu");
    await dialog.getByRole("combobox").selectOption("main");
    await dialog.getByRole("button", { name: "Add to the page" }).click();
    await expect(parts).toHaveCount(3);

    await ask("Listing");
    await dialog.getByRole("combobox").selectOption({ label: `News ${token}` });
    await dialog.getByRole("button", { name: "Add to the page" }).click();
    await expect(parts).toHaveCount(4);
    await expect(page.getByText(/^Draft saved/)).toBeVisible({ timeout: 10_000 });
  });

  test("the content form keeps a design, says so and leads to the designer; its administrator finds who may design", async ({ page, context, browser }) => {
    await page.goto(`/admin/content/content/${id}/edit`);
    await expect(page.getByText("This page is designed.")).toBeVisible();
    await page.getByLabel("Title", { exact: true }).fill(`${title} at the corner`);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    const after = await visit(browser, address());
    await expect(after.page.getByRole("heading", { name: `${title} at the corner` })).toBeVisible();
    await expect(after.page.getByRole("heading", { name: "Fresh bread" })).toHaveCSS("font-size", "48px");
    await after.close();
    await page.goto(`/admin/content/content/${id}/edit`);
    await page.getByRole("button", { name: "Design this page" }).click();
    await page.waitForURL(`**${designer()}`);

    await page.goto(`/admin/structure/content/${subtype}/edit`);
    const opened = context.waitForEvent("page");
    await page.getByRole("link", { name: /^Choose who may design/ }).click();
    const permissions = await opened;
    await expect(permissions.locator('[id="permission-design.use"]')).toBeInViewport();
    await permissions.close();
  });
});
