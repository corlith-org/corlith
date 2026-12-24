import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import path from "node:path";
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./support";

/**
 * `corlith setup` on a server nobody has set up: the `setup` service of the end-to-end stack, or,
 * with `E2E_SETUP_URL` and `E2E_SETUP_CODE_FILE`, one that runs elsewhere. It can be set up once,
 * so the tests go on from each other.
 */

const SETUP_URL = process.env.E2E_SETUP_URL ?? "http://127.0.0.1:18281";
const COMPOSE_FILE = process.env.E2E_COMPOSE_FILE ?? path.resolve(import.meta.dirname, "../../compose.e2e.yaml");
const PASSWORD = "a-harbour-full-of-quiet-boats";

/** The code, from the file only whoever runs the server can read. */
function setupCode(): string {
  const file = process.env.E2E_SETUP_CODE_FILE;
  if (file !== undefined) {
    return readFileSync(file, "utf8").trim();
  }
  const args = ["compose", "-f", COMPOSE_FILE, "exec", "-T", "setup", "cat", "/app/storage/plugins/.setup-code"];
  return execFileSync("docker", args, { encoding: "utf8", timeout: 60_000 }).trim();
}

async function accessible(page: Page): Promise<void> {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
    expect(
      results.violations.map((violation) => `${violation.id}: ${violation.help}`),
      `${page.url()} ${colorScheme}`,
    ).toEqual([]);
  }
}

const next = (page: Page) => page.getByRole("button", { name: "Continue" }).click();
const heading = (page: Page, name: string) => expect(page.getByRole("heading", { level: 1, name })).toBeVisible();

test.describe.serial("setting a new site up", () => {
  test.use({ baseURL: SETUP_URL, locale: "en-GB" });

  test("before the code every address says only that there is no site", async ({ request }) => {
    for (const address of ["/", "/admin", "/login", "/healthz", "/build/.vite/manifest.json"]) {
      const response = await request.get(address);
      expect(response.status(), address).toBe(503);
      expect(await response.text(), address).toBe("This site is not set up yet.\n");
    }
  });

  test("the code is asked for without JavaScript", async ({ browser }) => {
    const context = await browser.newContext({ javaScriptEnabled: false, baseURL: SETUP_URL, locale: "en-GB" });
    const page = await context.newPage();
    await page.goto("/setup");
    await page.getByRole("link", { name: "Français" }).click();
    await expect(page.getByRole("heading", { name: "Installer votre site" })).toBeVisible();
    await page.getByRole("link", { name: "English" }).click();
    await page.getByLabel("Setup code").fill("AAAA-AAAA-AAAA-AAAA");
    await page.getByRole("button", { name: "Continue" }).click();
    await expect(page.getByLabel("Setup code")).toHaveAccessibleDescription(/This is not the code/);
    await expect(page.getByLabel("Setup code")).toBeFocused();
    await context.close();
  });

  test("a site is made step by step, and its administrator is signed in", async ({ page }) => {
    test.setTimeout(180_000);
    await page.goto("/setup");
    await accessible(page);
    await page.getByLabel("Setup code").fill(setupCode());
    await page.keyboard.press("Enter");

    await heading(page, "Language");
    await accessible(page);
    await next(page);

    await heading(page, "Database");
    await accessible(page);
    // A mistake is said at its answer, which has the keyboard.
    await page.getByRole("radio", { name: "PostgreSQL" }).check();
    await page.getByLabel("Server").fill("127.0.0.1");
    await page.getByLabel("Port").fill("no number");
    await page.getByLabel("Name of the database").fill("site");
    await page.getByLabel("Username").fill("me");
    await page.getByLabel("Password").fill("not told again");
    await next(page);
    await expect(page.getByLabel("Port")).toHaveAccessibleDescription(/A port is a number/);
    await expect(page.getByLabel("Port")).toBeFocused();
    await accessible(page);
    await page.getByRole("radio", { name: "SQLite" }).check();
    await next(page);

    await heading(page, "Site");
    await accessible(page);
    await page.getByLabel("Name of the site").fill("Harbour");
    await expect(page.getByLabel("Address", { exact: true })).toHaveValue(new URL(SETUP_URL).origin);
    await page.getByLabel("Use the site without encryption").check();
    await page.getByLabel("Time zone").fill("Europe/Paris");
    await next(page);

    await heading(page, "Mail");
    await accessible(page);
    await next(page);
    await heading(page, "Starting point");
    await page.getByRole("radio", { name: "A small example" }).check();
    await accessible(page);
    await next(page);

    // The page can be left and opened again: the answers are still there.
    await heading(page, "Administrator");
    await page.reload();
    await heading(page, "Administrator");
    await accessible(page);
    await page.getByLabel("Username").fill("ada");
    await page.getByLabel("Email address").fill("ada@example.com");
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Set up the site" }).click();

    await page.waitForURL("**/admin", { timeout: 120_000 });
    await expect(page.getByText("Your site is set up. What is left to do")).toBeVisible();
    await expect(page.getByRole("link", { name: "Turn on two-step sign-in" })).toBeVisible();
    await expect(page.getByRole("link", { name: "Write a first item" })).toHaveCount(0);
    await accessible(page);
  });

  test("afterwards there is a site and no setup", async ({ page, request }) => {
    expect((await request.get("/healthz")).status()).toBe(200);
    expect((await request.get("/setup")).status()).toBe(404);
    await page.goto("/");
    await expect(page).toHaveTitle(/Harbour/);
  });
});
