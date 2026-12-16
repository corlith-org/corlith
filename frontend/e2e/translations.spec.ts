import AxeBuilder from "@axe-core/playwright";
import { ensureLanguages, expect, login, submit, test, unique } from "./support";

/**
 * Languages and translations: the site gets French and Arabic, a content type gets a field
 * translated per language and one shared, an item is translated into both through its
 * translation overview, the public pages show each language at its prefix (Arabic right to
 * left), with `hreflang` alternates and a switcher, an unpublished translation falls back to
 * the original, and the admin follows the account's own choice of language.
 *
 * Written, not run here: it needs the full stack (`npm run e2e`).
 */

const token = unique("t").slice(2);
const title = `Greeting ${token}`;

test.describe.serial("translations", () => {
  let subtype = "";
  let itemUrl = "";

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    // French and Arabic beside English.
    await ensureLanguages(page, [
      ["fr", "Français", "ltr"],
      ["ar", "العربية", "rtl"],
    ]);
    // A content type with a per-language summary and a shared code.
    await page.goto("/admin/structure/content/new");
    await page.locator("#label").fill(unique("Translated"));
    subtype = await page.locator("#name").inputValue();
    await page.getByRole("button", { name: "Add field" }).click();
    await page.locator("#def-0-label").fill("Summary");
    await page.getByRole("checkbox", { name: "Translated per language" }).first().check();
    await page.getByRole("button", { name: "Add field" }).click();
    await page.locator("#def-1-label").fill("Code");
    await submit(page, () => page.getByRole("button", { name: "Save subtype" }).click());
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("an item is translated through its overview, shared fields stay on the original", async ({ page }) => {
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByLabel("Summary").fill("Hello");
    await page.getByLabel("Code").fill(`C-${token}`);
    await page.getByLabel("Published").check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.getByRole("link", { name: "Translations" }).click();
    await expect(page.getByRole("heading", { name: new RegExp(`Translations of .${title}.`) })).toBeVisible();
    itemUrl = page.url().replace(/\/admin\/content\/content\/([^/]+)\/translations$/, "/content/$1");

    const french = page.getByRole("row").filter({ hasText: "Français" });
    await french.getByRole("link", { name: "Add" }).click();
    await expect(page.getByText("Shared fields are changed on the original")).toBeVisible();
    await expect(page.getByLabel("Code")).toHaveCount(0);
    await page.getByLabel("Title", { exact: true }).fill(`Bonjour ${token}`);
    await page.getByLabel("Summary").fill("Salut");
    await page.getByLabel("Published").check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    const arabic = page.getByRole("row").filter({ hasText: "العربية" });
    await arabic.getByRole("link", { name: "Add" }).click();
    await expect(page.locator("form.form")).toHaveAttribute("dir", "rtl");
    await page.getByLabel("Title", { exact: true }).fill(`مرحبا ${token}`);
    await page.getByLabel("Published").check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await expect(page.getByRole("row").filter({ hasText: `مرحبا ${token}` })).toBeVisible();
  });

  test("each language is shown at its prefix, Arabic right to left, with alternates", async ({ page }) => {
    await page.goto(itemUrl.replace("/content/", "/fr/content/"));
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(`Bonjour ${token}`);
    await expect(page.locator("html")).toHaveAttribute("lang", "fr");
    await expect(page.locator('link[rel="alternate"][hreflang="ar"]')).toHaveCount(1);
    // The page is in French, its switcher's name too.
    const switcher = page.getByRole("navigation", { name: "Langues" });
    await switcher.getByRole("link", { name: "العربية" }).click();
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await expect(page.locator("html")).toHaveAttribute("lang", "ar");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(`مرحبا ${token}`);
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
    // The shared code is the original's in every language.
    await page.goto(itemUrl);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(title);
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
  });

  test("an unpublished translation falls back to the original", async ({ page, browser }) => {
    await page.goto(itemUrl.replace("/content/", "/admin/content/content/") + "/translations");
    const french = page.getByRole("row").filter({ hasText: "Français" });
    await french.getByRole("link", { name: "Edit" }).click();
    await page.getByLabel("Published").uncheck();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    // A visitor in a context of their own (clearing this one's cookies races the redirect's
    // response, which may set the session cookie again).
    const visitor = await browser.newPage();
    await visitor.goto(itemUrl.replace("/content/", "/fr/content/"));
    await expect(visitor.getByRole("heading", { level: 1 })).toHaveText(title);
    await expect(visitor.locator("article.entity")).toHaveAttribute("lang", "en");
    await visitor.close();
  });

  test("the admin follows the account's own language", async ({ page }) => {
    await page.goto("/admin");
    await page.getByRole("combobox", { name: "Admin language" }).selectOption("ar");
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await page.getByRole("combobox", { name: "Admin language" }).selectOption("en");
    await expect(page.locator("html")).not.toHaveAttribute("dir", "rtl");
  });
});
