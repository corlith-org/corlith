import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { ensureLanguages, expect, login, openDrawn, submit, test, unique } from "./support";

/** Replace every placement with none (the zones show their defaults). */
async function clearPlacements(page: Page): Promise<void> {
  await openDrawn(page, "/admin/placements");
  const remove = page.getByRole("button", { name: /^Remove / });
  while ((await remove.count()) > 0) {
    await remove.first().click();
  }
  await page.getByRole("button", { name: "Save the pieces" }).click();
  await expect(page.getByText("Saved the placements.")).toBeVisible();
}

async function addText(page: Page, zone: string, heading: string, text: string): Promise<void> {
  await page.getByRole("combobox", { name: "Kind of piece" }).selectOption("text");
  await page.getByRole("combobox", { name: "Zone", exact: true }).first().selectOption(zone);
  await page.getByRole("button", { name: "Add", exact: true }).click();
  const region = page.getByRole("region", { name: new RegExp(zone === "feature" ? "^Feature" : "^Footer") });
  const piece = region.getByRole("group", { name: /^Piece text/ }).last();
  const details = piece.locator("xpath=following-sibling::*").first();
  // The heading last: the piece is then named by it, so this locator would no longer find it.
  await details.getByRole("textbox", { name: "Text" }).fill(text);
  await details.getByRole("textbox", { name: "Heading" }).fill(heading);
}

test.describe("pieces in zones", () => {
  test("a site builder places text pieces and orders them with the keyboard", async ({ page, browser }) => {
    await login(page);
    await clearPlacements(page);
    const first = unique("Opening hours");
    const second = unique("Contact");
    await addText(page, "footer", first, "Monday to Friday");
    await addText(page, "footer", second, "hello@example.org");
    // Keyboard only: focus the first piece's "Move down" and press Enter.
    const moveDown = page.getByRole("button", { name: `Move down: ${first}` });
    await moveDown.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByText(new RegExp(`${first} moved down`))).toBeAttached();
    await page.getByRole("button", { name: "Save the pieces" }).click();
    await expect(page.getByText("Saved the placements.")).toBeVisible();

    const visitor = await browser.newPage();
    await visitor.goto("/");
    // The footer: a zone of every theme and of the built-in look (the site may use either here).
    const footer = visitor.getByRole("contentinfo");
    await expect(footer.getByRole("heading")).toHaveText([second, first]);
    await visitor.close();
    await clearPlacements(page);
  });

  test("a piece for one role is never shown to visitors", async ({ page, browser }) => {
    await login(page);
    await clearPlacements(page);
    const staff = unique("Staff notice");
    await addText(page, "footer", staff, "Meeting at noon");
    const details = page.getByRole("region", { name: /^Footer/ });
    await details.getByRole("checkbox", { name: "Administrator" }).check();
    await page.getByRole("button", { name: "Save the pieces" }).click();
    await expect(page.getByText("Saved the placements.")).toBeVisible();
    await page.goto("/");
    await expect(page.getByRole("heading", { name: staff })).toBeVisible();
    const visitor = await browser.newPage();
    for (let visit = 0; visit < 2; visit += 1) {
      await visitor.goto("/");
      await expect(visitor.getByRole("heading", { name: staff })).toHaveCount(0);
    }
    await visitor.close();
    await clearPlacements(page);
  });

  test("a menu piece and page conditions", async ({ page, browser }) => {
    await login(page);
    // A link of its own in the main menu (a menu piece of an empty menu shows nothing).
    const linkText = unique("Harbour office");
    await page.goto("/admin/menus/main");
    await page.getByRole("textbox", { name: "Link text" }).fill(linkText);
    await page.getByRole("combobox", { name: "Links to" }).selectOption("url");
    await page.getByRole("textbox", { name: "Web address" }).fill("https://example.org/office");
    await page.getByRole("button", { name: "Add link" }).click();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await clearPlacements(page);
    await page.getByRole("combobox", { name: "Kind of piece" }).selectOption("menu");
    await page.getByRole("combobox", { name: "Zone", exact: true }).first().selectOption("footer");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    const footer = page.getByRole("region", { name: /^Footer/ });
    await footer.getByRole("combobox", { name: "Menu" }).selectOption("main");
    await footer.getByRole("textbox", { name: /Pages/ }).fill("/login");
    await page.getByRole("button", { name: "Save the pieces" }).click();
    await expect(page.getByText("Saved the placements.")).toBeVisible();
    const visitor = await browser.newPage();
    // The condition holds on the sign-in page only; elsewhere the footer shows its default.
    await visitor.goto("/login");
    await expect(visitor.getByRole("contentinfo").getByRole("link", { name: linkText })).toBeVisible();
    await visitor.goto("/");
    await expect(visitor.getByRole("contentinfo").getByRole("link", { name: linkText })).toHaveCount(0);
    await visitor.close();
    await clearPlacements(page);
  });

  test("a piece for one language shows only on that language's pages", async ({ page, browser }) => {
    await login(page);
    await ensureLanguages(page, [["fr", "Français", "ltr"]]);
    await clearPlacements(page);
    const french = unique("Bienvenue");
    await addText(page, "footer", french, "Ouvert du lundi au vendredi");
    const details = page.getByRole("region", { name: /^Footer/ });
    await details.getByRole("group", { name: "Languages" }).getByRole("checkbox", { name: "Français" }).check();
    await page.getByRole("button", { name: "Save the pieces" }).click();
    await expect(page.getByText("Saved the placements.")).toBeVisible();
    const visitor = await browser.newPage();
    // Either order, twice: one language's pieces are never served for the other.
    for (let visit = 0; visit < 2; visit += 1) {
      await visitor.goto("/");
      await expect(visitor.getByRole("heading", { name: french })).toHaveCount(0);
      await visitor.goto("/fr");
      await expect(visitor.getByRole("heading", { name: french })).toBeVisible();
      await expect(visitor.locator("html")).toHaveAttribute("lang", "fr");
    }
    await visitor.close();
    await clearPlacements(page);
  });

  test("the pieces page is accessible", async ({ page }) => {
    await login(page);
    await page.goto("/admin/placements");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
    expect(results.violations.map((violation) => `${violation.id}: ${violation.help}`)).toEqual([]);
  });
});
