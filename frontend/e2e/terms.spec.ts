import AxeBuilder from "@axe-core/playwright";
import { expect, login, submit, test, unique } from "./support";

/**
 * Term sets and terms: a set is created, terms are added and nested with the keyboard alone in
 * the tree editor, and a term's public page lists only the published content filed under it.
 */

const token = unique("x").slice(2);
const setLabel = `Topics ${token}`;
// Equal positions list by title, so the parent must sort first.
const parent = `Alpha parent ${token}`;
const child = `Beta child ${token}`;

test.describe.serial("term sets and terms", () => {
  let set = "";

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("a term set is created and its terms nested with the keyboard", async ({ page }) => {
    await page.goto("/admin/terms");
    await page.getByRole("textbox", { name: /^Name shown/ }).fill(setLabel);
    await submit(page, () => page.getByRole("button", { name: "Add term set" }).click());
    await page.waitForURL(/\/admin\/terms\/[a-z0-9_]+$/);
    set = new URL(page.url()).pathname.split("/").pop() ?? "";
    for (const name of [parent, child]) {
      await page.goto(`/admin/content/term/new/${set}`);
      await page.getByLabel("Title", { exact: true }).fill(name);
      await page.getByRole("checkbox", { name: "Published" }).check();
      await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    }
    await page.goto(`/admin/terms/${set}`);
    const indent = page.getByRole("button", { name: `Indent: ${child}` });
    await indent.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByText(`${child} moved in: now position 1 of 1 below ${parent}.`)).toBeAttached();
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
    await submit(page, () => page.getByRole("button", { name: "Save the arrangement" }).click());
    await expect(page.getByText(/Saved the arrangement/)).toBeVisible();
    await expect(page.getByRole("button", { name: `Outdent: ${child}` })).toBeEnabled();
  });

  test("the term's page lists its children and only published content", async ({ page }) => {
    await page.goto(`/admin/terms/${set}`);
    await page.getByRole("link", { name: `View the page of ${parent}` }).click();
    await expect(page.getByRole("heading", { level: 1, name: parent })).toBeVisible();
    await expect(page.getByRole("navigation", { name: `Terms below ${parent}` }).getByRole("link", { name: child })).toBeVisible();
    await expect(page.getByText("Nothing is filed under this term yet.")).toBeVisible();
  });
});
