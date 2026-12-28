import type { Browser, BrowserContext, Page } from "@playwright/test";
import { ADMIN_PASSWORD, ADMIN_USER, expect, login, logout, openInMenu, submit, test, unique, watchCsp } from "./support";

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

  /** The key of the tab's encrypted history lives in its session storage (the client library's name for it). */
  const HISTORY_KEY = "historyKey";
  for (const from of ["/admin", "/"]) {
    test(`signing out at ${from} stops Back from showing admin pages in another tab`, async ({ page, context }) => {
      await login(page);
      await page.goto(from);

      const other = await context.newPage();
      const violations = await watchCsp(other);
      const errors: string[] = [];
      other.on("pageerror", (error) => errors.push(error.message));
      const holdsKey = () => other.evaluate((key) => window.sessionStorage.getItem(key) !== null, HISTORY_KEY);
      await other.goto("/admin");
      await openInMenu(other, "People", "People");
      await expect(other).toHaveURL(/\/admin\/people$/);
      const search = other.getByLabel("Username or email");
      const asked: string[] = [];
      other.on("request", (request) => {
        if (request.headers()["x-inertia"] !== undefined || request.isNavigationRequest()) {
          asked.push(new URL(request.url()).pathname);
        }
      });
      // While signed in, the pages of the history are shown without asking the server.
      await other.goBack();
      await expect(other.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
      await other.goForward();
      await search.fill("typed, not sent");
      expect(asked).toEqual([]);
      expect(await holdsKey()).toBe(true);

      await logout(page);
      await expect.poll(holdsKey).toBe(false);
      // What is on the screen there stays, and nothing was asked for it.
      await expect(other).toHaveURL(/\/admin\/people$/);
      await expect(search).toHaveValue("typed, not sent");
      expect(asked).toEqual([]);

      await other.goBack();
      await expect(other).toHaveURL(/\/login/);
      await expect(other.getByRole("heading", { level: 1, name: "Dashboard" })).toHaveCount(0);
      expect(asked).toContain("/admin");
      expect(errors).toEqual([]);
      expect(violations, "Content Security Policy violations").toEqual([]);
      await other.close();
    });
  }

  test("signing out stops Back in a tab that hears no message, by the mark alone", async ({ page, context }) => {
    await context.addInitScript(() => {
      Reflect.deleteProperty(window, "BroadcastChannel");
    });
    await login(page);
    const { other, asked } = await otherTab(context);
    await openInMenu(other, "People", "People");
    await expect(other).toHaveURL(/\/admin\/people$/);
    await logout(page);
    asked.length = 0;
    await other.goBack();
    await expect(other).toHaveURL(/\/login/);
    await expect(other.getByRole("heading", { level: 1, name: "Dashboard" })).toHaveCount(0);
    expect(asked).toContain("/admin");
    await other.close();
  });

  /**
   * A second tab, on the dashboard or on the site as the account sees it, and the paths it asks the
   * server for. From the site the sign-in page is a client-side visit; from the administration,
   * which has another catalogue, it is a new document, with nothing of the one before it.
   */
  async function otherTab(context: BrowserContext, from: "/admin" | "/" = "/admin"): Promise<{ other: Page; asked: string[] }> {
    const other = await context.newPage();
    const asked: string[] = [];
    other.on("request", (request) => {
      if (request.headers()["x-inertia"] !== undefined || request.isNavigationRequest()) {
        asked.push(new URL(request.url()).pathname);
      }
    });
    await other.goto(from);
    if (from === "/admin") {
      await expect(other.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
    } else {
      await expect(toAdministration(other)).toBeVisible();
    }
    return { other, asked };
  }

  const toAdministration = (tab: Page) => tab.getByRole("link", { name: "Administration", exact: true });

  /** The site's front page for a visitor: nothing of the account that was signed in. */
  async function expectVisitorsPage(tab: Page): Promise<void> {
    await expect(tab.getByRole("link", { name: "Log in" })).toBeVisible();
    await expect(tab.getByRole("button", { name: "Log out" })).toHaveCount(0);
    await expect(toAdministration(tab)).toHaveCount(0);
  }

  /** The code of the sign-in page: the scripts it loads that the front page does not. */
  async function loginCode(browser: Browser): Promise<(url: URL) => boolean> {
    const fresh = await browser.newContext();
    const scripts = async (path: string) => {
      const tab = await fresh.newPage();
      const asked = new Set<string>();
      tab.on("request", (request) => {
        if (request.resourceType() === "script") {
          asked.add(new URL(request.url()).pathname);
        }
      });
      await tab.goto(path);
      await tab.waitForLoadState("networkidle");
      await tab.close();
      return asked;
    };
    const front = await scripts("/");
    const own = [...(await scripts("/login"))].filter((path) => !front.has(path));
    await fresh.close();
    expect(own).not.toEqual([]);
    return (url) => own.includes(url.pathname);
  }

  test("a page saved again while the sign-in page loads is not shown by Back (fifty-sixth review AW1)", async ({ page, context, browser }) => {
    const LOGIN_CODE = await loginCode(browser);
    await login(page);
    const { other, asked } = await otherTab(context, "/");
    let release: () => void = () => undefined;
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    await other.route(LOGIN_CODE, async (route) => {
      await released;
      await route.continue();
    });
    await logout(page);
    const wanted = other.waitForRequest((request) => LOGIN_CODE(new URL(request.url())));
    asked.length = 0;
    await toAdministration(other).click();
    await wanted;
    // The skip link: the page still on the screen gets another entry in the history.
    await other.locator(".skip-link").focus();
    await other.keyboard.press("Enter");
    await expect(other).toHaveURL(/\/#main$/);
    await expect.poll(() => other.evaluate(() => (window.history.state as { page?: unknown } | null)?.page !== undefined)).toBe(true);
    // The account's page is on the screen until the next one's code has come.
    await expect(toAdministration(other)).toBeVisible();
    release();
    await expect(other.getByLabel("Username or email")).toBeVisible();
    // It came as a client-side visit: no document was asked for.
    expect(asked).toEqual(["/admin", "/login"]);
    asked.length = 0;
    await other.goBack();
    await expect.poll(() => asked).toContain("/");
    await expectVisitorsPage(other);
    await other.close();
  });

  test("a sign-in page that does not load leaves no page of the account to go back to (fifty-sixth review AW1)", async ({
    page,
    context,
    browser,
  }) => {
    const LOGIN_CODE = await loginCode(browser);
    await login(page);
    const { other, asked } = await otherTab(context, "/");
    await other.route(LOGIN_CODE, (route) => route.abort());
    await logout(page);
    await toAdministration(other).click();
    // Said in the frame of the sign-in page, with nothing of the account in it.
    await expect(other.getByRole("alert")).toContainText("This page did not load completely");
    await expect(toAdministration(other)).toHaveCount(0);
    await other.unroute(LOGIN_CODE);
    await other.getByRole("button", { name: "Load the page again" }).click();
    await expect(other.getByLabel("Username or email")).toBeVisible();
    asked.length = 0;
    await other.goBack();
    await expect.poll(() => asked).toContain("/");
    await expectVisitorsPage(other);
    await other.close();
  });

  test("a visitor who never signed in gets nothing stored (fifty-sixth review AW2)", async ({ page }) => {
    for (const path of ["/", "/search"]) {
      await page.goto(path);
      await expect(page.getByRole("link", { name: "Log in" })).toBeVisible();
    }
    expect(await page.evaluate(() => [Object.keys(window.localStorage), Object.keys(window.sessionStorage)])).toEqual([[], []]);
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
      // The page that comes with the answer has it empty, and may come after the next one was typed.
      await expect(page.getByLabel("Password", { exact: true })).toHaveValue("");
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
