import { ADMIN_PASSWORD, ADMIN_USER, expect, login, logout, submit, test, unique } from "./support";

test.describe("authentication", () => {
  test("an admin logs in and out", async ({ page }) => {
    await login(page);
    await page.goto("/admin");
    await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
    await expect(page.getByRole("banner")).toContainText(ADMIN_USER);
    await logout(page);
    await page.goto("/admin");
    await expect(page).toHaveURL(/\/login/);
  });

  test("a bad password is rejected with an error and no session", async ({ page }) => {
    await page.goto("/login");
    await page.getByLabel("Username or email").fill(ADMIN_USER);
    await page.getByLabel("Password", { exact: true }).fill("definitely-wrong");
    await page.getByRole("button", { name: "Log in" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await expect(page.locator(".field__errors")).not.toHaveCount(0);
    await expect(page.getByLabel("Password", { exact: true })).toHaveValue("");
    await page.goto("/admin");
    await expect(page).toHaveURL(/\/login/);
  });

  test("repeated failures lock the identifier out with a clear message", async ({ page }) => {
    // An identifier no account has: throttled exactly like a real account would be.
    const identifier = unique("nobody");
    await page.goto("/login");
    for (let attempt = 0; attempt < 6; attempt += 1) {
      await page.getByLabel("Username or email").fill(identifier);
      await page.getByLabel("Password", { exact: true }).fill("definitely-wrong");
      await submit(page, () => page.getByRole("button", { name: "Log in" }).click());
      await expect(page.locator(".field__errors")).not.toHaveCount(0);
    }
    await expect(page.getByText(/Too many attempts\. Try again in \d+ (minute|second)s?\./)).toBeVisible();
  });

  test("anonymous visitors cannot reach the admin", async ({ page }) => {
    const response = await page.goto("/admin/people");
    expect(page.url().includes("/login") || response?.status() === 403).toBe(true);
  });

  test("public pages set no cookie, and the sign-in form reached from one works", async ({ page }) => {
    // Every answer of the site while the public pages are viewed, scripts running.
    const setting: string[] = [];
    const watched: Promise<void>[] = [];
    page.on("response", (response) => {
      watched.push(
        response.headerValue("set-cookie").then((value) => {
          if (value !== null) {
            setting.push(`${response.url()}: ${value}`);
          }
        }),
      );
    });
    for (const path of ["/", "/search", "/search?q=anything", "/no-such-page"]) {
      await page.goto(path);
      await expect(page.getByRole("link", { name: "Log in" })).toBeVisible();
    }
    await page.goto("/");
    await Promise.all(watched);
    expect(setting).toEqual([]);
    expect(await page.context().cookies()).toEqual([]);

    // A client-side visit to the form starts the session; the form is then accepted.
    await page.getByRole("link", { name: "Log in" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await expect(page.getByLabel("Username or email")).toBeVisible();
    const names = (await page.context().cookies()).map((cookie) => cookie.name).sort();
    expect(names).toEqual(["XSRF-TOKEN", "corlith_session"]);
    await page.getByLabel("Username or email").fill(ADMIN_USER);
    await page.getByLabel("Password", { exact: true }).fill(ADMIN_PASSWORD);
    await page.getByRole("button", { name: "Log in" }).click();
    await expect(page).not.toHaveURL(/\/login$/);
    await page.goto("/admin");
    await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
  });
});
