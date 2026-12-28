import type { Page, Response } from "@playwright/test";
import { A_MOMENT, enableFairs, hasFairs, PACKAGE, violations } from "./fairs";
import { expect, login, test } from "./support";

/**
 * What a plugin shows to visitors, with `examples/plugins/fairs` (`fairs.tar.gz`): its pages in
 * the site's theme, its form with and without scripts, and every node and input, held to WCAG 2.2
 * AA in the light and the dark scheme.
 */
async function book(page: Page): Promise<void> {
  await page.goto("/events");
  await page.getByRole("link", { name: "Details and booking" }).first().click();
  await expect(page).toHaveURL(/\/events\/spring-fair$/);
  await page.getByLabel("Your name").fill("Ada");
  await page.getByLabel("Your email").fill("ada@example.org");
  await page.getByLabel("Seats").fill("2");
}

test.describe("a plugin's pages for visitors", () => {
  test.skip(!hasFairs, `plugin package not found at ${PACKAGE} (set E2E_FAIRS_PACKAGE)`);

  test.beforeAll(({ browser }) => enableFairs(browser));

  for (const javaScriptEnabled of [true, false]) {
    test.describe(javaScriptEnabled ? "with scripts" : "without scripts", () => {
      test.use({ javaScriptEnabled });

      test("a booking is filled in, sent and answered", async ({ page, context }) => {
        test.skip(!javaScriptEnabled && process.env.E2E_SSR === "off", "needs the render service");
        await book(page);
        const diet = page.getByLabel("What do you not eat?");
        if (javaScriptEnabled) {
          await expect(diet).toBeHidden();
        } else {
          await expect(diet).toBeVisible();
        }
        await page.getByLabel("Yes").check();
        await expect(diet).toBeVisible();
        expect(await context.cookies()).toEqual([]);
        await page.waitForTimeout(A_MOMENT);
        if (!javaScriptEnabled) {
          // Lunch without a diet: the server asks again, and keeps what was filled in.
          await page.getByRole("button", { name: "Book" }).click();
          await expect(page.getByText("Please check these answers:")).toBeVisible();
          await expect(page.getByLabel("Your name")).toHaveValue("Ada");
          await page.waitForTimeout(A_MOMENT);
        }
        await diet.fill("Nuts");
        await page.getByRole("button", { name: "Book" }).click();
        await expect(page.getByRole("heading", { level: 1, name: "You are booked" })).toBeVisible();
        await expect(page.getByText("Thank you, Ada: 2 seats.")).toBeVisible();
      });
    });
  }

  test.describe("before any script", () => {
    test.use({ javaScriptEnabled: false });

    test("a plugin's page links the styles of what it shows, and hides the trap field", async ({ page }) => {
      test.skip(process.env.E2E_SSR === "off", "needs the render service");
      await page.goto("/plugins/fairs/showcase");
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("Everything a plugin can show");
      // Of the sheets the server links, one has the rules of plugins' documents.
      const linked = await page
        .locator('head link[rel="stylesheet"][href^="/build/"]')
        .evaluateAll((links) => links.map((link) => (link as HTMLLinkElement).href));
      const sheets = await Promise.all(linked.map(async (href) => (await page.request.get(href)).text()));
      expect(sheets.filter((sheet) => sheet.includes(".ui-trap"))).toHaveLength(1);
      const trap = page.locator(".ui-trap").first();
      await expect(trap).toBeAttached();
      // Not `display: none`, which programs look for: a clipped point.
      expect(await trap.boundingBox()).toMatchObject({ width: 1, height: 1 });
      await expect(trap).toHaveCSS("clip-path", "inset(50%)");
    });
  });

  for (const colorScheme of ["light", "dark"] as const) {
    test(`everything a plugin can show is accessible (${colorScheme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      await page.goto("/plugins/fairs/showcase");
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("Everything a plugin can show");
      expect(await violations(page)).toEqual([]);
      await page.getByRole("button", { name: "Show the terms" }).click();
      await expect(page.getByRole("dialog", { name: "Terms" })).toBeVisible();
      expect(await violations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await page.getByRole("tab", { name: "Getting here" }).click();
      // The form's steps, one by one.
      await page.getByLabel("Name", { exact: true }).fill("Ada");
      await page.getByLabel("Email").fill("ada@example.org");
      await page.getByRole("button", { name: "Next" }).click();
      await expect(page.getByLabel("Seats", { exact: true })).toBeVisible();
      await page.getByLabel("With lunch").check();
      await page.getByLabel("What do you not eat?").fill("Nuts");
      await page.getByLabel("By train").first().check();
      await page.getByRole("button", { name: "Add another" }).click();
      expect(await violations(page)).toEqual([]);
      await page.getByLabel("Guest").first().fill("Bo");
      await page.getByRole("button", { name: "Next" }).click();
      await expect(page.locator("output")).toHaveText("€34.00");
      expect(await violations(page)).toEqual([]);
      await page.setViewportSize({ width: 320, height: 800 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      expect(await violations(page)).toEqual([]);
    });
  }

  for (const colorScheme of ["light", "dark"] as const) {
    test(`the larger nodes and newer inputs are accessible (${colorScheme})`, async ({ page }) => {
      const elsewhere: string[] = [];
      page.on("request", (request) => {
        if (new URL(request.url()).origin !== new URL(page.url() === "about:blank" ? request.url() : page.url()).origin) {
          elsewhere.push(request.url());
        }
      });
      await page.emulateMedia({ colorScheme });
      await page.goto("/plugins/fairs/larger");
      const next = page.getByRole("region", { name: "The fair in pictures" }).getByRole("button", { name: "Next" });
      await expect(next).toBeVisible();
      expect(await violations(page)).toEqual([]);
      await next.click();
      await expect(page.getByRole("heading", { name: "Music all day" })).toBeInViewport();
      // One button in the corner, its window beside it, and the focus back where it was.
      const ask = page.getByRole("button", { name: "Ask us" });
      await ask.click();
      await expect(page.getByRole("dialog", { name: "Ask us" })).toBeVisible();
      expect(await violations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(ask).toBeFocused();
      await page.getByText("Move: Build the stalls").click();
      await page.getByRole("slider", { name: "The hall before and after" }).press("ArrowRight");
      // Only its part of the page changes.
      await page.getByRole("link", { name: "Look again" }).click();
      await expect(page.getByText(/seats left, asked/)).toBeVisible();
      await expect(page).toHaveURL(/\/larger$/);
      await page.waitForTimeout(A_MOMENT);
      await page.getByLabel("Row", { exact: true }).fill("C");
      await page.getByRole("button", { name: "Find seats" }).click();
      await expect(page.getByText("row=C")).toBeVisible();
      await expect(page).toHaveURL(/\/larger$/);
      expect(await violations(page)).toEqual([]);
      await page.setViewportSize({ width: 320, height: 800 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      expect(await violations(page)).toEqual([]);
      expect(elsewhere).toEqual([]);
    });
  }

  test.describe("the larger nodes without scripts", () => {
    test.use({ javaScriptEnabled: false });

    test("are all there, and a table and an entry are saved", async ({ page }) => {
      test.skip(process.env.E2E_SSR === "off", "needs the render service");
      await page.goto("/plugins/fairs/larger");
      await expect(page.getByRole("heading", { name: "Music all day" })).toBeVisible();
      await expect(page.getByText("See you in April")).toBeVisible();
      await expect(page.getByRole("link", { name: "Save the PDF" })).toHaveAttribute("download", "");
      await page.waitForTimeout(A_MOMENT);
      await page.getByText("Move: Build the stalls").click();
      const move = page.locator('form[data-entry="setup"]').first();
      await move.getByLabel("New start (UTC)").fill("2027-04-15T10:00");
      await move.getByRole("button", { name: "Move" }).click();
      await expect(page.getByText(/id=setup&starts=2027-04-15T10:00/)).toBeVisible();
      await page.goto("/plugins/fairs/larger");
      await page.waitForTimeout(A_MOMENT);
      await page.getByRole("spinbutton", { name: "Chairs: Count" }).fill("80");
      await page.getByRole("button", { name: "Save the stock" }).click();
      await expect(page.getByText(/chairs.count=80/)).toBeVisible();
    });
  });

  for (const javaScriptEnabled of [true, false]) {
    test.describe(`a form with a file and a challenge ${javaScriptEnabled ? "with" : "without"} scripts`, () => {
      test.use({ javaScriptEnabled });

      test("is answered from the keyboard, and keeps what was typed after a wrong answer", async ({ page }) => {
        test.skip(!javaScriptEnabled && process.env.E2E_SSR === "off", "needs the render service");
        const plan = { name: "stall.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.7\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n") };
        const question = page.getByLabel(/What is|plus/);
        const fill = async (answer: string) => {
          await page.getByLabel("Plan of your stall").setInputFiles(plan);
          await page.getByLabel("Plan of your stall").focus();
          await page.keyboard.press("Tab");
          await expect(question).toBeFocused();
          await page.keyboard.type(answer);
          await page.waitForTimeout(A_MOMENT);
          await page.keyboard.press("Enter");
        };
        await page.goto("/plugins/fairs/apply");
        await page.getByLabel("What do you sell?").fill("Pears");
        if (javaScriptEnabled) {
          expect(await violations(page)).toEqual([]);
        }
        await fill("0");
        await expect(page.getByText("Please check these answers:")).toBeVisible();
        await expect(page.getByLabel("What do you sell?")).toHaveValue("Pears");
        await expect(page.getByText("Please choose the file again")).toBeVisible();
        await expect(question).toHaveValue("");
        if (javaScriptEnabled) {
          expect(await violations(page)).toEqual([]);
          await page.emulateMedia({ colorScheme: "dark" });
          // A theme may fade from one scheme to the other.
          await page.waitForTimeout(1000);
          expect(await violations(page)).toEqual([]);
        }
        const words = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
        const asked = (await page.locator("label", { hasText: /What is|plus/ }).textContent()) ?? "";
        const sum = asked
          .split(/[^a-z]+/)
          .map((word) => words.indexOf(word) + 1)
          .reduce((a, b) => a + b, 0);
        await fill(String(sum));
        await expect(page.getByText(/We have stall.pdf/)).toBeVisible();
      });
    });
  }

  for (const place of ["desk", "office"] as const) {
    test(`a list is worked from the keyboard (${place === "desk" ? "site" : "administration"})`, async ({ page }) => {
      if (place === "office") {
        await login(page);
      }
      const accessible = async () => {
        for (const colorScheme of ["light", "dark"] as const) {
          await page.emulateMedia({ colorScheme });
          // A theme may fade from one scheme to the other.
          await page.waitForTimeout(1000);
          expect(await violations(page)).toEqual([]);
        }
      };
      await page.goto(`/plugins/fairs/${place}`);
      const sections = page.getByRole("navigation", { name: "Events" });
      await expect(sections.getByRole("link", { name: "Stalls" })).toHaveAttribute("aria-current", "page");
      const more = page.getByRole("button", { name: "More: Bread" });
      await more.focus();
      await page.keyboard.press("Enter");
      await accessible();
      await page.keyboard.press("Tab");
      await expect(page.getByRole("button", { name: "Copy: Bread" })).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(more).toBeFocused();
      await expect(page.getByRole("button", { name: "Copy: Bread" })).toBeHidden();

      // Asked in red, with the way back first and the focus not on what cannot be undone.
      await page.keyboard.press("Enter");
      await page.getByRole("button", { name: "Remove: Bread" }).focus();
      await page.waitForTimeout(A_MOMENT);
      await page.keyboard.press("Enter");
      const remove = page.getByRole("button", { name: "Remove", exact: true });
      const cancel = page.getByRole("link", { name: "Cancel" });
      await expect(page.getByText("Remove Bread? This cannot be undone.")).toBeVisible();
      await expect(remove).not.toBeFocused();
      const paint = await remove.evaluate((button) => getComputedStyle(button).backgroundColor);
      expect(paint).not.toBe(await cancel.evaluate((link) => getComputedStyle(link).backgroundColor));
      await accessible();
      await cancel.focus();
      await page.keyboard.press("Tab");
      await expect(remove).toBeFocused();
      await page.keyboard.press("Shift+Tab");
      await page.keyboard.press("Enter");
      await expect(page).toHaveURL(new RegExp(`/plugins/fairs/${place}$`));

      // Still ticked after "Down", and again from the answer's own page.
      const bread = page.getByRole("checkbox", { name: "Choose Bread" });
      await bread.focus();
      await page.keyboard.press("Space");
      for (const label of ["Down", "Up"]) {
        await page.waitForTimeout(A_MOMENT);
        await page.getByRole("button", { name: label, exact: true }).focus();
        await page.keyboard.press("Enter");
        await expect(page.getByText(`${label.toLowerCase()} bread`)).toBeVisible();
        await expect(bread).toBeChecked();
      }

      // The filters stand in one row, the later ones folded away until they are used.
      await expect(page.getByLabel("Since")).toBeHidden();
      const top = async (label: string) => Math.round((await page.getByLabel(label, { exact: true }).boundingBox())?.y ?? -1);
      expect(Math.abs((await top("Name")) - (await top("Kind")))).toBeLessThan(4);
      await page.getByText("More filters").click();
      await page.getByLabel("Since").fill("2027-01-01");
      await page.getByRole("button", { name: "Show" }).click();
      await expect(page).toHaveURL(/since=2027-01-01/);
      await expect(page.getByLabel("Since")).toBeVisible();
      await accessible();
      await page.setViewportSize({ width: 320, height: 800 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      expect(await top("Kind")).toBeGreaterThan(await top("Name"));
      for (const link of await sections.getByRole("link").all()) {
        expect((await link.boundingBox())?.height).toBeGreaterThanOrEqual(24);
      }
      await accessible();
    });
  }

  test.describe("a list without scripts", () => {
    test.use({ javaScriptEnabled: false });

    test("has every action in sight, keeps the ticks and asks in red", async ({ page }) => {
      test.skip(process.env.E2E_SSR === "off", "needs the render service");
      await page.goto("/plugins/fairs/desk");
      await expect(page.getByRole("button", { name: /^More/ })).toHaveCount(0);
      await expect(page.getByRole("button", { name: "Copy: Lamps" })).toBeVisible();
      await page.getByRole("checkbox", { name: "Choose Lamps" }).check();
      await page.waitForTimeout(A_MOMENT);
      await page.getByRole("button", { name: "Up", exact: true }).click();
      await expect(page.getByText("up lamps")).toBeVisible();
      await expect(page.getByRole("checkbox", { name: "Choose Lamps" })).toBeChecked();
      await page.waitForTimeout(A_MOMENT);
      await page.getByRole("button", { name: "Remove: Lamps" }).click();
      await expect(page.getByRole("button", { name: "Remove", exact: true })).toHaveClass(/btn--danger/);
      await page.getByRole("link", { name: "Cancel" }).click();
      await expect(page).toHaveURL(/\/plugins\/fairs\/desk$/);
      await page.getByText("More filters").click();
      await page.getByLabel("Since").fill("2027-01-01");
      await page.getByRole("button", { name: "Show" }).click();
      await expect(page.getByLabel("Since")).toBeVisible();
    });
  });

  test("a page without a plugin loads nothing for one", async ({ page }) => {
    // The scripts are named by their hash alone, so the one that draws plugins' documents
    // (`UiDocumentView.tsx`) is known by the class it alone writes; their sheet is `document.css`.
    const documentScript = /\bui-document\b(?![-_])/;
    const documentSheet = /\/assets\/document-[^/]*\.css$/;
    const loaded = async (path: string) => {
      const answers: Response[] = [];
      const note = (answer: Response) => answers.push(answer);
      page.on("response", note);
      await page.goto(path);
      await page.waitForLoadState("networkidle");
      page.off("response", note);
      const scripts = answers.filter((answer) => answer.request().resourceType() === "script");
      const texts = await Promise.all(scripts.map((script) => script.text()));
      return {
        scripts: scripts.length,
        ofDocuments: scripts.filter((_, index) => documentScript.test(texts[index] ?? "")).map((script) => script.url()),
        sheets: answers.map((answer) => answer.url()).filter((url) => documentSheet.test(url)),
      };
    };
    const without = await loaded("/");
    expect(without.scripts).toBeGreaterThan(1);
    expect(without).toMatchObject({ ofDocuments: [], sheets: [] });
    // The same look at a page with one finds both, so finding none above means something.
    const withOne = await loaded("/events");
    expect(withOne.ofDocuments).toHaveLength(1);
    expect(withOne.sheets).toHaveLength(1);
  });
});
