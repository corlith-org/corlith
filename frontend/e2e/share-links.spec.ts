import AxeBuilder from "@axe-core/playwright";
import type { Browser } from "@playwright/test";
import { createSubtype, expect, login, openDrawn, submit, test, unique } from "./support";

/**
 * A link that shares a preview: an editor makes one from the item's editing page and copies its
 * address; somebody without an account reads the draft by it, with a bar that says what it is;
 * withdrawn, it shows nothing.
 */
test("an editor shares a draft with somebody without an account, and withdraws the link", async ({ page, browser, baseURL }) => {
  await login(page);
  const subtype = await createSubtype(page, unique("Shared"));
  const title = unique("Not out yet");
  await page.goto(`/admin/content/content/new/${subtype}`);
  await page.getByLabel("Title", { exact: true }).fill(title);
  await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
  await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
  await page.getByRole("link", { name: title, exact: true }).click();
  await page.waitForURL(/\/edit$/);
  await page.getByRole("link", { name: "Share a preview" }).click();
  await expect(page.getByRole("heading", { level: 1, name: `Links to a preview of ${title}` })).toBeVisible();

  await page.getByRole("spinbutton", { name: "Days it works" }).fill("2");
  await page.getByRole("button", { name: "Make a link" }).click();
  const field = page.getByRole("textbox", { name: "Address of the link" });
  await expect(field).toBeVisible();
  const address = await field.inputValue();
  expect(address).toMatch(/\/shared-preview\/item\?token=[0-9a-f]{64}$/);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.getByRole("button", { name: "Copy the link" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Copied" })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(address);
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  const { pathname, search } = new URL(address);
  const shared = pathname + search;
  await seen(browser, baseURL, shared, title);

  await openDrawn(page, page.url());
  await expect(page.getByRole("textbox", { name: "Address of the link" })).toHaveCount(0);
  await page.getByRole("button", { name: /^Withdraw the link by/ }).click();
  await submit(page, () => page.getByRole("dialog").getByRole("button", { name: "Withdraw" }).click());
  await expect(page.getByText("No link shares a preview of this item.")).toBeVisible();
  await seen(browser, baseURL, shared, undefined);
});

/** What somebody without an account sees at `shared`: the draft `title`, or that there is no page. */
async function seen(browser: Browser, baseURL: string | undefined, shared: string, title: string | undefined): Promise<void> {
  const context = await browser.newContext({ baseURL });
  const visitor = await context.newPage();
  const response = await visitor.goto(shared);
  if (title === undefined) {
    expect(response?.status()).toBe(404);
  } else {
    expect(response?.headers()["referrer-policy"]).toBe("no-referrer");
    await expect(visitor.getByRole("heading", { level: 1, name: title })).toBeVisible();
    const bar = visitor.getByRole("region", { name: "Preview of something that is not published" });
    await expect(bar).toContainText("may still change");
    await expect(bar.locator("time")).toBeVisible();
    expect((await new AxeBuilder({ page: visitor }).analyze()).violations).toEqual([]);
    expect(await context.cookies()).toEqual([]);
  }
  await context.close();
}
