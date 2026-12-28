import AxeBuilder from "@axe-core/playwright";
import { createSubtype, expect, login, submit, test, unique } from "./support";

/**
 * Presentations and entry forms: an item's page follows its content type's `full`
 * presentation (fields reordered and hidden with the keyboard alone), the admin shows the item
 * as a presentation shows it, and a quick entry form leaves out a field, whose value survives a
 * save through it.
 */

const token = unique("d").slice(2);
const title = `Presented ${token}`;

test.describe.serial("presentations and entry forms", () => {
  let subtype = "";

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    subtype = await createSubtype(page, unique("Shown"));
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByLabel("Summary").fill(`Summary of ${token}`);
    await page.getByRole("textbox", { name: "Tags item 1" }).fill(`tag-${token}`);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("the full presentation is rearranged with the keyboard and the public page follows it", async ({ page }) => {
    await page.goto(`/admin/structure/content/${subtype}/presentations/full`);
    await expect(page.getByRole("heading", { level: 1, name: /Presentation:/ })).toBeVisible();
    // Keyboard only: focus the button and press Enter.
    const up = page.getByRole("button", { name: "Move Tags up" });
    await up.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByText("Tags moved to position 1 of 2.")).toBeAttached();
    const hide = page.getByRole("button", { name: "Remove Summary" });
    await hide.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: "Show Summary" })).toBeVisible();
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await expect(page.getByText(/Saved the presentation/)).toBeVisible();

    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.waitForURL(/\/edit$/);
    await page.getByRole("link", { name: "View", exact: true }).click();
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
    await expect(page.getByText(`tag-${token}`)).toBeVisible();
    await expect(page.getByText(`Summary of ${token}`)).toHaveCount(0);
  });

  test("a presenter's settings are chosen in fields, with the keyboard", async ({ page }) => {
    await page.goto(`/admin/structure/content/${subtype}/presentations/full`);
    const settings = page.getByRole("group", { name: /^Settings of Tags/ });
    const longest = settings.getByRole("spinbutton", { name: "Longest text shown" });
    await expect(longest).toHaveValue("");
    await longest.focus();
    await page.keyboard.type("40");
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await expect(page.getByText(/Saved the presentation/)).toBeVisible();
    await page.reload();
    await expect(longest).toHaveValue("40");
  });

  test("an image rendition is added and deleted on its own page", async ({ page }) => {
    const rendition = `card_${token}`;
    await page.goto("/admin/media");
    await page.getByRole("link", { name: "Image renditions" }).click();
    await page.getByRole("link", { name: "Add a rendition" }).click();
    await page.getByRole("textbox", { name: "Name", exact: true }).fill(rendition);
    await page.getByRole("spinbutton", { name: "Width in pixels" }).fill("320");
    const add = page.getByRole("button", { name: "Add a step" });
    await add.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("group", { name: "Step 2", exact: true })).toBeVisible();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    await page.getByRole("button", { name: "Remove Step 2" }).press("Enter");
    await expect(add).toBeFocused();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await expect(page.getByText(`The rendition ${rendition} was saved.`)).toBeVisible();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    await page.getByRole("button", { name: `Delete ${rendition}` }).press("Enter");
    await submit(page, () => page.getByRole("dialog").getByRole("button", { name: "Delete", exact: true }).click());
    await expect(page.getByText(`The rendition ${rendition} was deleted.`)).toBeVisible();
    await expect(page.getByRole("link", { name: `Change ${rendition}` })).toHaveCount(0);
  });

  test("a quick entry form leaves a field out and keeps its value", async ({ page }) => {
    await page.goto(`/admin/structure/content/${subtype}/display`);
    await page.getByLabel("Kind").selectOption("entry_form");
    await page.getByRole("textbox", { name: /^Name shown/ }).fill("Quick");
    await submit(page, () => page.getByRole("button", { name: "Add" }).click());
    await page.waitForURL(/\/entry-forms\/quick$/);
    await page.getByRole("button", { name: "Remove Tags" }).click();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await expect(page.getByText(/Saved the entry form/)).toBeVisible();

    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.getByRole("combobox", { name: /^Entry form/ }).selectOption("quick");
    await page.waitForURL(/form=quick/);
    await expect(page.getByRole("textbox", { name: "Tags item 1" })).toHaveCount(0);
    await page.getByLabel("Summary").fill(`Changed ${token}`);
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await expect(page.getByRole("textbox", { name: "Tags item 1" })).toHaveValue(`tag-${token}`);
  });
});
