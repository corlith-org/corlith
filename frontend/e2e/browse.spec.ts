import type { Page } from "@playwright/test";
import { violations } from "./fairs";
import { ADMIN_PASSWORD, confirm, expect, login, test } from "./support";

/**
 * Browsing for plugins against the catalogue in `e2e/catalogue`, which `cargo xtask e2e` packs,
 * signs and hands to the server as a folder. It holds one plugin, `hello`.
 */
const BROWSE = "/admin/browse-plugins";
const SCREENS = [
  { name: "a wide screen", width: 1440, height: 900 },
  { name: "a telephone", width: 390, height: 844 },
];

/** Uninstall the plugin if it is there, and show the list of plugins. */
async function uninstallHello(page: Page): Promise<void> {
  if ((await page.goto("/admin/plugins/hello"))?.ok()) {
    await confirm(page, "Uninstall Hello", "Uninstall");
    await expect(page).toHaveURL(/\/admin\/plugins$/);
  }
  await page.goto("/admin/plugins");
}

/** The page as it is, in both schemes and on both screens: axe finds nothing, and nothing is cut off. */
async function holdsEverywhere(page: Page, what: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const { name, width, height } of SCREENS) {
      await page.setViewportSize({ width, height });
      const where = `${what} on ${name}, ${scheme}`;
      expect(await violations(page), where).toEqual([]);
      const fits = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
      expect(fits, `${where} scrolls sideways`).toBe(true);
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 });
}

test("from the first look to an enabled plugin, by keyboard", async ({ page }) => {
  test.setTimeout(180_000);
  await login(page);
  const card = page.getByRole("article", { name: /^Hello/ });
  await uninstallHello(page);
  await page.getByRole("main").getByRole("link", { name: "Browse plugins" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Browse plugins" })).toBeVisible();

  // Whom the server asks is said before it asks; a second run finds it opened.
  const first = page.getByRole("button", { name: "Show the plugins" });
  if (await first.isVisible()) {
    await expect(page.getByText(/No other server is asked/)).toBeVisible();
    await holdsEverywhere(page, "before the first look");
    await first.press("Enter");
  }
  const tile = page.getByRole("link", { name: "Hello", exact: true });
  await expect(tile).toBeVisible();
  await holdsEverywhere(page, "the list");

  // Searching.
  const words = page.getByRole("searchbox", { name: "Search" });
  await words.fill("nothing like it");
  await words.press("Enter");
  await expect(page.getByText("No plugin found.")).toBeVisible();
  await words.fill("greeting");
  await words.press("Enter");
  await expect(page).toHaveURL(/q=greeting/);
  await tile.focus();
  await page.keyboard.press("Enter");

  await expect(page.getByRole("heading", { level: 1, name: "Hello" })).toBeVisible();
  await expect(page.getByRole("region", { name: "What it asks for" }).getByRole("listitem")).toHaveCount(2);
  await expect(page.getByRole("region", { name: "After enabling" })).toContainText("say who to greet");
  await holdsEverywhere(page, "a plugin");

  // Install leads to the review every plugin gets: nothing is granted by fetching it.
  await page.getByRole("button", { name: "Install" }).press("Enter");
  const dialog = page.getByRole("dialog", { name: "Enable Hello?" });
  await expect(dialog).toBeVisible();
  for (const box of await dialog.getByRole("checkbox").all()) {
    await expect(box).not.toBeChecked();
    await box.press("Space");
  }
  await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
  await dialog.getByRole("button", { name: "Enable plugin" }).press("Enter");
  await expect(card.getByText("Hello is running")).toBeVisible();

  await page.goto(`${BROWSE}/hello`);
  await expect(page.getByText(/is installed and enabled/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Install" })).toHaveCount(0);

  // Uninstalled, it is on offer again.
  await uninstallHello(page);
  await page.goto(`${BROWSE}/hello`);
  await expect(page.getByText(/You had this plugin before/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Install" })).toBeVisible();
});

test("the account confirms itself first, and then the plugin is fetched", async ({ page }) => {
  await login(page, undefined, undefined, { stepUp: false });
  await page.goto(BROWSE);
  const first = page.getByRole("button", { name: "Show the plugins" });
  if (await first.isVisible()) {
    await first.click();
  }
  await page.getByRole("link", { name: "Hello", exact: true }).click();
  await page.getByRole("button", { name: "Install" }).click();
  const dialog = page.getByRole("dialog", { name: "Confirm it is you" });
  await expect(dialog).toContainText("goes on by itself");
  await expect(page).toHaveURL(new RegExp(`${BROWSE}/hello$`));
  await dialog.getByLabel("Password").fill(ADMIN_PASSWORD);
  await page.keyboard.press("Enter");
  const review = page.getByRole("dialog", { name: "Enable Hello?" });
  await expect(review).toBeVisible();
  await page.keyboard.press("Escape");
  await uninstallHello(page);
});
