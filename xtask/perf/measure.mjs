// Page weight and server-side render time of the default theme's home and item pages, and the
// weight of three pages of the administration (`cargo xtask perf`, which builds the frontend first). Node built-ins only.
//
// * Page weight: the HTML document (the server's shell around the render service's markup and
//   the page data), the frontend's entry script with its imported chunks and stylesheets (from
//   the Vite manifest), the theme's stylesheet and token stylesheet, and the page's interface
//   catalogue (the public English one); raw and gzip bytes.
// * Render time: the render service (`public/ssr/ssr.js`) started as the server starts it,
//   answering `POST /render` for the page object, timed round trip as the Rust server sees
//   it; the median and 95th percentile of RUNS renders after WARMUP.
//
// Other pages and another build can be weighed the same way: PERF_BUILD and PERF_SSR name the
// build's folder and render service, PERF_PAGES a JSON file of `{ name, page, module, loads,
// sheets }` (`loads`: modules the page fetches of itself; `sheets`: `{ href, css }` it links).
//
// Prints one JSON object on stdout; `cargo xtask perf` compares it with the budget.

import { spawn } from "node:child_process";
import { readFileSync, existsSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "../..");
const BUILD = process.env.PERF_BUILD ?? join(ROOT, "public/build");
const SSR = process.env.PERF_SSR ?? join(ROOT, "public/ssr/ssr.js");
const THEME_CSS = join(ROOT, "themes/harbour/assets/theme.css");
// The public English catalogue as the server serves it (compact JSON; `cargo xtask catalogues`
// writes it pretty-printed for the frontend's tests): fetched once per language and cached.
const CATALOGUE_FILE = join(ROOT, "frontend/src/test/catalogues/en.public.json");
const ADMIN_CATALOGUE_FILE = join(ROOT, "frontend/src/test/catalogues/en.admin.json");
const RUNS = Number(process.env.PERF_RUNS ?? 200);
const WARMUP = 20;
const PORT = 13800 + Math.floor(Math.random() * 100);

function sizes(bytes) {
  return { raw: bytes.length, gzip: gzipSync(bytes, { level: 6 }).length };
}

/**
 * The entry's script and the page component's chunk (loaded at once on a first visit), the
 * chunks the page `loads` itself, their static imports and every stylesheet they pull in.
 */
function assets(pageModule, loads = []) {
  const manifest = JSON.parse(readFileSync(join(BUILD, ".vite/manifest.json"), "utf8"));
  const seen = new Set();
  const files = [];
  const visit = (key) => {
    if (seen.has(key) || manifest[key] === undefined) return;
    seen.add(key);
    const chunk = manifest[key];
    files.push(chunk.file);
    for (const css of chunk.css ?? []) files.push(css);
    for (const imported of chunk.imports ?? []) visit(imported);
  };
  visit("src/main.tsx");
  if (manifest[pageModule] === undefined) throw new Error(`${pageModule} is not in the build`);
  visit(pageModule);
  loads.forEach(visit);
  return [...new Set(files)].map((file) => ({ file, ...sizes(readFileSync(join(BUILD, file))) }));
}

const SITE = { name: "Corlith" };
const ANONYMOUS = { user: null, roles: ["anonymous"], permissions: [], is_admin: false };
const THEME = {
  id: "harbour",
  version: "1.0.0",
  preview: false,
  stylesheets: ["/theme-assets/harbour/0123456789abcdef/theme.css"],
  tokens: "/theme-tokens/harbour/0123456789abcdef.css",
  classes: ["theme-banded_header", "theme-density-comfortable"],
  zones: ["announcement", "header", "navigation", "feature", "before_content", "after_content", "sidebar_end", "footer"],
  arrangements: { home: "single", item: "sidebar_end", term: "sidebar_end", error: "single", account: "single" },
  logo: null,
};
const link = (id, title) => ({ id, title, href: `/${id}`, external: false, active: false, in_trail: false, children: [] });
const LAYOUT = {
  canonical_url: "https://example.org/",
  menus: { main: [link("about", "About"), link("news", "News"), link("contact", "Contact")], footer: [link("privacy", "Privacy")] },
  breadcrumbs: [{ title: "Home", href: null }],
  meta: { title: "Corlith", description: "", noindex: false, og: { title: "Corlith", description: "", type: "website", url: "https://example.org/", site_name: "Corlith" } },
  zones: {
    sidebar_end: [{ kind: "text", id: "hours", title: "Opening hours", text: "Monday to Friday, 9 to 5." }],
    footer: [{ kind: "text", id: "contact", title: "Contact", text: "hello@example.org" }],
  },
};
const PARAGRAPH = "A harbour is a sheltered body of water where ships can be docked. ".repeat(6).trim();

function entity(index) {
  const id = `0190a000-0000-7000-8000-${String(index).padStart(12, "0")}`;
  return {
    id,
    entity_type: "content",
    subtype: "article",
    title: `Article ${index}`,
    published: true,
    owner: "editor",
    updated_at: "2026-12-01T09:00:00Z",
    revision_id: id,
    created_at: "2026-12-01T09:00:00Z",
    fields: { body: PARAGRAPH },
  };
}

function tree(id, presentation, paragraphs) {
  return {
    entity_type: "content",
    subtype: "article",
    id,
    presentation,
    items: [
      {
        kind: "field",
        key: "body",
        field: "body",
        label: "Body",
        label_position: "none",
        multiple: false,
        values: [{ kind: "composition", parts: Array.from({ length: paragraphs }, () => ({ part: "paragraph", runs: [{ text: PARAGRAPH }] })) }],
      },
    ],
  };
}

function page(component, props, url) {
  return {
    component,
    props: { site: SITE, auth: ANONYMOUS, menu: [], errors: {}, theme: THEME, ...props },
    url,
    version: "perf",
    encryptHistory: false,
    clearHistory: false,
  };
}

const items = Array.from({ length: 10 }, (_, index) => entity(index + 1));
const HOME = page(
  "Site/Home",
  {
    items: { items, total: 40, limit: 10, offset: 0 },
    displays: Object.fromEntries(items.map((item) => [item.id, tree(item.id, "summary", 1)])),
    markup: {},
    media: {},
    urls: Object.fromEntries(items.map((item) => [item.id, `/content/${item.id}`])),
    layout: LAYOUT,
  },
  "/",
);
const article = entity(1);
const ITEM = page(
  "Site/Entity",
  {
    subtype: { entity_type: "content", name: "article", label: "Article", description: "", fields: [] },
    entity: article,
    display: tree(article.id, "full", 12),
    markup: {},
    media: {},
    urls: {},
    layout: { ...LAYOUT, breadcrumbs: [{ title: "Home", href: "/" }, { title: article.title, href: null }] },
  },
  `/content/${article.id}`,
);

async function waitForService() {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${PORT}/health`);
      if (response.ok) return;
    } catch {
      // not up yet
    }
    await new Promise((done) => setTimeout(done, 100));
  }
  throw new Error("the render service did not start");
}

let CATALOGUE = null;

async function render(pageObject) {
  const started = process.hrtime.bigint();
  // As the server posts it: the page, and the catalogue it is shown with.
  const response = await fetch(`http://127.0.0.1:${PORT}/render`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ ...pageObject, catalogue: CATALOGUE, catalogueHash: "perf" }),
  });
  const output = await response.json();
  const millis = Number(process.hrtime.bigint() - started) / 1e6;
  if (!response.ok) throw new Error(`render failed: ${response.status}`);
  return { output, millis };
}

function percentile(values, fraction) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * fraction))];
}

async function measure(name, pageObject, pageModule, theme, catalogue, { loads = [], sheets = [] } = {}) {
  const files = [...assets(pageModule, loads), ...sheets.map(({ href, css }) => ({ file: href, sheet: true, ...sizes(Buffer.from(css)) }))];
  const shared = {
    raw: files.reduce((sum, file) => sum + file.raw, 0) + theme.raw + catalogue.raw,
    gzip: files.reduce((sum, file) => sum + file.gzip, 0) + theme.gzip + catalogue.gzip,
    tags:
      `<link rel="preload" href="/interface/en/public.0123456789abcdef.json" as="fetch" crossorigin="anonymous" data-messages="">\n` +
      files.map((file) => (file.sheet ? `<link rel="stylesheet" href="${file.file}">\n` : `<link href="/build/${file.file}">\n`)).join(""),
  };
  const times = [];
  let output = null;
  for (let run = 0; run < WARMUP + RUNS; run += 1) {
    const result = await render(pageObject);
    output = result.output;
    if (run >= WARMUP) times.push(result.millis);
  }
  // The document as the server writes it: shell, kept head elements, page data, root markup.
  const html = Buffer.from(
    `<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1">\n${(output.head ?? []).join("\n")}\n${shared.tags}</head>\n<body>\n<script data-page="app" type="application/json">${JSON.stringify(pageObject)}</script>\n<div data-server-rendered="true" id="app">${output.body}</div>\n</body>\n</html>\n`,
  );
  const htmlSize = sizes(html);
  const of = (kind) => files.filter((file) => file.file.endsWith(kind)).reduce((sum, file) => sum + file.gzip, 0);
  const raw = htmlSize.raw + shared.raw;
  const gzip = htmlSize.gzip + shared.gzip;
  return {
    page: name,
    html_bytes: htmlSize.raw,
    html_gzip_bytes: htmlSize.gzip,
    total_bytes: raw,
    total_gzip_bytes: gzip,
    script_gzip_bytes: of(".js"),
    style_gzip_bytes: of(".css") + theme.gzip,
    ssr_ms_p50: Number(percentile(times, 0.5).toFixed(2)),
    ssr_ms_p95: Number(percentile(times, 0.95).toFixed(2)),
    catalogue_gzip_bytes: catalogue.gzip,
    runs: RUNS,
    assets: files,
  };
}

/** A page of the administration, drawn in the browser: its scripts and stylesheets, and the catalogue. */
function administration(name, pageModule, catalogue) {
  const files = assets(pageModule);
  const of = (kind) => files.filter((file) => file.file.endsWith(kind)).reduce((sum, file) => sum + file.gzip, 0);
  return {
    page: name,
    total_bytes: files.reduce((sum, file) => sum + file.raw, 0) + catalogue.raw,
    total_gzip_bytes: files.reduce((sum, file) => sum + file.gzip, 0) + catalogue.gzip,
    script_gzip_bytes: of(".js"),
    style_gzip_bytes: of(".css"),
    catalogue_gzip_bytes: catalogue.gzip,
    assets: files,
  };
}

async function main() {
  for (const required of [join(BUILD, ".vite/manifest.json"), SSR, THEME_CSS, CATALOGUE_FILE, ADMIN_CATALOGUE_FILE]) {
    if (!existsSync(required)) throw new Error(`missing ${required}: build the frontend first (cargo xtask perf does)`);
  }
  const css = sizes(readFileSync(THEME_CSS));
  // The token stylesheet of the default settings is about half a kilobyte; counted as written.
  const tokens = sizes(Buffer.from(".corlith-site{" + "--corlith-text:#1c2430;".repeat(9) + "}"));
  const theme = { raw: css.raw + tokens.raw, gzip: css.gzip + tokens.gzip };
  // As the server sends a page that shows none of what only some pages do (`*_PAGE_PREFIXES` in
  // corlith-i18n).
  const without = (file, list) => {
    const rust = readFileSync(join(ROOT, "crates/corlith-i18n/src/compile.rs"), "utf8");
    const body = new RegExp(`${list}: &\\[&str\\] =\\s*&\\[([^\\]]*)\\]`).exec(rust)?.[1];
    if (body === undefined) throw new Error(`no ${list} in corlith-i18n`);
    const prefixes = [...body.matchAll(/"([^"]+)"|DESIGNER_PREFIX/g)].map((match) => match[1] ?? "admin-design-");
    const whole = JSON.parse(readFileSync(file, "utf8"));
    whole.m = Object.fromEntries(Object.entries(whole.m).filter(([id]) => !prefixes.some((prefix) => id.startsWith(prefix))));
    return whole;
  };
  CATALOGUE = without(CATALOGUE_FILE, "PUBLIC_PAGE_PREFIXES");
  const catalogue = sizes(Buffer.from(JSON.stringify(CATALOGUE)));
  const adminCatalogue = sizes(Buffer.from(JSON.stringify(without(ADMIN_CATALOGUE_FILE, "ADMIN_PAGE_PREFIXES"))));
  const service = spawn(process.execPath, [SSR], {
    env: { ...process.env, SSR_PORT: String(PORT), SSR_HOST: "127.0.0.1", NODE_ENV: "production" },
    stdio: "ignore",
  });
  try {
    await waitForService();
    const others = process.env.PERF_PAGES === undefined ? [] : JSON.parse(readFileSync(process.env.PERF_PAGES, "utf8"));
    const pages = [
      await measure("home", HOME, "src/pages/Site/Home.tsx", theme, catalogue),
      await measure("item", ITEM, "src/pages/Site/Entity.tsx", theme, catalogue),
      administration("dashboard", "src/pages/Admin/Dashboard.tsx", adminCatalogue),
      administration("content list", "src/pages/Admin/Content/Index.tsx", adminCatalogue),
      administration("editor", "src/pages/Admin/Content/Form.tsx", adminCatalogue),
    ];
    for (const { name, page: sent, module, ...more } of others) {
      pages.push(await measure(name, sent, module, theme, catalogue, more));
    }
    process.stdout.write(`${JSON.stringify({ node: process.version, theme_css: css, pages }, null, 2)}\n`);
  } finally {
    service.kill();
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exit(1);
});
