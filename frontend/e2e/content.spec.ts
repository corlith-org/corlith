import { confirm, createSubtype, expect, login, submit, test, unique } from "./support";

test.describe("structure and content", () => {
  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("create a content type with fields", async ({ page }) => {
    const label = unique("Type");
    const machineName = await createSubtype(page, label);
    await page.getByRole("link", { name: label, exact: true }).click();
    await expect(page.getByRole("heading", { level: 1, name: `Edit ${label}` })).toBeVisible();
    await expect(page.locator("#name")).toHaveValue(machineName);
    await expect(page.locator("#def-0-name")).toHaveValue("summary");
    await expect(page.locator("#def-1-cardinality")).toHaveValue("unlimited");
  });

  test("create, edit, revert and delete content", async ({ page }) => {
    const label = unique("Story");
    const subtype = await createSubtype(page, label);
    const title = unique("Post");

    // Create.
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByLabel("Summary").fill("First version");
    await page.getByLabel("Tags item 1", { exact: true }).fill("alpha");
    await page.getByRole("button", { name: "Add another Tags" }).click();
    await page.getByLabel("Tags item 2", { exact: true }).fill("beta");
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

    // Listed.
    await page.goto(`/admin/content/content?subtype=${subtype}`);
    await expect(page.getByRole("link", { name: title, exact: true })).toBeVisible();

    // Edit.
    await page.getByRole("link", { name: title, exact: true }).click();
    await expect(page.getByLabel("Tags item 2", { exact: true })).toHaveValue("beta");
    await page.getByLabel("Summary").fill("Second version");
    await page.getByRole("button", { name: "Move Tags item 2 up" }).click();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    await expect(page.getByLabel("Summary")).toHaveValue("Second version");
    await expect(page.getByLabel("Tags item 1", { exact: true })).toHaveValue("beta");

    // Revert to the first revision.
    await page.getByRole("link", { name: "Revisions" }).click();
    await expect(page.getByText("Current")).toBeVisible();
    await confirm(page, /^Revert to the revision saved/, "Revert");
    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    await expect(page.getByLabel("Summary")).toHaveValue("First version");

    // Public page renders the fields read-only.
    const editUrl = page.url();
    const id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(editUrl)?.[1] ?? "";
    await page.goto(`/content/${id}`);
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
    await expect(page.getByText("First version")).toBeVisible();

    // Delete.
    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await confirm(page, `Delete ${title}`, "Delete");
    await expect(page.getByRole("link", { name: title, exact: true })).toHaveCount(0);
  });

  test("a required field reports a validation error and keeps input", async ({ page }) => {
    const subtype = await createSubtype(page, unique("Strict"));
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Summary").fill("Kept text");
    // Title is required: bypass the browser's own check to exercise server validation.
    await page.locator("form").evaluate((form) => {
      form.setAttribute("novalidate", "");
    });
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByLabel("Title", { exact: true })).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByLabel("Summary")).toHaveValue("Kept text");
  });
});
