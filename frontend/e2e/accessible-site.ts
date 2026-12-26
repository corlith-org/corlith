import { readFileSync } from "node:fs";
import path from "node:path";
import { request, type Page } from "@playwright/test";
import { corlith, place } from "./corlith";
import type { Arranged } from "./accessible-pages";
import { ADMIN_USER, confirm, ensureLanguages, expect, openDrawn, unique } from "./support";

/** A grey picture of one pixel. */
const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==", "base64");
const EXPORT = path.resolve(import.meta.dirname, "../../crates/corlith-import/tests/fixtures/wordpress-export.xml");

async function headers(page: Page): Promise<Record<string, string>> {
  const cookie = (await page.context().cookies()).find((item) => item.name === "XSRF-TOKEN");
  return { "X-XSRF-TOKEN": decodeURIComponent(cookie?.value ?? ""), Accept: "application/json" };
}

/** Call a tool of the site as the signed-in account. */
export async function tool(page: Page, name: string, input: unknown): Promise<string> {
  const response = await page.request.post(`/api/v1/tools/${name}?confirm=true`, { data: input, headers: await headers(page) });
  const text = await response.text();
  expect(response.ok(), `${name}: ${text}`).toBe(true);
  return text;
}

/** The first id (a UUID) in `text`. */
function idIn(text: string): string {
  const id = /[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}/.exec(text)?.[0];
  expect(id, `an id in ${text.slice(0, 300)}`).toBeDefined();
  return id ?? "";
}

/** The id in the first link to a thing below `address` that is shown at `from`. */
async function firstOf(page: Page, from: string, address: string): Promise<string> {
  await openDrawn(page, from);
  const links = page.locator(`#main a[href^="${address}/"]`);
  await expect(links.first()).toBeVisible();
  const found = await links.evaluateAll((all) => all.map((link) => link.getAttribute("href") ?? ""));
  return idIn(found.join(" "));
}

/** Begin to change `item` without saving it: the account's own draft, which only it may preview. */
export async function draft(page: Page, item: string): Promise<void> {
  await openDrawn(page, `/admin/content/content/${item}/edit`);
  const kept = page.waitForResponse((response) => response.url().endsWith("/working-copy") && response.ok(), { timeout: 10_000 });
  await page.locator("#title").fill(unique("The harbour before dawn"));
  await kept;
}

/**
 * Fill a site with one of everything the pages of `accessible-pages.ts` show. `page` is signed in
 * as an administrator who has confirmed it. Each run makes its own things.
 */
export async function arrange(page: Page): Promise<Arranged> {
  const mark = unique("a").replaceAll(/[^a-z0-9]/g, "");
  const type = `story_${mark}`;
  const set = `topics_${mark}`;
  const listing = `stories_${mark}`;
  await ensureLanguages(page, [["fr", "Français", "ltr"]]);

  await openDrawn(page, "/admin/terms");
  await page.getByRole("textbox", { name: /^Name shown/ }).fill(`Topics ${mark}`);
  await page.getByRole("button", { name: "Add term set" }).click();
  await page.waitForURL(/\/admin\/terms\/[a-z0-9_]+$/);
  const madeSet = new URL(page.url()).pathname.split("/").pop() ?? set;
  const term = idIn(await tool(page, "term.create", { type: madeSet, title: `Harbours ${mark}` }));
  await tool(page, "term.create", { type: madeSet, title: `Lighthouses ${mark}`, values: { parent: term } });

  await tool(page, "type.create", {
    name: type,
    label: `Story ${mark}`,
    description: "What happens at the harbour.",
    new_fields: [
      { name: "summary", label: "Summary", field_type: "long_text", required: true, help: "Shown in lists.", per_language: true },
      { name: "body", label: "Body", field_type: "formatted_text", per_language: true },
      { name: "tides", label: "Tides", field_type: "integer", values: 0 },
      { name: "at", label: "At", field_type: "datetime" },
      { name: "open", label: "Open to visitors", field_type: "boolean" },
      { name: "season", label: "Season", field_type: "list", settings: { allowed_values: ["spring", "autumn"] } },
      { name: "topics", label: "Topics", field_type: "entity_reference", values: 0, settings: { target_type: "term", target_subtypes: [madeSet] } },
    ],
  });
  const values = {
    summary: "The harbour from the water, with every quay in sight.",
    body: { format: "basic", value: '<h2>Quays</h2><p>Seven of them, <a href="/">all named</a>.</p><ul><li>North</li><li>South</li></ul>' },
    tides: [1, 2],
    season: "spring",
    topics: [term],
  };
  const items: string[] = [];
  for (const title of ["The harbour in the morning", "The harbour at night", "Boats"]) {
    const item = idIn(await tool(page, "content.create", { type, title: `${title} ${mark}`, values }));
    await tool(page, "content.publish", { type, id: item });
    items.push(item);
  }
  const [item = "", asked = ""] = items;
  await tool(page, "listing.create", { name: listing, label: `Stories ${mark}`, types: [type], page_size: 2, path: `/stories-${mark}` });

  // Its French version, written on the page that does that.
  await openDrawn(page, `/admin/content/content/${item}/translations/fr/new`);
  await page.getByLabel("Title", { exact: true }).fill(`Le port au matin ${mark}`);
  await page.getByLabel("Summary").fill("Le port vu de l’eau, tous les quais en vue.");
  await page.getByRole("checkbox", { name: "Published" }).check();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForURL((url) => !url.pathname.endsWith("/new"));
  await openDrawn(page, `/admin/content/content/${item}/translations`);
  const edit = await page.getByRole("row").filter({ hasText: "Français" }).getByRole("link", { name: "Edit" }).getAttribute("href");
  const french = idIn(edit ?? "");

  const sent = await page.request.post("/admin/media", {
    headers: await headers(page),
    multipart: { file: { name: "quay.png", mimeType: "image/png", buffer: PIXEL } },
  });
  const file = idIn(await sent.text());

  // Public cards, and the administrator's own.
  await openDrawn(page, "/admin/people/cards");
  await page.getByLabel("Public card pages").selectOption("chosen");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved the card settings.")).toBeVisible();
  await openDrawn(page, "/admin/account/card");
  const theirs = page.locator('#main a[href^="/cards/"]').first();
  if ((await theirs.count()) === 0) {
    await page.locator("#title").fill("Ada of the harbour");
    await page.locator("#published").check();
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByText(/Saved/).first()).toBeVisible();
    await openDrawn(page, "/admin/account/card");
  }
  const card = idIn((await theirs.getAttribute("href")) ?? "");
  const account = await firstOf(page, `/admin/people?q=${ADMIN_USER}`, "/admin/people");

  corlith("agent", "create", `helper-${mark}`, "--owner", ADMIN_USER);
  const agent = await firstOf(page, "/admin/agents", "/admin/agents");

  await openDrawn(page, "/admin/approvals");
  if ((await page.getByRole("button", { name: "Let tokens ask" }).count()) > 0) {
    await confirm(page, "Let tokens ask", "Let tokens ask");
  }
  // Only a token asks. Without the cookies of the page, which are an account's.
  const scopes = ["admin.access", "content.view_unpublished", `content.${type}.delete_any`].flatMap((scope) => ["--scopes", scope]);
  const token = /crlt_[0-9a-f]+_[0-9a-f]+/.exec(corlith("agent", "create-token", `helper-${mark}`, "--name", "Asks", ...scopes))?.[0] ?? "";
  const alone = await request.newContext({ baseURL: new URL(page.url()).origin, extraHTTPHeaders: { Authorization: `Bearer ${token}` } });
  const ask = { tool: "content.delete", input: { type, id: asked }, reason: "It is out of date." };
  const answer = await alone.post("/api/v1/tools/approval.ask", { data: ask });
  const wanted = await answer.text();
  expect(answer.ok(), wanted).toBe(true);
  await alone.dispose();

  // A draft that was not saved: what the preview shows.
  await draft(page, item);

  corlith("import", "run", place("export.xml", readFileSync(EXPORT, "utf8")), "--yes");
  const imported = await firstOf(page, "/admin/imports", "/admin/imports");
  const audit = await firstOf(page, "/admin/audit", "/admin/audit");
  // The site notes who tries passwords. Once is enough: it soon lets nobody from here try more.
  await openDrawn(page, "/admin/events");
  if ((await page.locator('#main a[href^="/admin/events/"]').count()) === 0) {
    const stranger = await request.newContext({ baseURL: new URL(page.url()).origin });
    await stranger.get("/login");
    const crumb = (await stranger.storageState()).cookies.find((cookie) => cookie.name === "XSRF-TOKEN")?.value ?? "";
    for (let attempt = 0; attempt < 12; attempt += 1) {
      await stranger.post("/login", {
        data: { identifier: `nobody-${mark}`, password: "not it" },
        headers: { "X-XSRF-TOKEN": decodeURIComponent(crumb) },
        maxRedirects: 0,
      });
    }
    await stranger.dispose();
  }
  const event = await firstOf(page, "/admin/events", "/admin/events");
  const job = await firstOf(page, "/admin/jobs", "/admin/jobs");
  return { type, item, french, set: madeSet, term, listing, file, account, card, agent, request: idIn(/"request":"[^"]+"/.exec(wanted)?.[0] ?? ""), imported, audit, event, job };
}
