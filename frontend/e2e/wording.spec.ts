import type { Page } from "@playwright/test";
import { ADMIN_PASSWORD, ADMIN_USER, documentsOf, expect, login, takenOver, test } from "./support";

/**
 * Wording only some pages show is not sent to the others. Going from a page without it to one with
 * it is a visit like any other all the same: the rest of the wording is fetched, no document is
 * loaded, and Back and Forward show the pages as they were. Only when it cannot be had is the
 * document loaded.
 */
const REST = /\/interface\/en\/(?:admin|public)\.[0-9a-f]{16}\.json$/;

/** What `page` asks for from now on: documents, and wording. */
function watch(page: Page): { documents: string[]; wording: string[] } {
  const wording: string[] = [];
  page.on("request", (request) => {
    if (REST.test(request.url())) {
      wording.push(request.url());
    }
  });
  return { documents: documentsOf(page), wording };
}

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name, exact: true });

/** No name of a message stands on the page where its words should. */
async function worded(page: Page): Promise<void> {
  expect(await page.locator("body").innerText()).not.toMatch(/\b(?:auth|admin|common|site|app)-[a-z]+-[a-z-]+/);
}

test.beforeEach(async ({ page }) => {
  await login(page);
});

test("in the administration, from a page to one with wording of its own and back", async ({ page }) => {
  await page.goto("/admin");
  await takenOver(page);
  const { documents, wording } = watch(page);
  await page.getByRole("button", { name: /^Signed in as / }).click();
  await page.getByRole("navigation", { name: "Your account" }).getByRole("link", { name: "Sign-in security" }).click();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await worded(page);
  await expect(page.locator("#main")).toBeFocused();
  expect(wording).toHaveLength(1);
  await page.goBack();
  await expect(heading(page, "Dashboard")).toBeVisible();
  await page.goForward();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await worded(page);
  expect(wording).toHaveLength(1);
  expect(documents).toEqual([]);
});

test("after the document was loaded anew before it, Forward fetches the wording", async ({ page }) => {
  await page.goto("/admin");
  await takenOver(page);
  await page.getByRole("button", { name: /^Signed in as / }).click();
  await page.getByRole("navigation", { name: "Your account" }).getByRole("link", { name: "Sign-in security" }).click();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await page.goBack();
  await expect(heading(page, "Dashboard")).toBeVisible();
  await page.reload();
  await takenOver(page);
  const { wording } = watch(page);
  await page.goForward();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await worded(page);
  expect(wording).toHaveLength(1);
});

test("on the site, from the sign-in page to one with wording of its own", async ({ browser }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto("/account/security");
  await expect(page).toHaveURL(/\/login$/);
  await takenOver(page);
  const { documents, wording } = watch(page);
  await page.getByLabel("Username or email").fill(ADMIN_USER);
  await page.getByLabel("Password", { exact: true }).fill(ADMIN_PASSWORD);
  await page.getByRole("button", { name: "Log in" }).click();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await worded(page);
  expect(wording).toHaveLength(1);
  expect(documents).toEqual([]);
  await context.close();
});

test("wording that cannot be had loads the document", async ({ page }) => {
  await page.goto("/admin");
  await takenOver(page);
  const { documents, wording } = watch(page);
  // Refused as long as the page asks for it, and there again for the document.
  let refused = 0;
  await page.route(REST, async (route) => {
    if (documents.length === 0) {
      refused += 1;
      await route.abort();
    } else {
      await route.continue();
    }
  });
  await page.getByRole("button", { name: /^Signed in as / }).click();
  await page.getByRole("navigation", { name: "Your account" }).getByRole("link", { name: "Sign-in security" }).click();
  await expect(heading(page, "Sign-in security")).toBeVisible();
  await worded(page);
  expect(refused).toBe(2);
  expect(wording.length).toBeGreaterThanOrEqual(2);
  expect(documents).toEqual(["/admin/account/security"]);
});
