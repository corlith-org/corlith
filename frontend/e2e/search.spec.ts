import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, login, logout, submit, test, unique } from "./support";

/**
 * Site search: an administrator writes a published and an unpublished article sharing one
 * word; once the index caught up (the stack's job workers update it), an anonymous visitor
 * finds the published one only, with the word marked, and an editor finds both in the
 * content list.
 */

// Letters and digits only: one search word.
const token = `w${unique("s").slice(2).replace(/[^a-z0-9]/g, "")}`;
const published = `Garden ${token} notes`;
const draft = `Draft ${token} plans`;

async function article(page: Page, title: string, isPublished: boolean): Promise<void> {
  await page.goto("/admin/content/content/new/article");
  await page.getByLabel("Title", { exact: true }).fill(title);
  const box = page.getByRole("checkbox", { name: "Published" });
  if (isPublished) {
    await box.check();
  } else {
    await box.uncheck();
  }
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
}

test.describe.serial("search", () => {
  test("an administrator writes two articles and finds both in the content list", async ({ page }) => {
    await login(page);
    await article(page, published, true);
    await article(page, draft, false);
    await expect(async () => {
      await page.goto(`/admin/content/content?text=${token}`);
      await expect(page.getByRole("link", { name: published, exact: true })).toBeVisible({ timeout: 1000 });
      await expect(page.getByRole("link", { name: draft, exact: true })).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 30_000 });
    await expect(page.getByRole("searchbox", { name: "Search text" })).toHaveValue(token);
    await logout(page);
  });

  test("an anonymous visitor finds only the published article, its word marked", async ({ page }) => {
    await page.goto("/search");
    await expect(page.getByRole("heading", { level: 1, name: "Search" })).toBeVisible();
    await page.getByRole("searchbox", { name: "Search for" }).fill(token);
    await page.getByRole("button", { name: "Search" }).click();
    await expect(page).toHaveURL(new RegExp(`/search\\?q=${token}$`));
    await expect(async () => {
      await page.goto(`/search?q=${token}`);
      await expect(page.getByRole("link", { name: published, exact: true })).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 30_000 });
    await expect(page.locator(".search__status")).toHaveText("1 result");
    await expect(page.getByText(draft)).toHaveCount(0);
    await expect(page.locator("mark", { hasText: token }).first()).toBeVisible();
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
    // Hostile input is a plain word search: nothing breaks, nothing is widened.
    await page.goto(`/search?q=${encodeURIComponent(`${token} | x'); DROP TABLE x; --`)}`);
    await expect(page.locator(".search__status")).toBeVisible();
    await expect(page.getByText(draft)).toHaveCount(0);
  });
});
