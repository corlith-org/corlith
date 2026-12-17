import AxeBuilder from "@axe-core/playwright";
import { expect, login, submit, test, unique } from "./support";

/**
 * Term pages at their own addresses: a term set's address pattern names a term's parents, a
 * term page is reached at its alias (its internal path redirects there), a moved parent takes
 * its children's addresses along, and the main menu links a term chosen with the term picker,
 * marked as the page being shown on the term's page. A parent unpublished later is named by no
 * address any more: its child's old address answers like an unknown path (the redirect kept
 * there answers nobody while the parent is hidden), and the child is at an address without the
 * parent (twentieth review L1, twenty-second review N4).
 */

const token = unique("x").slice(2);
const setLabel = `Places ${token}`;
const parent = `Europe ${token}`;
const child = `Lisbon ${token}`;
const slug = (text: string) => text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

test.describe.serial("term addresses and menu links to terms", () => {
  let set = "";

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("a term set's pattern gives terms addresses with their parents", async ({ page }) => {
    await page.goto("/admin/terms");
    await page.getByRole("textbox", { name: /^Name shown/ }).fill(setLabel);
    await submit(page, () => page.getByRole("button", { name: "Add term set" }).click());
    await page.waitForURL(/\/admin\/terms\/[a-z0-9_]+$/);
    set = new URL(page.url()).pathname.split("/").pop() ?? "";
    await page.goto("/admin/paths/patterns");
    const form = page.getByRole("form", { name: `Patterns for ${setLabel}` });
    await form.getByRole("textbox", { name: "Address pattern" }).fill("places/{parents}/{title}");
    await submit(page, () => form.getByRole("button", { name: "Save" }).click());
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
    for (const name of [parent, child]) {
      await page.goto(`/admin/content/term/new/${set}`);
      await page.getByLabel("Title", { exact: true }).fill(name);
      await page.getByRole("checkbox", { name: "Published" }).check();
      await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    }
    await page.goto(`/admin/terms/${set}`);
    await page.getByRole("button", { name: `Indent: ${child}` }).focus();
    await page.keyboard.press("Enter");
    await submit(page, () => page.getByRole("button", { name: "Save the arrangement" }).click());
    // The child's address follows its new parent (in the background).
    await expect(async () => {
      const response = await page.goto(`/places/${slug(parent)}/${slug(child)}`);
      expect(response?.status()).toBe(200);
    }).toPass({ timeout: 15_000 });
    await expect(page.getByRole("heading", { level: 1, name: child })).toBeVisible();
  });

  test("the main menu links a term and marks it on the term's page", async ({ page }) => {
    await page.goto("/admin/menus/main");
    await page.getByRole("combobox", { name: "Links to" }).selectOption("term");
    await page.getByRole("searchbox").fill(child);
    await page.getByRole("button", { name: child }).click();
    await page.getByRole("button", { name: "Add link" }).click();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/places/${slug(parent)}/${slug(child)}`);
    const link = page.getByRole("navigation", { name: /main/i }).getByRole("link", { name: child });
    await expect(link).toHaveAttribute("aria-current", "page");
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
  });

  test("a parent unpublished later is named by no address", async ({ page }) => {
    await page.goto(`/admin/terms/${set}`);
    await page.getByRole("link", { name: `Edit the term ${parent}` }).click();
    await page.getByRole("checkbox", { name: "Published" }).uncheck();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    // The child follows in the background; its old address answers like an unknown path.
    await expect(async () => {
      const response = await page.goto(`/places/${slug(child)}`);
      expect(response?.status()).toBe(200);
    }).toPass({ timeout: 15_000 });
    await expect(page.getByRole("heading", { level: 1, name: child })).toBeVisible();
    const old = await page.request.get(`/places/${slug(parent)}/${slug(child)}`, { maxRedirects: 0 });
    expect(old.status()).toBe(404);
  });
});
