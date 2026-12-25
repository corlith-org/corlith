import type { Browser, BrowserContext, Page } from "@playwright/test";
import { FORMATTED, NARROW, VIEWS_IN_FRENCH, component, expectAccessible } from "./accessible";
import { PAGES, type Arranged, type Opened } from "./accessible-pages";
import { arrange, draft } from "./accessible-site";
import { expect, login, submit, test, unique, watchCsp } from "./support";

/**
 * Every page in every view and in both languages, the states of pages that no address opens, and
 * the ways through them with the keyboard alone (docs/guide/quality.md). The pages are those of
 * `accessible-pages.ts`; other specs check the few that only they reach.
 */
test.describe.configure({ mode: "default" });

const FRENCH_PASSWORD = "e2e-password-0123456789";
let site: Arranged;
let english: BrowserContext;
let french: BrowserContext;
let visitor: BrowserContext;

async function signedIn(browser: Browser, ...account: [string, string] | []): Promise<BrowserContext> {
  const context = await browser.newContext();
  const page = await context.newPage();
  await login(page, ...account);
  await page.close();
  return context;
}

test.beforeAll(async ({ browser }) => {
  test.setTimeout(180_000);
  english = await signedIn(browser);
  const page = await english.newPage();
  site = await arrange(page);
  const name = unique("lecteur").toLowerCase();
  await page.goto("/admin/people/new");
  await page.getByLabel("Username").fill(name);
  await page.getByLabel("Email").fill(`${name}@example.com`);
  await page.getByRole("checkbox", { name: "Administrator", exact: true }).check();
  await page.getByLabel("Password", { exact: false }).fill(FRENCH_PASSWORD);
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  await page.close();
  french = await signedIn(browser, name, FRENCH_PASSWORD);
  const theirs = await french.newPage();
  await theirs.goto("/admin");
  await theirs.getByRole("combobox", { name: "Admin language" }).selectOption("fr");
  await expect(theirs.locator("html")).toHaveAttribute("lang", "fr");
  await draft(theirs, site.item);
  await theirs.close();
  visitor = await browser.newContext();
});

test.afterAll(async () => {
  for (const context of [english, french, visitor] as (BrowserContext | undefined)[]) {
    await context?.close();
  }
});

/** Open `address` in a tab of `context`, hand it over drawn, and hold it to the content security policy. */
async function opened(context: BrowserContext, address: string, look: (page: Page) => Promise<void>): Promise<void> {
  const page = await context.newPage();
  const refused = await watchCsp(page);
  await page.goto(address);
  await expect(page.getByRole("heading", { level: 1 }).first()).toBeVisible();
  await look(page);
  expect(refused, "Content Security Policy violations").toEqual([]);
  await page.close();
}

test.describe("every page is accessible", () => {
  for (const [name, check] of Object.entries(PAGES).filter((entry): entry is [string, Opened] => "at" in entry[1])) {
    test(name, async () => {
      test.setTimeout(120_000);
      for (const at of check.at) {
        const address = typeof at === "string" ? at : at(site);
        await opened(check.as === "visitor" ? visitor : english, address, async (page) => {
          expect(await component(page), address).toBe(name);
          await expectAccessible(page, address, { exclude: FORMATTED });
        });
        const there = check.as === "visitor" ? `/fr${address}` : address;
        await opened(check.as === "visitor" ? visitor : french, there, async (page) => {
          expect(await component(page), there).toBe(name);
          await expect(page.locator("html")).toHaveAttribute("lang", "fr");
          await expectAccessible(page, `${there} (French)`, { views: VIEWS_IN_FRENCH, exclude: FORMATTED });
        });
      }
    });
  }
});

test.describe("states of a page", () => {
  test("a question before something is deleted", async () => {
    await opened(english, `/admin/content/content?subtype=${site.type}`, async (page) => {
      const ask = page.getByRole("button", { name: /^Delete / }).first();
      await ask.click();
      const dialog = page.getByRole("dialog");
      await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
      await expectAccessible(page, "the question before a deletion");
      // Nothing behind it can be reached, and Escape goes back to what asked.
      for (let step = 0; step < 4; step += 1) {
        await page.keyboard.press("Tab");
        expect(await page.evaluate(() => document.activeElement === document.body || document.activeElement?.closest("dialog") !== null)).toBe(true);
      }
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      await expect(ask).toBeFocused();
    });
  });

  test("the question who it is", async ({ browser }) => {
    const context = await browser.newContext();
    const page = await context.newPage();
    await login(page, undefined, undefined, { stepUp: false });
    await page.goto("/admin/people/roles/new");
    await page.getByLabel("Label").fill(unique("Asked"));
    await page.getByRole("button", { name: "Save role" }).click();
    await expect(page.getByRole("dialog").getByLabel(/password/i).first()).toBeFocused();
    await expectAccessible(page, "the question who it is");
    await context.close();
  });

  test("a form with errors", async () => {
    for (const [context, views] of [[english, undefined], [french, VIEWS_IN_FRENCH]] as const) {
      await opened(context, `/admin/content/content/new/${site.type}`, async (page) => {
        await page.locator("#main form.form").evaluate((form) => {
          form.setAttribute("novalidate", "");
        });
        await page.locator('#main form.form button[type="submit"]').first().click();
        const wrong = page.locator('#main [aria-invalid="true"]').first();
        await expect(wrong).toBeVisible();
        // What is wrong is said with the field, not only beside it.
        const described = await wrong.getAttribute("aria-describedby");
        await expect(page.locator((described ?? "").split(" ").map((id) => `[id="${id}"]`).join(", ")).filter({ hasText: /\S/ }).first()).toBeVisible();
        await expectAccessible(page, "a form with errors", views === undefined ? {} : { views });
      });
    }
  });

  test("the menu of a telephone", async () => {
    for (const context of [english, french]) {
      await opened(context, "/admin", async (page) => {
        await page.setViewportSize(NARROW);
        await page.locator(".topbar__menu-toggle").click();
        await expect(page.locator("#admin-nav")).toBeVisible();
        await expectAccessible(page, "the menu of a telephone", { views: VIEWS_IN_FRENCH.filter(({ size }) => size === NARROW) });
      });
    }
  });
});

test.describe("with the keyboard alone", () => {
  const focused = (page: Page) => page.locator(":focus");

  test("past the menu, along it, and to the page it leads to", async () => {
    await opened(english, "/admin", async (page) => {
      await page.keyboard.press("Tab");
      await expect(focused(page)).toHaveText("Skip to main content");
      await expect(focused(page)).toBeInViewport();
      await page.keyboard.press("Enter");
      await expect(page.locator("#main")).toBeFocused();

      const structure = page.locator("#admin-nav").getByRole("link", { name: "Structure", exact: true });
      await structure.focus();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("heading", { level: 1, name: "Structure" })).toBeVisible();
      // The page is read out from its start, and Tab goes on in it, not in the menu.
      await expect(page.locator("#main")).toBeFocused();
      await expect(page.locator("#main")).toHaveAccessibleName("Structure");
      await page.keyboard.press("Tab");
      await expect(page.locator("#main :focus")).toHaveCount(1);
    });
  });

  test("the menu of a telephone opens, leads on and closes", async () => {
    await opened(english, "/admin", async (page) => {
      await page.setViewportSize(NARROW);
      const toggle = page.getByRole("button", { name: "Menu", exact: true });
      await toggle.focus();
      await page.keyboard.press("Enter");
      await expect(toggle).toHaveAttribute("aria-expanded", "true");
      await page.locator("#admin-nav").getByRole("link", { name: "People", exact: true }).focus();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("heading", { level: 1, name: "People" })).toBeInViewport();
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await expect(page.locator("#admin-nav")).toBeHidden();
      await expect(page.locator("#main")).toBeFocused();
    });
  });

  test("a visitor from page to page", async () => {
    await opened(visitor, `/listing/${site.listing}`, async (page) => {
      const link = page.locator("#main").getByRole("link", { name: /^The harbour|^Boats/ }).first();
      const title = (await link.textContent()) ?? "";
      await link.focus();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
      await expect(page.locator("#main")).toBeFocused();
    });
  });

  test("everything that takes the focus shows it", async () => {
    for (const [context, address] of [[english, `/admin/content/content/${site.item}/edit`], [visitor, "/search"]] as const) {
      await opened(context, address, async (page) => {
        for (let step = 0; step < 60; step += 1) {
          await page.keyboard.press("Tab");
          const hidden = await page.evaluate(() => {
            const on = document.activeElement;
            if (on === null || on === document.body) {
              return null;
            }
            const style = getComputedStyle(on);
            const seen = (style.outlineStyle !== "none" && parseFloat(style.outlineWidth) >= 2) || on.closest(":focus-within")?.matches("[data-focus-shown]");
            return seen ? null : on.outerHTML.slice(0, 200);
          });
          expect(hidden, `${address}, after ${String(step + 1)} tabs`).toBeNull();
        }
      });
    }
  });
});
