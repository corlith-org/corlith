import { ensureLanguages, expect, login, submit, test } from "./support";

test.describe("account cards", () => {
  test("an account's card stays private until the site opts in, then shows only its public fields", async ({ page, context }) => {
    await login(page);
    // One's own card: a display name and a link.
    await page.goto("/admin/account/card");
    await expect(page.getByRole("heading", { name: "Your account card" })).toBeVisible();
    await expect(page.getByText("Cards are private on this site")).toBeVisible();
    await page.getByLabel("Display name").fill("The Site Keeper");
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await expect(page.getByText("Saved the card of The Site Keeper.")).toBeVisible();

    // The site makes cards of accounts that choose public, with bylines and public links.
    await page.goto("/admin/people/cards");
    await page.getByLabel("Public card pages").selectOption("chosen");
    await page.getByLabel("Name authors on public pages").check();
    await page.getByLabel("Links").selectOption("public");
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await expect(page.getByText("Saved the card settings.")).toBeVisible();

    // The account turns its card on: the form says the settings changed since its last save
    // and what showing the card makes public; saving agrees to those terms.
    await page.goto("/admin/account/card");
    await expect(page.getByText("The card settings changed")).toBeVisible();
    await expect(page.getByText("If this card is shown publicly, everyone may see its display name and: Links.")).toBeVisible();
    await page.getByLabel("Show this card publicly").check();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    const publicLink = page.getByRole("link", { name: "Public page" });
    await expect(publicLink).toBeVisible();
    const href = await publicLink.getAttribute("href");
    expect(href).toMatch(/^\/cards\/[0-9a-f-]{36}$/);

    // A visitor sees the card's page; an unknown card answers like any unknown address.
    const visitor = await context.browser()?.newContext();
    if (visitor === undefined) {
      throw new Error("no browser");
    }
    const anonymous = await visitor.newPage();
    const shown = await anonymous.goto(href ?? "/");
    expect(shown?.headers()["x-robots-tag"]).toBe("noindex, nofollow");
    await expect(anonymous.getByRole("heading", { name: "The Site Keeper" })).toBeVisible();
    const missing = await anonymous.goto("/cards/0190a000-0000-7000-8000-000000000000");
    expect(missing?.status()).toBe(404);

    // Turned off again: gone for visitors.
    await page.goto("/admin/account/card");
    await page.getByLabel("Show this card publicly").uncheck();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    const gone = await anonymous.goto(href ?? "/");
    expect(gone?.status()).toBe(404);
    await visitor.close();
  });

  test("an account translates its own card's display name, and removes the translation", async ({ page }) => {
    await login(page);
    await ensureLanguages(page, [["fr", "Français", "ltr"]]);
    await page.goto("/admin/account/card");
    await page.getByLabel("Display name").fill("The Site Keeper");
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    const switcher = page.getByRole("navigation", { name: "Languages of this card" });
    // The site may have other languages, in which the card is not translated either.
    const french = switcher.getByRole("listitem").filter({ has: page.getByText("Français") });
    await expect(french.getByText("(not translated)")).toBeVisible();
    await switcher.getByRole("link", { name: "Français" }).click();
    await expect(page.getByText("Translating into Français")).toBeVisible();
    await expect(page.locator("form.form")).toHaveAttribute("lang", "fr");
    await expect(page.getByLabel("Show this card publicly")).toHaveCount(0);
    await page.getByLabel("Display name").fill("Le Gardien du site");
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await expect(page.getByText("Saved the card of Le Gardien du site.")).toBeVisible();
    await expect(french).toBeVisible();
    await expect(french.getByText("(not translated)")).toHaveCount(0);
    await submit(page, () => page.getByRole("button", { name: "Remove the Français translation" }).click());
    await expect(page.getByText("Removed the translation of the card.")).toBeVisible();
    await expect(page.getByLabel("Display name")).toHaveValue("The Site Keeper");
  });
});
