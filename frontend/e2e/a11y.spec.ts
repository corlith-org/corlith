import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, login, test } from "./support";

const PUBLIC_PAGES = ["/", "/login"];
const ADMIN_PAGES = [
  "/admin",
  "/admin/content/content",
  "/admin/structure",
  "/admin/structure/content/new",
  "/admin/people",
  "/admin/people/new",
  "/admin/people/permissions",
  "/admin/plugins",
  "/admin/config",
  "/admin/audit",
  "/admin/approvals",
  "/admin/imports",
  "/admin/assistant",
  "/admin/jobs",
  "/admin/caches",
];

async function scan(page: Page, path: string): Promise<void> {
  await page.goto(path);
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
  expect(results.violations.map((violation) => `${violation.id}: ${violation.help}`), path).toEqual([]);
}

test.describe("accessibility (axe)", () => {
  for (const path of PUBLIC_PAGES) {
    test(`public ${path}`, async ({ page }) => {
      await scan(page, path);
    });
  }

  for (const scheme of ["light", "dark"] as const) {
    test.describe(`${scheme} colour scheme`, () => {
      test.use({ colorScheme: scheme });
      for (const path of ADMIN_PAGES) {
        test(`admin ${path}`, async ({ page }) => {
          await login(page);
          await scan(page, path);
        });
      }
    });
  }
});
