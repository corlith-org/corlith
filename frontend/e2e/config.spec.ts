import { ADMIN_PASSWORD, expect, login, submit, test, unique } from "./support";

test.describe("configuration", () => {
  test("changing the site name shows everywhere", async ({ page }) => {
    await login(page);
    await page.goto("/admin/config");
    const nameField = page.getByLabel("Site name");
    const original = await nameField.inputValue();
    const renamed = unique("Site");

    await nameField.fill(renamed);
    await submit(page, () => page.getByRole("button", { name: "Save configuration" }).click());
    await page.goto("/");
    await expect(page.getByRole("banner")).toContainText(renamed);
    await expect(page).toHaveTitle(renamed);

    await page.goto("/admin/config");
    await page.getByLabel("Site name").fill(original);
    await submit(page, () => page.getByRole("button", { name: "Save configuration" }).click());
    await page.goto("/admin/config");
    await expect(page.getByLabel("Site name")).toHaveValue(original);
  });

  test("export, preview an import and apply it with the current password", async ({ page }, testInfo) => {
    await login(page);
    await page.goto("/admin/config");
    const downloading = page.waitForEvent("download");
    await page.getByRole("link", { name: "Download configuration" }).click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe("configuration.tar.gz");
    const file = testInfo.outputPath("configuration.tar.gz");
    await download.saveAs(file);

    await page.getByLabel("Configuration archive").setInputFiles(file);
    // A preview compares the archive with what is stored: it takes the password too.
    await expect(page.getByRole("button", { name: "Preview import" })).toBeDisabled();
    await page.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Preview import" }).click());
    await expect(page.getByRole("heading", { name: "Changes" })).toBeVisible();
    await expect(page.getByText("Nothing would change")).toBeVisible();
    await expect(page).toHaveURL(/\/admin\/config$/);
  });

  test("an import that changes something needs the password", async ({ page }, testInfo) => {
    await login(page);
    // Export, then change the site name so the same archive differs from the site.
    await page.goto("/admin/config");
    const downloading = page.waitForEvent("download");
    await page.getByRole("link", { name: "Download configuration" }).click();
    const file = testInfo.outputPath("before.tar.gz");
    await (await downloading).saveAs(file);
    const original = await page.getByLabel("Site name").inputValue();
    await page.getByLabel("Site name").fill(unique("Changed"));
    await submit(page, () => page.getByRole("button", { name: "Save configuration" }).click());

    await page.goto("/admin/config");
    await page.getByLabel("Configuration archive").setInputFiles(file);
    // A wrong password previews nothing.
    await page.getByLabel("Your current password").fill("not-the-password");
    await submit(page, () => page.getByRole("button", { name: "Preview import" }).click());
    await expect(page.getByText("This is not your current password.")).toBeVisible();
    await expect(page.getByRole("heading", { name: "Changes" })).toHaveCount(0);

    await page.getByLabel("Configuration archive").setInputFiles(file);
    await page.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Preview import" }).click());
    await expect(page.getByRole("region", { name: "Updated" })).toContainText("system.site");
    const apply = page.getByRole("button", { name: "Apply import" });
    await expect(apply).toBeEnabled();
    await submit(page, () => apply.click());
    await expect(page.getByText(/Configuration imported: 0 created, 1 updated, 0 deleted\./)).toBeVisible();
    await page.goto("/admin/config");
    await expect(page.getByLabel("Site name")).toHaveValue(original);
  });
});
