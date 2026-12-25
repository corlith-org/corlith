import { ensureLanguages, expect, login, submit, test, unique } from "./support";

/**
 * Interface and configuration translation: with French beside English, the admin follows the
 * account's language (its own texts in French), a public page at `/fr` is in French with the
 * French catalogue named by its head, an administrator overrides one message's French wording
 * and sees it on the public page, and a menu link's title is translated into French without
 * changing the English.
 */

const token = unique("i").slice(2);
const english = `Visit ${token}`;
const french = `Visitez ${token}`;

test.describe.serial("interface translation", () => {
  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    await ensureLanguages(page, [
      ["fr", "Français", "ltr"],
      ["ar", "العربية", "rtl"],
    ]);
    // A link in the main menu, to translate later.
    await page.goto("/admin/menus/main");
    await page.getByRole("textbox", { name: "Link text" }).fill(english);
    await page.getByRole("combobox", { name: "Links to" }).selectOption("url");
    await page.getByRole("textbox", { name: "Web address" }).fill(`https://example.org/${token}`);
    await page.getByRole("button", { name: "Add link" }).click();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.close();
  });

  // The link is taken out of the main menu again: other specs count its links.
  test.afterAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    await page.goto("/admin/menus/main");
    await page.getByRole("button", { name: `Remove: ${english}` }).click();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("the admin is shown in the account's language", async ({ page }) => {
    await page.goto("/admin");
    // Its group is folded in a window of this height, and stays open once it is opened.
    await page.getByRole("button", { name: "Languages", exact: true }).click();
    await page.getByRole("combobox", { name: "Admin language", exact: true }).selectOption("fr");
    await expect(page.locator("html")).toHaveAttribute("lang", "fr");
    await expect(page.getByRole("link", { name: "Textes de l’interface" })).toBeVisible();
    await expect(page.locator("link[data-messages]")).toHaveAttribute("href", /^\/interface\/fr\/admin\.[0-9a-f]{16}\.json$/);
    await page.getByRole("combobox", { name: "Langue de l’administration", exact: true }).selectOption("en");
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await expect(page.getByRole("link", { name: "Interface text" })).toBeVisible();
  });

  test("a public page is in its language, and Arabic right to left", async ({ page }) => {
    // The search page has a button whose text comes from the catalogue.
    await page.goto("/fr/search");
    await expect(page.locator("html")).toHaveAttribute("lang", "fr");
    await expect(page.locator("link[data-messages]")).toHaveAttribute("href", /^\/interface\/fr\/public\.[0-9a-f]{16}\.json$/);
    await expect(page.getByRole("button", { name: "Rechercher" })).toBeVisible();
    await page.goto("/ar");
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  });

  test("an override changes one message's French wording", async ({ page }) => {
    await page.goto("/admin/interface?language=fr&q=common-search");
    const row = page.getByRole("listitem").filter({ has: page.locator("code", { hasText: /^common-search$/ }) });
    await row.getByRole("textbox", { name: "Override" }).fill(`Chercher ${token}`);
    await submit(page, () => row.getByRole("button", { name: "Save override" }).click());
    await page.goto("/fr/search");
    await expect(page.getByRole("button", { name: `Chercher ${token}` })).toBeVisible();
    await page.goto("/search");
    await expect(page.getByRole("button", { name: "Search" })).toBeVisible();
    // Removed again: the catalogue's wording is back.
    await page.goto("/admin/interface?language=fr&q=common-search");
    await row.getByRole("textbox", { name: "Override" }).fill("");
    await submit(page, () => row.getByRole("button", { name: "Remove override" }).click());
    await page.goto("/fr/search");
    await expect(page.getByRole("button", { name: "Rechercher" })).toBeVisible();
  });

  test("a menu link's title is translated, the English stays", async ({ page }) => {
    await page.goto("/admin/menus/main");
    await page.getByRole("link", { name: "Translate" }).click();
    await page.waitForURL(/\/admin\/config-translation/);
    // Exactly "Language": the top bar's "Admin language" is another control.
    await page.getByRole("combobox", { name: "Language", exact: true }).selectOption("fr");
    await page.getByRole("button", { name: "Show" }).click();
    // The French form replaces the page: filled before it arrives, the text would be lost.
    await page.waitForURL(/language=fr/);
    const original = page.getByText(english, { exact: true });
    const id = await original.getAttribute("id");
    await page.locator(`textarea[aria-describedby~="${id ?? ""}"], input[aria-describedby~="${id ?? ""}"]`).fill(french);
    await submit(page, () => page.getByRole("button", { name: "Save translation" }).click());
    await page.goto("/fr");
    await expect(page.getByRole("banner").getByRole("link", { name: french, exact: true })).toBeVisible();
    await page.goto("/");
    await expect(page.getByRole("banner").getByRole("link", { name: english, exact: true })).toBeVisible();
  });
});
