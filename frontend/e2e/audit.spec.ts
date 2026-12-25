import { confirm, expect, login, submit, test, unique } from "./support";

test.describe("audit log", () => {
  test("a role change made in the admin is recorded with who made it and from where", async ({ page }) => {
    await login(page);
    const label = unique("Audited");
    await page.goto("/admin/people/roles");
    await page.getByRole("link", { name: "Add role" }).click();
    await page.getByLabel("Label").fill(label);
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    await expect(page.getByText(`Created role ${label}.`)).toBeVisible();

    await page.goto("/admin/audit");
    await expect(page.getByRole("heading", { name: "Audit log" })).toBeVisible();
    await page.getByRole("combobox", { name: "Change" }).selectOption("role.");
    await page.getByRole("combobox", { name: "Made from" }).selectOption("admin");
    await page.getByRole("button", { name: "Filter" }).click();
    await page.waitForURL(/\/admin\/audit\?action=role\.&source=admin/);
    const row = page.getByRole("row").filter({ hasText: "role.create" }).first();
    await expect(row).toBeVisible();
    await expect(row).toContainText("admin");

    // Its own page says what an undo would do: a role made is deleted on its own page instead.
    await row.getByRole("link").first().click();
    await expect(page.getByRole("heading", { name: "role.create" })).toBeVisible();
    await expect(page.getByText(label).first()).toBeVisible();
    await expect(page.getByText("This cannot be undone here")).toBeVisible();
    await expect(page.getByRole("button", { name: "Undo" })).toHaveCount(0);

    // Clean up: other specs pick the first plain role.
    await page.goto("/admin/people/roles");
    await confirm(page, `Delete role ${label}`, "Delete");
    await expect(page.getByRole("link", { name: label, exact: true })).toHaveCount(0);
  });
});
