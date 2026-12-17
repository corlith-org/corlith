import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, login, logout, submit, test, unique } from "./support";

/**
 * Listings: an administrator defines a listing (criteria, a visitor filter, a page path) with
 * its live preview, and an anonymous visitor uses its page — the filter and the pages — and
 * never sees the unpublished item.
 */

const token = unique("l").slice(2).replace(/[^a-z0-9]/g, "");
const name = `news_${token}`;
const path = `/news-${token}`;
const published = ["Alpha", "Beta", "Gamma"].map((word) => `${word} ${token}`);
const draft = `Draft ${token}`;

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

test.describe.serial("listings", () => {
  test("an administrator defines a listing with a page and sees its preview", async ({ page }) => {
    await login(page);
    for (const title of published) {
      await article(page, title, true);
    }
    await article(page, draft, false);

    await page.goto("/admin/listings/new");
    await page.getByRole("textbox", { name: "Name shown" }).fill(`News ${token}`);
    await page.getByRole("textbox", { name: "Key", exact: true }).fill(name);
    await page.getByRole("checkbox", { name: "Article" }).check();
    // Published items whose title carries this run's token.
    await page.getByRole("button", { name: "Add a condition" }).click();
    const second = page.getByRole("group", { name: "Condition 2" });
    await second.getByRole("combobox", { name: "About" }).selectOption("title");
    await second.getByRole("textbox", { name: "Value" }).fill(token);
    await page.getByRole("button", { name: "Add a sort key" }).click();
    await page.getByRole("combobox", { name: "Sort key 1" }).selectOption("title");
    // A new sort key starts as "newest first"; changing what it sorts on keeps the direction.
    await page.getByRole("group", { name: "Sort key 1" }).getByRole("checkbox", { name: "Descending" }).uncheck();
    await page.getByRole("spinbutton", { name: "Results a page" }).fill("2");
    await page.getByRole("button", { name: "Add a visitor filter" }).click();
    await page.getByRole("checkbox", { name: "The listing has a page" }).check();
    await page.getByRole("textbox", { name: "Path" }).fill(path);
    await page.getByRole("textbox", { name: "Page title" }).fill(`News ${token}`);

    // The preview shows the editor's first page: published items only, two of three.
    const preview = page.getByRole("region", { name: "Preview" });
    await expect(preview.getByText("3 results")).toBeVisible();
    await expect(preview.getByRole("link", { name: published[0] })).toBeVisible();
    await expect(preview.getByText(draft)).toHaveCount(0);

    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);

    const saved = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/admin/listings");
    await page.getByRole("button", { name: "Save the listing" }).click();
    await saved;
    await expect(page.getByText(/Created the listing/)).toBeVisible();
    await logout(page);
  });

  test("an anonymous visitor filters and pages the listing, and never sees the unpublished item", async ({ page }) => {
    await page.goto(path);
    await expect(page.getByRole("heading", { level: 1, name: `News ${token}` })).toBeVisible();
    await expect(page.getByRole("link", { name: published[0] })).toBeVisible();
    await expect(page.getByRole("link", { name: published[1] })).toBeVisible();
    await expect(page.getByText("Page 1 of 2")).toBeVisible();
    await expect(page.getByText(draft)).toHaveCount(0);

    await page.getByRole("link", { name: "Next" }).click();
    await expect(page).toHaveURL(new RegExp(`${path}\\?page=2$`));
    await expect(page.getByRole("link", { name: published[2] })).toBeVisible();
    await expect(page.getByText(draft)).toHaveCount(0);

    const search = page.getByRole("search", { name: `Filter News ${token}` });
    await search.getByRole("searchbox", { name: "Search" }).fill("Beta");
    await search.getByRole("button", { name: "Show" }).click();
    await expect(page).toHaveURL(new RegExp(`${path}\\?q=Beta$`));
    await expect(page.getByRole("link", { name: published[1] })).toBeVisible();
    await expect(page.getByRole("link", { name: published[0] })).toHaveCount(0);
    await expect(page.getByText("1 result")).toBeVisible();

    // Searching for the unpublished item finds nothing.
    await search.getByRole("searchbox", { name: "Search" }).fill("Draft");
    await search.getByRole("button", { name: "Show" }).click();
    await expect(page.getByText("Nothing to show here yet.")).toBeVisible();
    await expect(page.getByText(draft)).toHaveCount(0);

    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
  });
});
