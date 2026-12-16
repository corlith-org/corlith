import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { createSubtype, expect, login, submit, test, unique } from "./support";

/**
 * Addresses, redirects, menus and page metadata: an item gets a hand-set alias, changing the
 * alias keeps the old address working, the item joins the main menu (shown in the public
 * header), and the menu is reordered with the keyboard alone.
 */

const token = unique("t").slice(2);
const title = `Aliased ${token}`;
const secondTitle = `Second ${token}`;
const firstAlias = `/e2e-about-${token}`;
const secondAlias = `/e2e-team-${token}`;

/** The link texts of the main navigation in the public header, in order. */
async function headerLinks(page: Page): Promise<string[]> {
  const nav = page.getByRole("banner").getByRole("navigation", { name: "Main" });
  await expect(nav).toBeVisible();
  return nav.getByRole("link").allInnerTexts();
}

async function openItem(page: Page): Promise<void> {
  await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
  await page.getByRole("link", { name: title, exact: true }).click();
  await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
}

test.describe.serial("addresses and menus", () => {
  let subtype = "";

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    subtype = await createSubtype(page, unique("Paged"));
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("an item with a hand-set alias is reached at it", async ({ page }) => {
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByLabel("Summary").fill("Reached by its alias");
    const alias = page.getByRole("group", { name: "URL alias" });
    await alias.getByRole("checkbox", { name: "Set the alias by hand" }).check();
    await alias.getByRole("textbox", { name: "Alias" }).fill(firstAlias);
    await page.getByRole("group", { name: "Page metadata" }).getByRole("textbox", { name: "Description" }).fill(`About ${token}`);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    await page.goto(firstAlias);
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
    await expect(page.locator('meta[name="description"]')).toHaveAttribute("content", `About ${token}`);
    await expect(page.locator('link[rel="canonical"]')).toHaveAttribute("href", new RegExp(`${firstAlias}$`));
  });

  test("changing the alias keeps the old address working", async ({ page }) => {
    await openItem(page);
    const alias = page.getByRole("group", { name: "URL alias" });
    await expect(alias.getByRole("checkbox", { name: "Set the alias by hand" })).toBeChecked();
    await alias.getByRole("textbox", { name: "Alias" }).fill(secondAlias);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    await page.goto(firstAlias);
    await page.waitForURL(new RegExp(`${secondAlias}$`));
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();

    await page.goto("/admin/paths");
    await expect(page.getByRole("cell", { name: secondAlias })).toBeVisible();
    await page.goto("/admin/redirects");
    await expect(page.getByRole("rowheader", { name: firstAlias, exact: true })).toBeVisible();
  });

  test("the item is added to the main menu and shown in the public header", async ({ page }) => {
    await openItem(page);
    const menu = page.getByRole("group", { name: "Add to menu" });
    await menu.getByRole("checkbox", { name: "Show in a menu" }).check();
    await menu.getByRole("combobox", { name: "Menu" }).selectOption("main");
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    await page.goto("/");
    const link = page.getByRole("banner").getByRole("navigation", { name: "Main" }).getByRole("link", { name: title, exact: true });
    await expect(link).toBeVisible();
    await expect(link).toHaveAttribute("href", secondAlias);
    await link.click();
    await page.waitForURL(new RegExp(`${secondAlias}$`));
    await expect(page.getByRole("banner").getByRole("link", { name: title, exact: true })).toHaveAttribute("aria-current", "page");
  });

  test("a second link is added and moved up with the keyboard alone", async ({ page }) => {
    await page.goto("/admin/menus/main");
    await page.getByRole("textbox", { name: "Link text" }).fill(secondTitle);
    await page.getByRole("combobox", { name: "Links to" }).selectOption("url");
    await page.getByRole("textbox", { name: "Web address" }).fill(`https://example.org/${token}`);
    await page.getByRole("button", { name: "Add link" }).click();

    const moveUp = page.getByRole("button", { name: `Move up: ${secondTitle}` });
    await expect(moveUp).toBeEnabled();
    await moveUp.focus();
    await page.keyboard.press("Enter");
    // At the top, "Move up" is disabled: focus moves to the link's first usable button.
    await expect(page.getByRole("button", { name: `Move up: ${secondTitle}` })).toBeDisabled();
    await expect(page.getByRole("button", { name: `Move down: ${secondTitle}` })).toBeFocused();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    await page.goto("/");
    const links = await headerLinks(page);
    expect(links).toContain(title);
    expect(links).toContain(secondTitle);
    expect(links.indexOf(secondTitle)).toBeLessThan(links.indexOf(title));
    await expect(page.getByRole("link", { name: secondTitle, exact: true })).toHaveAttribute("rel", "noopener noreferrer");
  });

  test("the address administration pages have no accessibility violations", async ({ page }) => {
    for (const path of ["/admin/paths", "/admin/paths/patterns", "/admin/paths/settings", "/admin/redirects", "/admin/menus", "/admin/menus/main", firstAlias]) {
      await page.goto(path);
      const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
      expect(results.violations.map((violation) => `${violation.id}: ${violation.help}`), path).toEqual([]);
    }
  });
});
