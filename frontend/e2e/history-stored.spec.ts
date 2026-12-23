import { test } from "./line";
import { expect, login, logout } from "./support";

/**
 * What Back shows after a sign-out in a browser that has no back/forward cache and does not heed
 * `no-store`: the document out of its HTTP cache, scripts run anew. The fifty-eighth review found
 * AY1 there; until the sixtieth (BA3) no browser test went that way. Playwright's own browser has
 * no back/forward cache, which `history.spec.ts` turns on.
 */
test.use({ keepsWhole: true });

const PEOPLE = "/admin/people";

interface Left {
  /** How the document was loaded. */
  type: string;
  /** Something of an account was in it, at any time. */
  drew: boolean;
  /** It was held back when it was left. */
  held: boolean;
}

for (const where of ["the same tab", "another tab"]) {
  test(`Back draws no stored page over a slow line after a sign-out in ${where}`, async ({ page, context, line }) => {
    await login(page);
    const tab = await context.newPage();
    // Each document says as it is left what it was: one that is being replaced cannot be asked.
    await tab.addInitScript(() => {
      let drew = false;
      new MutationObserver(() => {
        drew ||= [...document.querySelectorAll("header button")].some(({ textContent }) => textContent === "Log out");
      }).observe(document, { childList: true, subtree: true });
      window.addEventListener("pagehide", () => {
        const [navigation] = performance.getEntriesByType("navigation") as PerformanceNavigationTiming[];
        const left = { type: navigation?.type, drew, held: document.documentElement.hasAttribute("data-held") };
        const before = JSON.parse(sessionStorage.getItem("test.left") ?? "[]") as unknown[];
        sessionStorage.setItem("test.left", JSON.stringify([...before, left]));
      });
    });
    await tab.goto(PEOPLE);
    await expect(tab.getByLabel("Username or email")).toBeVisible();
    await tab.goto("/");
    await logout(where === "the same tab" ? tab : page);
    line.state = "slow";
    line.asked.length = 0;
    await tab.goBack({ waitUntil: "commit" });
    await expect(tab.getByLabel("Password", { exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(tab.getByRole("button", { name: "Log out" })).toHaveCount(0);
    const left = await tab.evaluate(() => JSON.parse(sessionStorage.getItem("test.left") ?? "[]") as Left[]);
    // The People page and the site, both drawn; then the stored page, held back and asked for again.
    expect(left.map(({ type }) => type)).toEqual(["navigate", "navigate", "back_forward"]);
    expect(left.at(0)?.drew).toBe(true);
    expect(left.at(-1)).toEqual({ type: "back_forward", drew: false, held: true });
    expect(line.asked.filter((asked) => asked === `GET ${PEOPLE}`)).toHaveLength(1);
  });
}

test("Back draws a stored page while the account is signed in", async ({ page, line }) => {
  await login(page);
  await page.goto(PEOPLE);
  await expect(page.getByLabel("Username or email")).toBeVisible();
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();
  line.asked.length = 0;
  await page.goBack({ waitUntil: "commit" });
  await expect(page.getByLabel("Username or email")).toBeVisible();
  // So the test above does go through the cache.
  expect(line.asked).not.toContain(`GET ${PEOPLE}`);
});
