/**
 * The designer as a site serves it: the production build of the whole frontend, the page's props
 * as the server sends them, the production policy — and no server behind it, so every answer to a
 * save is the test's to choose.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page, Route } from "@playwright/test";
import { BAKERY, designProps, LOAF } from "../../src/test/design";
import { adminAnswer } from "../../src/test/library";
import type { DesignedComposition, DesignEditProps } from "../../src/types/design";
import type { ServedTheme } from "../design-proofs/pages";
import { oneLayer } from "../design-proofs/layers";
import { png } from "../design-proofs/png";
import { built, REPOSITORY, serve, type Site } from "../design-proofs/server";

export const PATH = "/admin/content/content/0190a000-0000-7000-8000-000000000001/design";
const theme = JSON.parse(readFileSync(join(REPOSITORY, "crates/corlith-design/samples/themes/harbour.json"), "utf8")) as ServedTheme;
const catalogue = readFileSync(join(REPOSITORY, "frontend/src/test/catalogues/en.admin.json"), "utf8");
export function props(value: DesignedComposition = BAKERY, more: Partial<DesignEditProps> = {}): DesignEditProps {
  const given = designProps(value, more);
  // This server knows a picture by the end of its name.
  const files = Object.fromEntries(Object.entries(given.canvas.files).map(([id, file]) => [id, { ...file, url: file.url.endsWith(".png") ? file.url : `${file.url}.png` }]));
  return { ...given, canvas: { ...given.canvas, files, theme: { ...given.canvas.theme, id: theme.id, classes: theme.classes } } };
}

const escaped = (json: string) => json.replaceAll("<", "\\u003c");

/** The document the server answers with. `dir` is the interface's writing direction. */
export function documentOf(site: { script: string; style: string }, page: DesignEditProps, dir: "ltr" | "rtl" = "ltr"): string {
  const object = {
    component: "Admin/Design/Edit",
    props: {
      site: { name: "Bakery" },
      auth: { user: { id: "0190a000-0000-7000-8000-000000000002", username: "admin", email: "admin@example.org" }, roles: ["administrator"], permissions: [], is_admin: true },
      menu: [],
      errors: {},
      language: { code: "en", dir, enabled: [{ code: "en", name: "English", dir: "ltr" }, { code: "ar", name: "العربية", dir: "rtl" }] },
      ...page,
    },
    url: PATH,
    version: "test",
    flash: {},
    rescuedProps: [],
    encryptHistory: false,
    clearHistory: false,
  };
  return `<!DOCTYPE html><html lang="en"${dir === "rtl" ? ' dir="rtl"' : ""}><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Design</title><link rel="stylesheet" href="${site.style}"><link rel="preload" as="fetch" data-messages href="/messages.json" crossorigin="use-credentials"></head><body><div id="app"></div><script data-page="app" type="application/json">${escaped(JSON.stringify(object))}</script><script type="module" src="${site.script}"></script></body></html>`;
}

export interface DesignSite extends Site {
  /** Serve the designer with these props from now on. */
  show: (page: DesignEditProps, dir?: "ltr" | "rtl") => void;
}

export async function designSite(): Promise<DesignSite> {
  const app = await built("src/main.tsx");
  const files = new Map<string, string | Buffer>(app.files);
  const sheets = oneLayer({ app: String(app.files.get(app.style)), tokens: theme.tokens, theme: theme.stylesheet });
  files.set(app.style, sheets.app);
  files.set("/tokens.css", sheets.tokens);
  files.set("/theme.css", sheets.theme);
  files.set("/messages.json", catalogue);
  files.set(`/files/${LOAF}.png`, png(240, 120));
  // The account's preferences are kept here too, for a page that is loaded anew.
  let shown: Parameters<DesignSite["show"]> | null = null;
  const site = await serve(files, (path, body) => {
    if (path === "/admin/design/prefs" && shown !== null) {
      const { prefs } = JSON.parse(body) as { prefs: Record<string, unknown> };
      files.set(PATH, documentOf(app, { ...shown[0], prefs }, shown[1]));
    }
  });
  return {
    ...site,
    show: (page, dir) => {
      shown = [page, dir];
      files.set(PATH, documentOf(app, page, dir));
    },
  };
}

/** What the editor sent, and how the test answers: the next answer is the first of `answers`, else a good one. */
export interface Saves {
  drafts: { value: DesignedComposition; revision_id: string }[];
  published: { value: DesignedComposition; revision_id: string; published: boolean }[];
  answers: ((route: Route) => Promise<void>)[];
}

export async function answerSaves(page: Page): Promise<Saves> {
  const saves: Saves = { drafts: [], published: [], answers: [] };
  let revision = 1;
  await page.route(`**${PATH}{,/working-copy,/working-copy/discard}`, async (route) => {
    if (route.request().method() !== "POST") {
      await route.fallback();
      return;
    }
    const answer = saves.answers.shift();
    if (answer !== undefined) {
      await answer(route);
      return;
    }
    const body = route.request().postDataJSON() as Saves["published"][number];
    const saved_at = new Date().toISOString();
    if (route.request().url().endsWith("/working-copy")) {
      saves.drafts.push(body);
      await route.fulfill({ json: { saved_at, conflict: false } });
    } else if (route.request().url().endsWith("/discard")) {
      await route.fulfill({ json: { discarded: true } });
    } else {
      saves.published.push(body);
      revision += 1;
      await route.fulfill({ json: { revision_id: `0190a000-0000-7000-8000-0000000000b${revision}`, published: body.published, saved_at } });
    }
  });
  return saves;
}

/** The admin's lists of files, menus, listings and terms, and a drawing for every picture of the site. */
export async function answerLists(page: Page) {
  await page.route(/\/admin\/(?:media|listings|menus|terms|structure|references)\b/, async (route) => {
    const url = new URL(route.request().url());
    const answer = adminAnswer(url.pathname + url.search);
    await (answer === null ? route.fulfill({ status: 404 }) : route.fulfill({ json: answer }));
  });
  await page.route("**/files/*", async (route) => {
    const hue = Number(route.request().url().slice(-1)) * 40;
    await route.fulfill({ contentType: "image/svg+xml", body: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 400"><rect width="600" height="400" fill="hsl(${hue} 45% 70%)"/><circle cx="300" cy="230" r="120" fill="hsl(${hue} 50% 45%)"/></svg>` });
  });
}

/** Paste into the canvas what `data` has, as the browser's own event with the program's formats. */
export async function paste(page: Page, data: Record<string, string>) {
  await page.evaluate((given) => {
    const inside = document.querySelector<HTMLIFrameElement>('iframe[title="Page canvas"]')?.contentDocument;
    const view = inside?.defaultView;
    if (inside === null || inside === undefined || view === null || view === undefined) {
      throw new Error("there is no canvas");
    }
    const event = new view.Event("paste", { bubbles: true, cancelable: true });
    // Engines differ in whether a made event may carry data; the reader only asks for these.
    Object.defineProperty(event, "clipboardData", { value: { files: [], types: Object.keys(given), getData: (type: string) => given[type] ?? "" } });
    (inside.querySelector(".canvas-focus") ?? inside.body).dispatchEvent(event);
  }, data);
}
