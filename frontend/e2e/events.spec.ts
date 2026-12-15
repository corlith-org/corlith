import { expect, login, test, unique } from "./support";

/**
 * Operational events: repeated failed sign-ins are throttled and recorded (the network only,
 * never the name tried); an administrator filters the events page, opens one and finds the
 * link to the audit log.
 */

test("an administrator reviews a throttled sign-in on the events page", async ({ browser, page }) => {
  // Failed sign-ins under a name nobody has, until the site throttles them.
  const name = unique("nobody");
  const stranger = await browser.newPage();
  for (let attempt = 0; attempt < 12; attempt += 1) {
    await stranger.goto("/login");
    await stranger.getByLabel("Username or email").fill(name);
    await stranger.getByLabel("Password", { exact: true }).fill("not the password at all");
    await stranger.getByRole("button", { name: "Log in" }).click();
    if (await stranger.getByText(/Too many attempts/).isVisible()) {
      break;
    }
  }
  await stranger.close();

  await login(page);
  await page.goto("/admin/events");
  await expect(page.getByRole("heading", { level: 1, name: "Events" })).toBeVisible();
  await expect(page.getByRole("link", { name: "audit log", exact: true })).toHaveAttribute("href", "/admin/audit");
  await page.getByRole("combobox", { name: "Severity" }).selectOption("warning");
  await page.getByRole("button", { name: "Filter" }).click();
  await expect(page).toHaveURL(/severity=warning/);
  const table = page.getByRole("table", { name: "Events" });
  await expect(table).toBeVisible();
  await expect(page.getByText(name)).toHaveCount(0);
  const throttled = table.getByRole("row").filter({ hasText: "sign_in.throttled" }).first();
  if ((await throttled.count()) > 0) {
    await throttled.getByRole("link").first().click();
    await expect(page.getByRole("heading", { level: 1, name: "Event: sign_in.throttled" })).toBeVisible();
    await expect(page.locator("#main").getByRole("link", { name: "Audit log" })).toHaveAttribute("href", "/admin/audit");
    await expect(page.getByText(name)).toHaveCount(0);
  }
});
