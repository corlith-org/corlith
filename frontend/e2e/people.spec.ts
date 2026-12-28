import type { Page } from "@playwright/test";
import { confirm, ensureEditorRole, expect, login, logout, openDrawn, submit, test, unique } from "./support";

/**
 * Title of a permission that guards `/admin/config` (the permission flow grants and revokes
 * it). Override with `E2E_CONFIG_PERMISSION_TITLE` if the server names it differently.
 */
const CONFIG_PERMISSION = process.env.E2E_CONFIG_PERMISSION_TITLE ?? "Administer site configuration";
const PASSWORD = "e2e-password-0123456789";

/**
 * The label of the first role that can be assigned to a user (the roles offered on the
 * user form: not the implicit anonymous/authenticated roles) and is not an administrator
 * role (its permissions can be edited).
 */
async function firstPlainRole(page: Page): Promise<string> {
  await openDrawn(page, "/admin/people/new");
  const roles = page.getByRole("group", { name: "Roles" });
  await expect(roles).toBeVisible();
  const assignable = (await roles.locator("label").allTextContents()).map((label) => label.trim());
  await page.goto("/admin/people/permissions");
  for (const label of assignable) {
    const cell = page.getByRole("checkbox", { name: `${label}: ${CONFIG_PERMISSION}` });
    if (label !== "" && (await cell.isEnabled())) {
      return label;
    }
  }
  throw new Error("no assignable non-administrator role exists to test with");
}

async function setGrant(page: Page, role: string, granted: boolean): Promise<void> {
  await page.goto("/admin/people/permissions");
  await page.getByRole("checkbox", { name: `${role}: ${CONFIG_PERMISSION}` }).setChecked(granted);
  await submit(page, () => page.getByRole("button", { name: "Save permissions" }).click());
  await page.goto("/admin/people/permissions");
  await expect(page.getByRole("checkbox", { name: `${role}: ${CONFIG_PERMISSION}` })).toBeChecked({ checked: granted });
}

test.describe("people, roles and permissions", () => {
  test("roles are created, renamed and deleted in the admin", async ({ page }) => {
    await login(page);
    const label = unique("Role");
    await page.goto("/admin/people/roles");
    await page.getByRole("link", { name: "Add role" }).click();
    await page.getByLabel("Label").fill(label);
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    await expect(page.getByText(`Created role ${label}.`)).toBeVisible();
    await page.getByRole("link", { name: label, exact: true }).click();
    await page.getByLabel("Label").fill(`${label} renamed`);
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    await expect(page.getByRole("link", { name: `${label} renamed`, exact: true })).toBeVisible();
    // Built-in roles cannot be deleted: they have no delete button.
    await expect(page.getByRole("button", { name: "Delete role Anonymous user" })).toHaveCount(0);
    await confirm(page, `Delete role ${label} renamed`, "Delete");
    await expect(page.getByRole("link", { name: `${label} renamed`, exact: true })).toHaveCount(0);
  });

  test("restricted permissions cannot go to anonymous, and need confirmation for everyone", async ({ page }) => {
    await login(page);
    await page.goto("/admin/people/permissions");
    const anonymous = page.getByRole("checkbox", { name: `Anonymous user: ${CONFIG_PERMISSION}` });
    await expect(anonymous).toBeDisabled();
    await expect(anonymous).toHaveAccessibleDescription(/cannot be granted to visitors who are not signed in/);
    const everyone = page.getByRole("checkbox", { name: `Authenticated user: ${CONFIG_PERMISSION}` });
    await everyone.check();
    await page.getByRole("button", { name: "Save permissions" }).click();
    const dialog = page.getByRole("dialog", { name: "Grant restricted permissions to every signed-in user?" });
    await expect(dialog).toContainText(CONFIG_PERMISSION);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await page.goto("/admin/people/permissions");
    await expect(page.getByRole("checkbox", { name: `Authenticated user: ${CONFIG_PERMISSION}` })).not.toBeChecked();
  });

  test("each permission shows its key beside its title (seventeenth review H6)", async ({ page }) => {
    await login(page);
    await page.goto("/admin/people/permissions");
    const row = page.getByRole("row", { name: new RegExp(CONFIG_PERMISSION) });
    await expect(row.locator("code")).toHaveText(/\./);
    await expect(row.getByText(/^Declared as/)).toHaveCount(0);
  });

  test("a permission change takes effect for a user with that role", async ({ page }) => {
    await login(page);
    await ensureEditorRole(page);
    const role = await firstPlainRole(page);
    await expect(page.getByText("Restricted").first()).toBeVisible();
    const username = unique("user");

    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByRole("checkbox", { name: role, exact: true }).check();
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/admin/people?q=${username}`);
    await expect(page.getByRole("link", { name: username })).toBeVisible();

    await setGrant(page, role, false);
    await logout(page);

    // Without the permission: access denied.
    await login(page, username, PASSWORD);
    await page.goto("/admin/config");
    await expect(page.getByRole("heading", { level: 1, name: "Access denied" })).toBeVisible();
    await logout(page);

    // Grant it: the same user now reaches the page.
    await login(page);
    await setGrant(page, role, true);
    await logout(page);
    await login(page, username, PASSWORD);
    await page.goto("/admin/config");
    await expect(page.getByRole("heading", { level: 1, name: "Configuration" })).toBeVisible();
    await logout(page);

    // Clean up.
    await login(page);
    await setGrant(page, role, false);
    await page.goto(`/admin/people?q=${username}`);
    await confirm(page, `Delete ${username}`, "Delete");
    await expect(page.getByRole("link", { name: username })).toHaveCount(0);
  });

  test("an under-privileged user is denied the admin pages", async ({ page }) => {
    await login(page);
    const username = unique("viewer");
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await logout(page);

    await login(page, username, PASSWORD);
    for (const path of ["/admin/people", "/admin/plugins", "/admin/structure", "/admin/people/permissions"]) {
      await page.goto(path);
      await expect(page.getByRole("heading", { level: 1, name: "Access denied" })).toBeVisible();
    }
    await logout(page);

    await login(page);
    await page.goto(`/admin/people?q=${username}`);
    await confirm(page, `Delete ${username}`, "Delete");
  });
});
