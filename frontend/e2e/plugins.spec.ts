import type { Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { cpSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { violations } from "./fairs";
import { ADMIN_PASSWORD, confirm, expect, login, openDrawn, submit, test } from "./support";

/**
 * A packaged build of `examples/plugins/hello` (`hello.tar.gz`). The server must trust its
 * signing key, or run with `plugins.allow_unsigned` in a non-production environment.
 */
const PACKAGE = process.env.E2E_PLUGIN_PACKAGE ?? "../target/plugins/hello.tar.gz";

/** Uninstall what an earlier run left, and show the list. */
async function removeLeftover(page: Page, id: string, name: string): Promise<void> {
  if ((await page.goto(`/admin/plugins/${id}`))?.ok()) {
    await confirm(page, `Uninstall ${name}`, "Uninstall");
    await expect(page).toHaveURL(/\/admin\/plugins$/);
  }
  await page.goto("/admin/plugins");
  await expect(page.getByLabel("Plugin package")).toBeVisible();
}

test.describe("plugins", () => {
  test.skip(!existsSync(PACKAGE), `plugin package not found at ${PACKAGE} (set E2E_PLUGIN_PACKAGE)`);

  test("upload, consent, enable, use, disable and uninstall", async ({ page }) => {
    await login(page);
    await openDrawn(page, "/admin/plugins");

    // Remove a leftover install from an earlier run.
    await removeLeftover(page, "hello", "Hello");

    // The form states the size limit.
    await expect(page.getByLabel("Plugin package")).toHaveAccessibleDescription(/at most [\d.]+ MB\./);
    await page.getByLabel("Plugin package").setInputFiles(PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    const card = page.getByRole("article", { name: /^Hello/ });
    await expect(card).toBeVisible();
    await expect(card.getByText("Installed")).toBeVisible();

    // Consent: the enable button stays disabled until every capability is ticked.
    await card.getByRole("button", { name: "Enable" }).click();
    const dialog = page.getByRole("dialog", { name: "Enable Hello?" });
    const enable = dialog.getByRole("button", { name: "Enable plugin" });
    await expect(enable).toBeDisabled();
    await expect(enable).toHaveAccessibleDescription(/tick the box that is left and enter your password/);
    // Whose it is and what it asks for stand in sight; the rest is folded, and opens.
    await expect(dialog.getByText(/^Version .* by /)).toContainText("Signed by");
    await expect(dialog.getByText("POST /plugins/hello/greet")).toBeHidden();
    await dialog.getByText(/only for people with a permission/).click();
    await expect(dialog.getByText("POST /plugins/hello/greet")).toBeVisible();
    // The review: what each hook reveals, the pages it serves and what it declares.
    await expect(dialog.getByRole("region", { name: "Hooks" })).toContainText("page.props");
    await expect(dialog.getByRole("region", { name: "Pages" })).toContainText("POST /plugins/hello/greet");
    await expect(dialog.getByRole("region", { name: "Permissions" })).toContainText("plugin.hello.greet");
    await dialog.getByRole("checkbox", { name: /plugin's own$/ }).check();
    // Granting capabilities is an authority change: the password is re-entered first.
    await expect(enable).toBeDisabled();
    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await enable.click();
    await expect(card.getByText("Enabled")).toBeVisible();
    // And the way on.
    await expect(card.getByText("Hello is running")).toBeVisible();
    await expect(card.getByRole("link", { name: "Open Hello" })).toHaveAttribute("href", "/plugins/hello/");

    // The enable is on the audit log, with the grant, and the log's chain verifies.
    await page.goto("/admin/audit");
    await expect(page.getByText("The audit log is intact")).toBeVisible();
    await page.getByRole("combobox", { name: "Change" }).selectOption("plugin.");
    await page.getByRole("button", { name: "Filter" }).click();
    await page.waitForURL(/\/admin\/audit\?action=plugin\./);
    const enabled = page.getByRole("row").filter({ hasText: "plugin.enable" }).first();
    await expect(enabled).toContainText("hello");
    await expect(page.getByRole("row").filter({ hasText: "plugin.install" }).first()).toBeVisible();
    await openDrawn(page, "/admin/plugins/hello");
    await expect(card).toContainText(/Stored data: \d+ of \d+ keys/);

    // The list has a line for it, by which it is opened and looked into.
    await page.goto("/admin/plugins");
    await expect(card.getByText("Greets visitors")).toBeVisible();
    await expect(card.getByRole("button")).toHaveCount(0);
    expect(await violations(page)).toEqual([]);
    await card.getByRole("link", { name: "Details of Hello" }).click();
    await expect(page).toHaveURL(/\/admin\/plugins\/hello$/);
    await expect(page.getByRole("heading", { level: 1, name: "Hello" })).toBeVisible();

    // The plugin's page renders its declarative document; its form posts back to it.
    await card.getByRole("link", { name: /.+/ }).first().click();
    await expect(page).toHaveURL(/\/plugins\/hello\/$/);
    await expect(page.getByRole("heading", { level: 1, name: "Hello" })).toBeVisible();
    // Marked as third-party content.
    await expect(page.getByText("Third-party content")).toBeVisible();
    await expect(page.getByText("Visits")).toBeVisible();
    // The plugin rejects empty input: its message is shown on the form, not an error page.
    await page.getByLabel("Who should we greet?").fill("");
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await expect(page.getByRole("alert").filter({ hasText: "name is required" })).toBeVisible();
    await expect(page).toHaveURL(/\/plugins\/hello\/$/);
    await page.getByLabel("Who should we greet?").fill("Playwright");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.getByText("Now greeting Playwright.")).toBeVisible();
    await page.getByRole("link", { name: "Back" }).click();
    await expect(page.getByRole("heading", { level: 2, name: "Hello, Playwright!" })).toBeVisible();

    // Disable: the plugin page is no longer served.
    await openDrawn(page, "/admin/plugins/hello");
    await card.getByRole("button", { name: "Disable" }).click();
    await expect(card.getByText("Disabled")).toBeVisible();
    const response = await page.goto("/plugins/hello/");
    expect(response?.status()).toBeGreaterThanOrEqual(400);

    // Uninstall.
    await openDrawn(page, "/admin/plugins/hello");
    await confirm(page, "Uninstall Hello", "Uninstall");
    await expect(page.getByRole("article", { name: /^Hello/ })).toHaveCount(0);
  });

  test("an upload goes on by itself once the account has confirmed itself, and not before", async ({ page }) => {
    await login(page, undefined, undefined, { stepUp: false });
    await page.goto("/admin/plugins");
    const card = page.getByRole("article", { name: /^Hello/ });
    await expect(page.getByLabel("Plugin package")).toBeVisible();
    await expect(card).toHaveCount(0);
    await page.getByLabel("Plugin package").setInputFiles(PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    const asked = page.getByRole("dialog", { name: "Confirm it is you" });
    await expect(asked).toContainText("Then what you began goes on by itself.");
    // A wrong password installs nothing.
    await asked.getByLabel(/Your current password/).fill("not my password");
    await asked.getByRole("button", { name: "Confirm" }).click();
    await expect(asked.getByText("This is not your current password.")).toBeVisible();
    await expect(card).toHaveCount(0);
    await asked.getByLabel(/Your current password/).fill(ADMIN_PASSWORD);
    await asked.getByRole("button", { name: "Confirm" }).click();
    await expect(card).toBeVisible();

    // A link to its review opens the question with nothing ticked; by axe and at a telephone's width.
    await page.goto("/admin/plugins/hello?review");
    const dialog = page.getByRole("dialog", { name: "Enable Hello?" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("checkbox", { checked: true })).toHaveCount(0);
    expect(await violations(page)).toEqual([]);
    await page.setViewportSize({ width: 320, height: 800 });
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    expect(await violations(page)).toEqual([]);
    await page.setViewportSize({ width: 1280, height: 720 });
    await confirm(page, "Uninstall Hello", "Uninstall");
    await expect(card).toHaveCount(0);
  });

  test("an upgrade asking for more is staged beside the running version: discard, then approve, roll back and back again", async ({ page }) => {
    // A 0.2.0 of the same plugin asking for one more capability, signed with the same
    // development key by the workspace's own CLI (the binary `cargo xtask e2e` just built).
    const root = resolve("..");
    const key = join(root, "target/plugins/dev-key/signing.key");
    const wasm = join(root, "examples/plugins/target/wasm32-wasip2/release/hello.wasm");
    test.skip(!existsSync(key) || !existsSync(wasm), "signing key or hello component missing (run `cargo xtask e2e`)");
    test.setTimeout(240_000);
    const work = mkdtempSync(join(tmpdir(), "corlith-e2e-"));
    const source = join(work, "hello");
    cpSync(join(root, "examples/plugins/hello"), source, { recursive: true });
    const manifest = join(source, "plugin.toml");
    writeFileSync(
      manifest,
      readFileSync(manifest, "utf8")
        .replace('version = "0.1.0"', 'version = "0.2.0"')
        .replace('capabilities = ["log", "kv"]', 'capabilities = ["log", "kv", "config:read"]'),
    );
    const upgrade = join(work, "hello-0.2.0.tar.gz");
    execFileSync(
      "cargo",
      ["run", "--quiet", "--package", "corlith-cli", "--", "plugin", "pack", source, "--component", wasm, "--key", key, "--out", upgrade],
      { cwd: root, stdio: "inherit" },
    );

    await login(page);
    await openDrawn(page, "/admin/plugins");
    const card = page.getByRole("article", { name: /^Hello/ });
    await removeLeftover(page, "hello", "Hello");
    const upload = async (file: string) => {
      await page.goto("/admin/plugins");
      await page.getByLabel("Plugin package").setInputFiles(file);
      await page.getByRole("button", { name: "Upload" }).click();
    };
    const consent = async (capabilities: string[]) => {
      const dialog = page.getByRole("dialog", { name: "Enable Hello?" });
      await expect(dialog).toBeVisible();
      for (const capability of capabilities) {
        await dialog.getByRole("checkbox", { name: new RegExp(`${capability}$`) }).check();
      }
      await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
      await dialog.getByRole("button", { name: "Enable plugin" }).click();
      await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    };

    await upload(PACKAGE);
    await expect(card).toContainText("interface 0.3");
    await expect(card.getByText("Signed by a trusted key")).toBeVisible();
    await expect(card.getByRole("region", { name: "Installed versions" })).toHaveCount(0);
    await card.getByRole("button", { name: "Enable" }).click();
    await consent(["plugin's own"]);

    const approve = async (version: string, capabilities: string[]) => {
      const dialog = page.getByRole("dialog", { name: `Update Hello to ${version}?` });
      await expect(dialog).toBeVisible();
      await expect(dialog).toContainText("Why this needs review");
      // One box stands for the three, each of which is named beside it.
      await expect(dialog.getByRole("checkbox")).toHaveAccessibleDescription(/ log .* kv .* config:read$/);
      const button = dialog.getByRole("button", { name: "Approve update" });
      for (const capability of capabilities) {
        await expect(button).toBeDisabled();
        await dialog.getByRole("checkbox", { name: new RegExp(`${capability}$`) }).check();
      }
      await expect(button).toBeDisabled();
      await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
      await button.click();
      await expect(card.getByRole("heading", { level: 2 })).toContainText(version);
      await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    };
    const update = card.getByRole("region", { name: "Hello 0.2.0 update" });
    // The running version keeps serving its page while an update waits for review.
    const stillServed = async () => {
      const response = await page.goto("/plugins/hello/");
      expect(response?.status()).toBe(200);
      await expect(page.getByRole("heading", { level: 1, name: "Hello" })).toBeVisible();
      await openDrawn(page, "/admin/plugins/hello");
    };

    // The upgrade asks for more: it is staged beside 0.1.0, which keeps running.
    await upload(upgrade);
    await expect(update).toContainText("Update 0.2.0 waits for review");
    await expect(update).toContainText("config:read");
    await expect(card.getByRole("heading", { level: 2 })).toContainText("0.1.0");
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    await stillServed();
    // Discarded: nothing changes.
    await confirm(page, "Discard the Hello 0.2.0 update", "Discard update");
    await expect(update).toHaveCount(0);
    await expect(card.getByRole("heading", { level: 2 })).toContainText("0.1.0");
    await stillServed();
    // Staged again, then approved through its own consent dialog.
    await upload(upgrade);
    await expect(update).toBeVisible();
    await update.getByRole("button", { name: "Review update" }).click();
    await approve("0.2.0", ["plugin's own"]);
    await expect(update).toHaveCount(0);

    // Roll back: 0.1.0 asked for less, so it runs at once.
    const versions = card.getByRole("region", { name: "Installed versions" });
    await versions.getByRole("button", { name: "Roll back Hello to 0.1.0" }).click();
    await expect(card.getByRole("heading", { level: 2 })).toContainText("0.1.0");
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    await expect(page.getByRole("dialog")).toHaveCount(0);

    // Back to 0.2.0: its extra capability is no longer granted, so it is staged again and
    // its consent dialog opens; 0.1.0 runs until it is approved.
    await versions.getByRole("button", { name: "Roll back Hello to 0.2.0" }).click();
    await expect(card.getByRole("heading", { level: 2 })).toContainText("0.1.0");
    await approve("0.2.0", ["plugin's own"]);

    await confirm(page, "Uninstall Hello", "Uninstall");
    await expect(card).toHaveCount(0);
  });

  test("a young upgrade waits to soak before it replaces the running version", async ({ page }) => {
    // A 0.1.1 asking for nothing new, packed and signed now with the workspace's own CLI: the
    // site's minimum release age (24 hours by default) keeps it staged beside 0.1.0.
    const root = resolve("..");
    const key = join(root, "target/plugins/dev-key/signing.key");
    const wasm = join(root, "examples/plugins/target/wasm32-wasip2/release/hello.wasm");
    test.skip(!existsSync(key) || !existsSync(wasm), "signing key or hello component missing (run `cargo xtask e2e`)");
    test.setTimeout(240_000);
    const work = mkdtempSync(join(tmpdir(), "corlith-e2e-"));
    const source = join(work, "hello");
    cpSync(join(root, "examples/plugins/hello"), source, { recursive: true });
    const manifest = join(source, "plugin.toml");
    writeFileSync(manifest, readFileSync(manifest, "utf8").replace('version = "0.1.0"', 'version = "0.1.1"'));
    const upgrade = join(work, "hello-0.1.1.tar.gz");
    execFileSync(
      "cargo",
      ["run", "--quiet", "--package", "corlith-cli", "--", "plugin", "pack", source, "--component", wasm, "--key", key, "--out", upgrade],
      { cwd: root, stdio: "inherit" },
    );

    await login(page);
    await openDrawn(page, "/admin/plugins");
    const card = page.getByRole("article", { name: /^Hello/ });
    await removeLeftover(page, "hello", "Hello");
    await page.getByLabel("Plugin package").setInputFiles(PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    await card.getByRole("button", { name: "Enable" }).click();
    const dialog = page.getByRole("dialog", { name: "Enable Hello?" });
    await dialog.getByRole("checkbox", { name: /plugin's own$/ }).check();
    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await dialog.getByRole("button", { name: "Enable plugin" }).click();
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();

    await page.goto("/admin/plugins");
    await page.getByLabel("Plugin package").setInputFiles(upgrade);
    await page.getByRole("button", { name: "Upload" }).click();
    const update = card.getByRole("region", { name: "Hello 0.1.1 update" });
    await expect(update).toContainText("Waiting to soak until");
    await expect(update).toContainText("minimum release age");
    await expect(card.getByRole("heading", { level: 2 })).toContainText("0.1.0");

    await confirm(page, "Discard the Hello 0.1.1 update", "Discard update");
    await expect(update).toHaveCount(0);
    await confirm(page, "Uninstall Hello", "Uninstall");
    await expect(card).toHaveCount(0);
  });
});

/**
 * A packaged build of `examples/plugins/guard`: a security-critical restriction plugin
 * (it decides content access with write authority), signed like `hello`.
 */
const GUARD_PACKAGE = process.env.E2E_GUARD_PACKAGE ?? "../target/plugins/guard.tar.gz";

test.describe("security-critical plugins and publisher keys", () => {
  test.skip(!existsSync(GUARD_PACKAGE), `guard package not found at ${GUARD_PACKAGE} (set E2E_GUARD_PACKAGE)`);

  test("itemised confirmation before disabling or uninstalling; revoking a key needs the password", async ({ page }) => {
    await login(page);
    await openDrawn(page, "/admin/plugins");
    const card = page.getByRole("article", { name: /^Guard fixture/ });

    /** Open the itemised confirmation, check that it stays disabled until every item is
     * ticked, then confirm. */
    const confirmItemised = async (button: string, title: string, confirmLabel: string, password = ADMIN_PASSWORD) => {
      await card.getByRole("button", { name: button, exact: true }).click();
      const dialog = page.getByRole("dialog", { name: title });
      await expect(dialog).toBeVisible();
      // The confirmation is bound to the version and digest it was shown for.
      await expect(dialog).toContainText(/This is version \d+\.\d+\.\d+/);
      const confirmButton = dialog.getByRole("button", { name: confirmLabel, exact: true });
      const items = dialog.getByRole("checkbox");
      const count = await items.count();
      expect(count).toBeGreaterThan(0);
      for (let index = 0; index < count; index += 1) {
        await expect(confirmButton).toBeDisabled();
        await items.nth(index).check();
      }
      // Removing a restriction takes the password, as adding one does.
      await expect(confirmButton).toBeDisabled();
      await dialog.getByLabel("Your current password").fill(password);
      await expect(confirmButton).toBeEnabled();
      await submit(page, () => confirmButton.click());
      await expect(dialog).toBeHidden();
    };
    const enable = async () => {
      await card.getByRole("button", { name: "Enable", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Enable Guard fixture?" });
      await expect(dialog).toBeVisible();
      await expect(dialog).toContainText(/security-critical/i);
      const items = dialog.getByRole("checkbox");
      const count = await items.count();
      for (let index = 0; index < count; index += 1) {
        await items.nth(index).check();
      }
      await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
      await submit(page, () => dialog.getByRole("button", { name: "Enable plugin" }).click());
      await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    };

    // Remove a leftover install from an earlier run.
    if ((await page.goto("/admin/plugins/guard"))?.ok()) {
      await confirmItemised("Uninstall Guard fixture", "Uninstall Guard fixture?", "Uninstall");
      await expect(card).toHaveCount(0);
    }

    await page.goto("/admin/plugins");
    await page.getByLabel("Plugin package").setInputFiles(GUARD_PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    await expect(card).toBeVisible();
    await expect(card.getByText("Security-critical", { exact: true })).toBeVisible();
    await enable();

    // Its settings can switch the restriction off: saving them needs the password too.
    const settings = card.getByRole("form", { name: "Guard fixture settings" });
    const save = settings.getByRole("button", { name: "Save settings" });
    await expect(save).toBeDisabled();
    await settings.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await expect(save).toBeEnabled();
    await submit(page, () => save.click());
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();

    // A wrong password is refused: the plugin keeps running.
    await confirmItemised("Disable", "Disable Guard fixture?", "Disable", "not-the-password");
    await expect(card.getByRole("alert").filter({ hasText: "not your current password" })).toBeVisible();
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();
    // Disabling lists each restriction it lifts; the action waits for every one.
    await confirmItemised("Disable", "Disable Guard fixture?", "Disable");
    await expect(card.getByText("Disabled", { exact: true })).toBeVisible();
    await enable();

    // Revoke a random key (never the development key the packages are signed with).
    const key = randomBytes(32).toString("hex");
    const reason = `e2e revocation ${Date.now().toString(36)}`;
    await page.goto("/admin/plugins");
    const keys = page.getByRole("region", { name: "Publisher keys" });
    await keys.getByText(/must be revoked$/).click();
    await keys.getByLabel("Key to revoke").fill(key);
    await keys.getByRole("button", { name: "Revoke this key" }).click();
    const dialog = page.getByRole("dialog", { name: "Revoke this publisher key?" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("This cannot be undone");
    await expect(dialog.getByLabel("Publisher key")).toHaveValue(key);
    const revoke = dialog.getByRole("button", { name: "Revoke permanently" });
    await dialog.getByLabel("Reason").fill(reason);
    await expect(revoke).toBeDisabled();
    // A wrong password is refused in place; the dialog stays open.
    await dialog.getByLabel("Your current password").fill("not-the-password");
    await submit(page, () => revoke.click());
    const password = dialog.getByLabel("Your current password");
    await expect(password).toHaveAccessibleDescription(/This is not your current password\./);
    await expect(password).toHaveValue("");
    await expect(keys.getByRole("listitem").filter({ hasText: key })).toHaveCount(0);
    await password.fill(ADMIN_PASSWORD);
    await submit(page, () => revoke.click());
    await expect(dialog).toBeHidden();
    const revoked = keys.getByRole("listitem").filter({ hasText: key });
    await expect(revoked).toContainText("Revoked");
    await expect(revoked).toContainText(`Revoked: ${reason}`);
    await expect(revoked.getByRole("button", { name: /^Revoke key/ })).toHaveCount(0);
    // The guard was not signed by that key: it still runs.
    await page.goto("/admin/plugins/guard");
    await expect(card.getByText("Enabled", { exact: true })).toBeVisible();

    await confirmItemised("Uninstall Guard fixture", "Uninstall Guard fixture?", "Uninstall");
    await expect(card).toHaveCount(0);
  });
});
