import AxeBuilder from "@axe-core/playwright";
import { existsSync } from "node:fs";
import type { Page } from "@playwright/test";
import { ADMIN_PASSWORD, confirm, expect, login, logout, openDrawn, test, unique } from "./support";

/**
 * The default theme (`themes/harbour`), packed and signed with the dev key by
 * `cargo xtask package-plugins` (and by `cargo xtask e2e`). The server must trust that key.
 */
const PACKAGE = process.env.E2E_THEME_PACKAGE ?? "../target/plugins/harbour.tar.gz";

/** Install, enable and use the default theme (idempotent: an earlier run may have done it). */
async function useDefaultTheme(page: Page): Promise<void> {
  await login(page);
  await openDrawn(page, "/admin/themes");
  const card = page.getByRole("article", { name: /^Harbour/ });
  if ((await card.count()) === 0) {
    await page.getByLabel("Theme package").setInputFiles(PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    await expect(card).toBeVisible();
  }
  const enable = card.getByRole("button", { name: "Review and enable" });
  if ((await enable.count()) > 0) {
    await enable.click();
    const dialog = page.getByRole("dialog", { name: "Enable Harbour?" });
    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await dialog.getByRole("button", { name: "Enable theme" }).click();
    await expect(card.getByText("Enabled")).toBeVisible();
  }
  const use = card.getByRole("button", { name: "Use on the site" });
  if ((await use.count()) > 0) {
    await use.click();
    await expect(card.getByText("Used by the site")).toBeVisible();
  }
}

function described(results: Awaited<ReturnType<AxeBuilder["analyze"]>>): string[] {
  return results.violations.map(
    (violation) => `${violation.id}: ${violation.help} (${violation.nodes.map((node) => node.target.join(" ")).join(", ")})`,
  );
}

async function scan(page: Page, path: string): Promise<void> {
  await page.goto(path);
  // Authors' own markup (formatted text: the text-formats spec saves hostile markup on purpose,
  // an image without `alt` among it) is the author's, not the theme's: the full scan covers the
  // rest.
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .exclude(".formatted-text")
    .analyze();
  expect(described(results), path).toEqual([]);
  // The colours of formatted text are the theme's, not the author's: contrast is scanned
  // everywhere, formatted text included (fourteenth review E11).
  const contrast = await new AxeBuilder({ page }).withRules(["color-contrast"]).analyze();
  expect(described(contrast), `${path} (contrast)`).toEqual([]);
}

test.describe("themes", () => {
  test.skip(!existsSync(PACKAGE), `theme package not found at ${PACKAGE} (set E2E_THEME_PACKAGE)`);

  test("a theme is installed, reviewed, enabled and used, without breaking the content security policy", async ({ page, browser }) => {
    await useDefaultTheme(page);
    // Visitors see it: the themed root, the theme's stylesheet from this site, the token stylesheet.
    const visitor = await browser.newPage();
    await visitor.goto("/");
    await expect(visitor.locator(".corlith-site.corlith-themed")).toBeVisible();
    await expect(visitor.locator('link[data-theme-style][href^="/theme-assets/harbour/"]')).toHaveCount(1);
    await expect(visitor.locator('link[data-theme-style][href^="/theme-tokens/harbour/"]')).toHaveCount(1);
    // The coloured header band of the default settings: the accent colour.
    await expect(visitor.locator(".site-header")).toHaveCSS("background-color", "rgb(14, 90, 99)");
    // The item pages carry a sidebar arrangement.
    const response = await visitor.request.get(
      (await visitor.locator('link[data-theme-style][href^="/theme-assets/"]').getAttribute("href")) ?? "/missing",
    );
    expect(response.headers()["content-type"]).toBe("text/css; charset=utf-8");
    expect(response.headers()["x-content-type-options"]).toBe("nosniff");
    expect(response.headers()["cache-control"]).toContain("immutable");
    expect(await response.text()).not.toContain("@import");
    await visitor.close();
  });

  test("sign-in pages show the theme's layout but never its stylesheets", async ({ page }) => {
    await useDefaultTheme(page);
    await logout(page);
    await page.goto("/login");
    await expect(page.locator(".corlith-site")).toBeVisible();
    await expect(page.locator(".corlith-site")).not.toHaveClass(/corlith-themed/);
    await expect(page.locator('link[data-theme-style][href^="/theme-assets/"]')).toHaveCount(0);
    await expect(page.locator('link[data-theme-style][href^="/theme-tokens/"]')).toHaveCount(1);
    await expect(page.getByLabel("Password")).toBeVisible();
    // The admin never carries a theme, even after a public page was visited in the same tab.
    await page.goto("/");
    await login(page);
    await page.goto("/admin");
    await expect(page.locator("link[data-theme-style]")).toHaveCount(0);
  });

  test("a preview is seen only in its own session", async ({ page, browser }) => {
    await useDefaultTheme(page);
    await page.getByRole("button", { name: "Use the built-in look" }).click();
    await expect(page.getByText("The site uses the built-in look.")).toBeVisible();
    const card = page.getByRole("article", { name: /^Harbour/ });
    await card.getByRole("button", { name: "Preview" }).click();
    await page.waitForURL("/");
    await expect(page.getByRole("status").filter({ hasText: "You are previewing the theme harbour" }).first()).toBeVisible();
    await expect(page.locator(".corlith-themed")).toBeVisible();
    // Another browser (a visitor) sees the built-in look.
    const visitor = await browser.newPage();
    await visitor.goto("/");
    await expect(visitor.locator(".corlith-themed")).toHaveCount(0);
    await visitor.close();
    await page.getByRole("button", { name: "End preview" }).click();
    await page.waitForURL("/admin/themes");
    await card.getByRole("button", { name: "Use on the site" }).click();
    await expect(card.getByText("Used by the site")).toBeVisible();
  });

  test("settings are contrast-checked when saved", async ({ page }) => {
    await useDefaultTheme(page);
    await page.getByRole("article", { name: /^Harbour/ }).getByRole("link", { name: "Settings" }).click();
    await expect(page.getByRole("heading", { name: "Settings of harbour" })).toBeVisible();
    const text = page.getByRole("textbox", { name: "Text", exact: true });
    await text.fill("#eeeeee");
    await expect(page.getByText(/Text on Background: .* \(too low\)/)).toBeVisible();
    await page.getByRole("button", { name: "Save settings" }).click();
    await expect(page.getByText(/WCAG AA needs at least 4.5:1/).first()).toBeVisible();
    await text.fill("#111111");
    await page.getByRole("button", { name: "Save settings" }).click();
    await expect(page.getByText("Saved the settings of the theme harbour.")).toBeVisible();
    await text.fill("#1c2430");
    await page.getByRole("button", { name: "Save settings" }).click();
    await expect(page.getByText("Saved the settings of the theme harbour.")).toBeVisible();
  });

  test("keyboard: the skip link and visible focus", async ({ page }) => {
    await useDefaultTheme(page);
    await logout(page);
    await page.goto("/");
    await page.keyboard.press("Tab");
    const skip = page.getByRole("link", { name: "Skip to main content" });
    await expect(skip).toBeFocused();
    await expect(skip).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(page.locator("#main")).toBeFocused();
    await page.keyboard.press("Tab");
    const focused = page.locator(":focus-visible");
    await expect(focused).toHaveCSS("outline-style", "solid");
    // Corlith's own indicator, beside the themed root, rings the focused element (fifteenth
    // review F3): visible, outside `.corlith-site`, around the element's box.
    const ring = page.locator("body > #app .corlith-focus-ring");
    await expect(ring).toBeVisible();
    await expect(page.locator(".corlith-site .corlith-focus-ring")).toHaveCount(0);
    const box = await focused.boundingBox();
    const around = await ring.boundingBox();
    expect(box).not.toBeNull();
    expect(around).not.toBeNull();
    if (box !== null && around !== null) {
      expect(around.x).toBeLessThan(box.x);
      expect(around.y).toBeLessThan(box.y);
      expect(around.x + around.width).toBeGreaterThan(box.x + box.width);
    }
  });

  test.describe("accessibility of the default theme's pages (axe)", () => {
    for (const scheme of ["light", "dark"] as const) {
      test(`${scheme} colour scheme`, async ({ page, browser }) => {
        await useDefaultTheme(page);
        // An item page to scan.
        await page.goto("/admin/content/content/new/article");
        const title = unique("Themed article");
        await page.getByLabel("Title", { exact: true }).fill(title);
        await page.getByRole("checkbox", { name: "Published" }).check();
        await page.getByRole("button", { name: "Save" }).click();
        await expect(page.getByText(/Saved|Created/).first()).toBeVisible();
        await page.goto("/");
        const itemHref = await page.getByRole("link", { name: title }).getAttribute("href");
        // Axe needs a page of a context of its own.
        const context = await browser.newContext({ colorScheme: scheme });
        const visitor = await context.newPage();
        for (const path of ["/", itemHref ?? "/", "/login", "/no-such-page"]) {
          await scan(visitor, path);
        }
        await context.close();
      });
    }
  });

  test("the themes page itself is accessible and a theme can be removed and reinstalled", async ({ page }) => {
    await useDefaultTheme(page);
    await scan(page, "/admin/themes");
    await page.getByRole("button", { name: "Use the built-in look" }).click();
    await confirm(page, "Uninstall Harbour", "Uninstall");
    await expect(page.getByRole("article", { name: /^Harbour/ })).toHaveCount(0);
    await useDefaultTheme(page);
  });
});
