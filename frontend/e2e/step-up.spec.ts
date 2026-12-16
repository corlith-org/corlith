import { ADMIN_PASSWORD, confirm, expect, login, logout, submit, test, unique } from "./support";

const PASSWORD = "a long enough passphrase for e2e";

test.describe("confirming it is you before a privileged change", () => {
  test("the dialog keeps the form, takes and returns focus, and the change goes through when made again", async ({ page }) => {
    await login(page, undefined, undefined, { stepUp: false });
    const username = unique("stepped");
    await page.goto("/admin/people/new");
    // A closed dialog leaves no second password field on the page.
    await expect(page.locator('input[type="password"]')).toHaveCount(1);
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    const save = page.getByRole("button", { name: "Save" });
    await submit(page, () => save.click());

    // Asked, announced with its reason, focus inside it.
    const dialog = page.getByRole("dialog", { name: "Confirm it is you" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAccessibleDescription(/Confirm it is you .* Then make the change again\./);
    const password = dialog.getByLabel("Your current password");
    await expect(password).toBeFocused();

    // A wrong password is refused in place; the page's form is untouched.
    await password.fill("not-the-password");
    await submit(page, () => dialog.getByRole("button", { name: "Confirm" }).click());
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("This is not your current password.")).toBeVisible();

    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await submit(page, () => dialog.getByRole("button", { name: "Confirm" }).click());
    await expect(dialog).toBeHidden();
    await expect(page.getByText("Confirmed. Now make the change again; for ten minutes you will not be asked.")).toBeVisible();
    // What the user typed is still there, and focus is back where it was.
    await expect(page.getByLabel("Username")).toHaveValue(username);
    await expect(page.getByLabel("Email")).toHaveValue(`${username}@example.com`);
    await expect(save).toBeFocused();

    // The change, made again, goes through.
    await submit(page, () => save.click());
    await page.goto(`/admin/people?q=${username}`);
    await expect(page.getByRole("link", { name: username })).toBeVisible();
    await confirm(page, `Delete ${username}`, "Delete");
    await expect(page.getByRole("link", { name: username })).toHaveCount(0);
  });

  test("cancelling the dialog leaves the form as it was", async ({ page }) => {
    await login(page, undefined, undefined, { stepUp: false });
    const username = unique("cancelled");
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    const save = page.getByRole("button", { name: "Save" });
    await submit(page, () => save.click());
    const dialog = page.getByRole("dialog", { name: "Confirm it is you" });
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(save).toBeFocused();
    await expect(page.getByLabel("Username")).toHaveValue(username);
    await page.goto(`/admin/people?q=${username}`);
    await expect(page.getByRole("link", { name: username })).toHaveCount(0);
  });

  test("deleting an account asks for it too (seventeenth review H3)", async ({ page }) => {
    await login(page);
    const username = unique("doomed");
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await logout(page);

    await login(page, undefined, undefined, { stepUp: false });
    await page.goto(`/admin/people?q=${username}`);
    await confirm(page, `Delete ${username}`, "Delete");
    const dialog = page.getByRole("dialog", { name: "Confirm it is you" });
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await submit(page, () => dialog.getByRole("button", { name: "Confirm" }).click());
    await expect(dialog).toBeHidden();
    await page.goto(`/admin/people?q=${username}`);
    await expect(page.getByRole("link", { name: username })).toBeVisible();
    await confirm(page, `Delete ${username}`, "Delete");
    await expect(page.getByRole("link", { name: username })).toHaveCount(0);
  });
});
