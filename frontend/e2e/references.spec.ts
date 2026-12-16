import type { Page } from "@playwright/test";
import { confirm, createSubtype, expect, login, submit, test, unique } from "./support";

/** Create an item of `subtype` titled `title` (published), returning its id. */
async function createItem(page: Page, subtype: string, title: string): Promise<string> {
  await page.goto(`/admin/content/content/new/${subtype}`);
  await page.getByLabel("Title", { exact: true }).fill(title);
  await page.getByRole("checkbox", { name: "Published" }).check();
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
  await page.getByRole("link", { name: title, exact: true }).click();
  // An Inertia visit: the address changes once the page has loaded.
  await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
  return /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";
}

test.describe("references and subtype renames", () => {
  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("pick a reference by title, see why a delete is refused, rename the subtype", async ({ page }) => {
    const targetLabel = unique("Topic");
    const targetSubtype = await createSubtype(page, targetLabel);
    const targetTitle = unique("Target");
    const targetId = await createItem(page, targetSubtype, targetTitle);

    // A subtype whose reference refuses deleting what it points to.
    const noteLabel = unique("Note");
    await page.goto("/admin/structure/content/new");
    await page.locator("#label").fill(noteLabel);
    const noteSubtype = await page.locator("#name").inputValue();
    await page.getByRole("button", { name: "Add field" }).click();
    await page.locator("#def-0-label").fill("About");
    await page.locator("#def-0-type").selectOption("entity_reference");
    await page.locator("#def-0-target_type").fill("content");
    await page.locator("#def-0-target_subtypes").fill(targetSubtype);
    await expect(page.locator("#def-0-on_delete")).toHaveValue("restrict");
    await submit(page, () => page.getByRole("button", { name: "Save subtype" }).click());

    // The picker searches by title and offers the target.
    const noteTitle = unique("Note item");
    await page.goto(`/admin/content/content/new/${noteSubtype}`);
    await page.getByLabel("Title", { exact: true }).fill(noteTitle);
    await page.getByRole("searchbox", { name: "About" }).fill(targetTitle.slice(0, 12));
    await page.getByRole("button", { name: targetTitle, exact: true }).click();
    await expect(page.getByText(targetTitle, { exact: true })).toBeVisible();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/admin/content/content?q=${encodeURIComponent(noteTitle)}`);
    await page.getByRole("link", { name: noteTitle, exact: true }).click();
    // The saved value is shown by title, not as an id.
    await expect(page.locator("strong", { hasText: targetTitle })).toBeVisible();

    // Deleting the target is refused, and the page says what references it.
    await page.goto(`/admin/content/content?q=${encodeURIComponent(targetTitle)}`);
    await confirm(page, `Delete ${targetTitle}`, "Delete");
    await expect(page).toHaveURL(new RegExp(`/admin/content/content/${targetId}/references$`));
    await expect(page.getByRole("heading", { level: 1, name: `What references ${targetTitle}` })).toBeVisible();
    await expect(page.getByText(/was not deleted/)).toBeVisible();
    await expect(page.getByRole("link", { name: noteTitle, exact: true })).toBeVisible();

    // Rename the note subtype: its content follows.
    const renamed = `${noteSubtype}_r`;
    await page.goto(`/admin/structure/content/${noteSubtype}/edit`);
    await page.getByRole("textbox", { name: /New machine name/ }).fill(renamed);
    await submit(page, () => page.getByRole("button", { name: "Rename subtype" }).click());
    await expect(page).toHaveURL(new RegExp(`/admin/structure/content/${renamed}/edit$`));
    await expect(page.getByText(new RegExp(`Renamed ${noteLabel} to`))).toBeVisible();
    await page.goto(`/admin/content/content?subtype=${renamed}`);
    await expect(page.getByRole("link", { name: noteTitle, exact: true })).toBeVisible();

    // A taken name is refused in place.
    await page.goto(`/admin/structure/content/${renamed}/edit`);
    await page.getByRole("textbox", { name: /New machine name/ }).fill(targetSubtype);
    await submit(page, () => page.getByRole("button", { name: "Rename subtype" }).click());
    await expect(page.getByText(/already exists/)).toBeVisible();
  });
});
