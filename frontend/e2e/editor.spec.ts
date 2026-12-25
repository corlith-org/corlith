import AxeBuilder from "@axe-core/playwright";
import { expectAccessible } from "./accessible";
import { expect, login, submit, test, unique } from "./support";

/**
 * The content editor: a composition written with the keyboard alone (parts added from the
 * menu and with `/`, text marked with shortcuts, parts moved with buttons, undo), autosaved
 * and offered back after a reload, previewed in a new window that is never stored or indexed,
 * shown on the public page as parts (never as markup), and scheduled in the site's time zone.
 */

const token = unique("e").slice(2);
const title = `Composed ${token}`;

test.describe.serial("the content editor", () => {
  let subtype = "";

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await login(page);
    await page.goto("/admin/structure/content/new");
    await page.locator("#label").fill(unique("Composed"));
    subtype = await page.locator("#name").inputValue();
    await page.getByRole("button", { name: "Add field" }).click();
    await page.locator("#def-0-label").fill("Story");
    await page.locator("#def-0-type").selectOption("composition");
    await submit(page, () => page.getByRole("button", { name: "Save subtype" }).click());
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("a composition is written with the keyboard alone", async ({ page }) => {
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    // Add a paragraph from the menu.
    const add = page.getByRole("button", { name: "Add part" });
    await add.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("menuitem", { name: "Paragraph" })).toBeFocused();
    await page.keyboard.press("Enter");
    const paragraph = page.getByRole("textbox", { name: "Paragraph" });
    await expect(paragraph).toBeFocused();
    await page.keyboard.type(`Hello ${token}`);
    // Select the token and make it strong.
    for (let i = 0; i < token.length; i += 1) {
      await page.keyboard.press("Shift+ArrowLeft");
    }
    await page.keyboard.press("Control+b");
    await expect(paragraph.locator("strong")).toHaveText(token);
    // Enter starts a new paragraph; `/` there opens the menu to make it a heading.
    // The End key of a Mac moves no caret: the token would stay selected, and Enter replace it.
    await page.keyboard.press(process.platform === "darwin" ? "Meta+ArrowRight" : "End");
    await page.keyboard.press("Enter");
    await page.keyboard.press("/");
    await expect(page.getByRole("menu", { name: /Change to/ })).toBeVisible();
    await page.keyboard.type("hea");
    await page.keyboard.press("Enter");
    const heading = page.getByRole("textbox", { name: "Heading" });
    await expect(heading).toBeFocused();
    await page.keyboard.type("A heading");
    // Move the heading up: the button keeps focus and the move is announced.
    const up = page.getByRole("button", { name: /^Move up: Heading/ });
    await up.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("status").filter({ hasText: "moved up: now 1 of 2" })).toBeAttached();
    // Undo puts it back; redo moves it again.
    await page.keyboard.press("Control+z");
    await expect(page.getByRole("status").filter({ hasText: "Undone." })).toBeAttached();
    await page.keyboard.press("Control+Shift+z");
    // Pasting markup inserts its text only.
    await paragraph.click();
    await page.evaluate(() => {
      const target = document.querySelector<HTMLElement>(".composer__text");
      const data = new DataTransfer();
      data.setData("text/html", '<img src=x onerror="window.pwned = true">');
      data.setData("text/plain", " pasted");
      target?.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
    await expect(page.locator(".composer img")).toHaveCount(0);
    expect(await page.evaluate(() => (window as unknown as { pwned?: boolean }).pwned)).toBeUndefined();
    const results = await new AxeBuilder({ page }).include(".composer").analyze();
    expect(results.violations).toEqual([]);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await expect(page.getByText(`Created “${title}”`)).toBeVisible();
  });

  test("the public page shows the parts as text, never as markup", async ({ page }) => {
    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.getByRole("link", { name: "View", exact: true }).click();
    await expect(page.getByRole("heading", { level: 2, name: "A heading" })).toBeVisible();
    // The text pasted at the end of the strong run (see the first test) continues it.
    await expect(page.locator(".composition strong")).toHaveText(`${token} pasted`);
  });

  test("an unsaved edit is autosaved, previewed in a new window and offered back after a reload", async ({ page, context }) => {
    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.waitForURL(/\/edit$/);
    const edit = page.url();
    await page.getByLabel("Title", { exact: true }).fill(`${title} (draft)`);
    await expect(page.getByText(/Draft saved/)).toBeVisible({ timeout: 10_000 });
    // The preview opens in a new window: the draft, marked as such, not stored, not indexed.
    const [preview] = await Promise.all([context.waitForEvent("page"), page.getByRole("button", { name: "Preview" }).click()]);
    const answer = await preview.waitForResponse((response) => response.url().includes("/preview"));
    expect(answer.headers()["cache-control"]).toBe("no-store");
    expect(answer.headers()["x-robots-tag"]).toBe("noindex, nofollow");
    await expect(preview.getByRole("heading", { level: 1, name: `${title} (draft)` })).toBeVisible();
    await expect(preview.getByText(/This is your unsaved draft/)).toBeVisible();
    await preview.close();
    // A reload offers the draft back.
    await page.goto(edit);
    await expect(page.getByText("You have unsaved changes")).toBeVisible();
    await page.getByRole("button", { name: "Restore my changes" }).click();
    await expect(page.getByLabel("Title", { exact: true })).toHaveValue(`${title} (draft)`);
    // The public page still shows the saved title.
    const anonymous = await context.browser()?.newPage();
    if (anonymous !== undefined) {
      await anonymous.goto(edit.replace(/\/admin\/content\/content\/([^/]+)\/edit$/, "/content/$1"));
      await expect(anonymous.getByRole("heading", { level: 1, name: title, exact: true })).toBeVisible();
      await anonymous.close();
    }
  });

  test("publishing is scheduled in the site's time zone", async ({ page }) => {
    await page.goto("/admin/content/content?q=" + encodeURIComponent(title));
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.getByLabel(/^Unpublish at/).fill("2030-01-15T09:30");
    await submit(page, () => page.getByRole("button", { name: "Save schedule" }).click());
    await expect(page.getByText("Saved the schedule.")).toBeVisible();
    await page.goto("/admin/scheduled");
    const row = page.getByRole("row", { name: new RegExp(title) });
    await expect(row).toContainText("2030-01-15 09:30");
    await expect(row).toContainText("Unpublish");
    // `a11y.spec.ts` sees the page before anything is scheduled.
    await expectAccessible(page, "a list of scheduled changes");
  });
});
