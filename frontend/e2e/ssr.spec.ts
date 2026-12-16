import { execFileSync } from "node:child_process";
import path from "node:path";
import type { Page } from "@playwright/test";
import { createSubtype, expect, login, submit, test, unique } from "./support";

/**
 * Server-side rendering of public pages (the `ssr` service of compose.e2e.yaml): the HTML
 * carries the content, title and meta tags before any JavaScript runs, the browser hydrates
 * it without errors or CSP violations, the admin is never server-rendered, and everything
 * keeps working (rendered in the browser) when the render service is stopped.
 */

const COMPOSE_FILE = process.env.E2E_COMPOSE_FILE ?? path.resolve(import.meta.dirname, "../../compose.e2e.yaml");

function compose(...args: string[]): void {
  execFileSync("docker", ["compose", "-f", COMPOSE_FILE, ...args], { stdio: "inherit", timeout: 120_000 });
}

/** Console errors and uncaught exceptions (hydration mismatches are reported as errors). */
function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") {
      errors.push(message.text());
    }
  });
  page.on("pageerror", (error) => errors.push(error.message));
  return errors;
}

/** HTML-escaped as React and the head manager write text. */
function escaped(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

test.describe.serial("server-rendered public pages", () => {
  let entityPath = "";
  let title = "";

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    const subtype = await createSubtype(page, unique("Ssr"));
    title = unique("Rendered <story>");
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByLabel("Summary").fill("Visible without JavaScript");
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    // An Inertia visit: the address changes once the page has loaded.
    await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
    const id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";
    expect(id).not.toBe("");
    entityPath = `/content/${id}`;
    await page.close();
  });

  test("the HTML of a public page carries its content, title and meta tags", async ({ request }) => {
    const response = await request.get(entityPath);
    expect(response.status()).toBe(200);
    const html = await response.text();
    expect(html).toContain('<div data-server-rendered="true" id="app">');
    expect(html).toContain(`<h1>${escaped(title)}</h1>`);
    expect(html).toContain("Visible without JavaScript");
    expect(html).toMatch(new RegExp(`<title data-inertia="">${escaped(title).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} · [^<]+</title>`));
    // An item with no description has no description tag (docs/PAGES.md); a set one is covered
    // in paths.spec.ts. The canonical link comes from the layout.
    expect(html).toContain('<link rel="canonical" href="');
    expect(html).toContain(`<meta property="og:title" content="${escaped(title)}"`);
    // Exactly one title: the server's template title is replaced, not duplicated.
    expect(html.match(/<title/g)).toHaveLength(1);
    // The policy is unchanged: no inline script besides the JSON page data.
    expect(html.match(/<script(?![^>]*type="application\/json")(?![^>]*src=)[^>]*>/g)).toBeNull();
    expect(response.headers()["content-security-policy"]).toContain("script-src 'self';");

    const home = await (await request.get("/")).text();
    expect(home).toContain('<div data-server-rendered="true" id="app">');
    expect(home).toContain(escaped(title));
  });

  test("the page reads the same with JavaScript disabled", async ({ browser }) => {
    const context = await browser.newContext({ javaScriptEnabled: false });
    const page = await context.newPage();
    await page.goto(entityPath);
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
    await expect(page.getByText("Visible without JavaScript")).toBeVisible();
    await expect(page).toHaveTitle(new RegExp(`^${title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} · `));
    await page.goto("/");
    await expect(page.getByRole("link", { name: title })).toBeVisible();
    await context.close();
  });

  test("the browser hydrates without console errors or policy violations", async ({ page }) => {
    const errors = watchErrors(page);
    await page.goto(entityPath);
    // Timestamps switch from the server's UTC rendering to local time once hydrated.
    await expect(page.locator("time").first()).not.toHaveText(/UTC$/);
    // Client-side navigation works: the app is live, not just markup.
    await page.getByRole("link", { name: "Log in" }).click();
    await expect(page.getByLabel("Username or email")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("the admin is never rendered on the server", async ({ page }) => {
    await login(page);
    const html = await (await page.request.get("/admin")).text();
    expect(html).toContain('<div id="app"></div>');
    expect(html).not.toContain("data-server-rendered");
  });

  test("pages still work when the render service is stopped", async ({ page, request }) => {
    expect(await (await request.get("/healthz")).text()).toBe("ok\nssr: ok");
    compose("stop", "ssr");
    try {
      const health = await request.get("/healthz");
      expect(health.status()).toBe(200);
      expect(await health.text()).toBe("ok\nssr: unavailable");

      const response = await request.get(entityPath);
      expect(response.status()).toBe(200);
      const html = await response.text();
      expect(html).toContain('<div id="app"></div>');
      expect(html).not.toContain("data-server-rendered");

      const errors = watchErrors(page);
      await page.goto(entityPath);
      await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
      await expect(page).toHaveTitle(new RegExp(`^${title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} · `));
      expect(errors).toEqual([]);
    } finally {
      compose("up", "-d", "--wait", "ssr");
    }
  });
});
