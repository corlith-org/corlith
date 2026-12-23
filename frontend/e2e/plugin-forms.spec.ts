import { A_MOMENT, enableFairs, hasFairs, PACKAGE, violations } from "./fairs";
import { expect, login, test } from "./support";

/** What a plugin can ask of a form, with `examples/plugins/fairs`: its look, its inputs, and what they do while a visitor types. */
test.describe("the forms of a plugin", () => {
  test.skip(!hasFairs, `plugin package not found at ${PACKAGE} (set E2E_FAIRS_PACKAGE)`);

  test.beforeAll(({ browser }) => enableFairs(browser));

  for (const colorScheme of ["light", "dark"] as const) {
    test(`one form in six looks can be read in each (${colorScheme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      await page.goto("/plugins/fairs/looks");
      const forms = page.locator("form.ui-form");
      await expect(forms).toHaveCount(6);
      expect(await violations(page)).toEqual([]);
      const first = forms.first();
      const place = async (name: string, form = first) => (await form.getByLabel(name, { exact: true }).boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
      // Two in a row with their boxes on one line, whatever stands above one of them.
      const [name, email] = [await place("Your name"), await place("Your email")];
      expect(Math.abs(name.y - email.y)).toBeLessThan(2);
      expect(email.x).toBeGreaterThan(name.x + name.width);
      // The label nobody sees is still the name of its box.
      await expect(first.getByRole("textbox", { name: "Street and number" })).toBeVisible();
      await expect(first.locator("label", { hasText: "Street and number" })).toHaveClass(/visually-hidden/);
      const label = async (text: string, form = first) => (await form.locator(".field__label", { hasText: text }).boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
      expect(Math.abs((await label("Your name")).y - (await label("Your email")).y)).toBeLessThan(2);
      await expect(first.getByRole("textbox", { name: "Your email" })).toHaveAccessibleDescription("For the confirmation only.");
      // Beside: every label in one column and every box in another, a hidden label and a legend too.
      const beside = forms.nth(4);
      const labels = await Promise.all(["Your name", "Your email", "Street and number", "Post code", "Which days?", "How will you pay?"].map((text) => label(text, beside)));
      expect(new Set(labels.map(({ x }) => Math.round(x))).size).toBe(1);
      const boxes = await Promise.all(["Your name", "Your email", "Street and number", "Post code"].map((text) => place(text, beside)));
      expect(new Set(boxes.map(({ x }) => Math.round(x))).size).toBe(1);
      expect(boxes[0]?.x).toBeGreaterThan((labels[0]?.x ?? 0) + 40);
      expect(boxes.every(({ y }, at) => Math.abs(y - (labels[at]?.y ?? 0)) < 12)).toBe(true);

      const friday = await place("Friday", beside);
      expect(friday.x).toBeGreaterThan((labels[4]?.x ?? 0) + (labels[4]?.width ?? 0) - 1);
      expect(Math.abs(friday.y - (labels[4]?.y ?? 0))).toBeLessThan(20);

      // From right to left it is the mirror image.
      await page.evaluate(() => {
        document.documentElement.dir = "rtl";
      });
      expect((await place("Your email")).x).toBeLessThan((await place("Your name")).x);
      expect((await place("Your name", beside)).x).toBeLessThan((await label("Your name", beside)).x);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      await page.evaluate(() => {
        document.documentElement.dir = "ltr";
      });
      await page.keyboard.press("Tab");
      await forms.nth(3).getByRole("textbox", { name: "Your name" }).focus();
      await expect(forms.nth(3).getByRole("textbox", { name: "Your name" })).toHaveCSS("outline-style", "solid");

      await page.setViewportSize({ width: 320, height: 800 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      expect((await place("Your email")).y).toBeGreaterThan((await place("Your name")).y + 10);
      expect(await violations(page)).toEqual([]);
    });
  }

  for (const colorScheme of ["light", "dark"] as const) {
    test(`steps, a list to search, notes and marks (${colorScheme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      // The package shows two pictures that a site of tests does not have.
      await page.route("**/files/*", (route) => route.fulfill({ contentType: "image/svg+xml", body: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path fill="#888" d="M0 0h8v8H0z"/></svg>' }));
      await page.goto("/plugins/fairs/inputs");
      const country = page.getByRole("combobox", { name: "Country" });
      await expect(country).toHaveAttribute("aria-expanded", "false");
      await country.fill("ost");
      await expect(page.getByRole("option")).toHaveText(["Österreich"]);
      expect(await violations(page)).toEqual([]);
      await page.keyboard.press("Enter");
      await expect(country).toHaveValue("Österreich");
      await expect(page.getByRole("listbox")).toBeHidden();
      await expect(page.getByRole("textbox", { name: "Your address" })).not.toBeEditable();
      const metres = page.getByRole("spinbutton", { name: "Metres of stall" });
      await metres.focus();
      await page.keyboard.press("ArrowUp");
      await expect(metres).toHaveValue("2.5");
      await expect(page.getByRole("link", { name: /^the terms of the hall/ })).toHaveAttribute("target", "_blank");
      await expect(page.getByRole("radio", { name: "Van", exact: true })).toBeVisible();
      expect(await violations(page)).toEqual([]);
      await page.setViewportSize({ width: 320, height: 800 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      expect(await violations(page)).toEqual([]);
    });
  }

  test("a message is helped along while it is typed, and its confirmation takes the focus", async ({ page }) => {
    await page.goto("/plugins/fairs/message");
    const email = page.getByRole("textbox", { name: "Your email" });
    await email.pressSequentially("ada@gmial.com");
    await expect(page.getByText("Did you mean ada@gmail.com?")).toBeVisible();
    expect(await violations(page)).toEqual([]);
    await page.keyboard.press("Tab");
    await page.keyboard.press("Enter");
    await expect(email).toHaveValue("ada@gmail.com");
    await expect(email).toBeFocused();
    await page.getByRole("textbox", { name: "What is it about?" }).fill("Pears");
    await expect(page.locator(".ui-typed").first()).toContainText("Characters: 5 of 80");
    await page.getByRole("textbox", { name: "Your message" }).fill("Are there any?");
    await page.waitForTimeout(A_MOMENT);
    await page.getByRole("button", { name: "Send the message" }).click();
    await expect(page.locator(".ui-answer")).toBeFocused();
    await expect(page.locator(".ui-answer")).toContainText("We write to ada@gmail.com.");
    expect(await violations(page)).toEqual([]);
  });

  test("what was typed before the scripts came counts", async ({ page }) => {
    test.skip(process.env.E2E_SSR === "off", "needs the render service");
    await page.route("**/*.js", async (route) => {
      await new Promise((done) => setTimeout(done, 1500));
      await route.continue();
    });
    await page.goto("/plugins/fairs/message", { waitUntil: "commit" });
    await page.getByRole("textbox", { name: "Your email" }).fill("ada@gmial.com");
    await expect(page.locator(".ui-typed")).toHaveCount(0);
    await expect(page.getByText("Did you mean ada@gmail.com?")).toBeVisible({ timeout: 15_000 });

    await page.goto("/plugins/fairs/inputs", { waitUntil: "commit" });
    await page.locator("select[name=country]").selectOption({ label: "Italy" });
    await expect(page.locator("select[name=country]")).toHaveCount(0, { timeout: 15_000 });
    await expect(page.getByRole("combobox", { name: "Country" })).toHaveValue("Italy");
  });

  test.describe("without scripts", () => {
    test.use({ javaScriptEnabled: false });

    test("a list to search is a select", async ({ page }) => {
      test.skip(process.env.E2E_SSR === "off", "needs the render service");
      await page.goto("/plugins/fairs/inputs");
      const country = page.locator("select[name=country]");
      await country.selectOption({ label: "Österreich" });
      await expect(country).toHaveValue(/.+/);
      await expect(page.locator(".ui-note")).toBeVisible();
    });
  });

  test("whoever places a form chooses its look, and copies it", async ({ page }) => {
    await login(page);
    await page.goto("/admin/placements");
    await page.getByRole("combobox", { name: "Kind of piece" }).selectOption({ label: "Plugin piece" });
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByRole("combobox", { name: "Piece", exact: true }).selectOption({ label: "Events: Keep a place" });
    const look = page.getByRole("group", { name: "Look" });
    await look.getByRole("button", { name: "Modern" }).click();
    await look.getByRole("combobox", { name: "Colours" }).selectOption({ label: "On the theme’s accent" });
    await expect(look.getByRole("textbox", { name: "This look as text" })).toHaveValue("colours=accent;boxes=filled;corners=rounded;spacing=loose;controls=large");
    expect(await violations(page)).toEqual([]);
    await look.getByRole("button", { name: "As the theme has it" }).click();
    await expect(look.getByRole("combobox", { name: "Colours" })).toHaveValue("page");
  });
});
