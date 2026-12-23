import { deflateSync } from "node:zlib";
import type { Page } from "@playwright/test";
import { confirm, ensureLanguages, expect, login, submit, test, unique } from "./support";

const PASSWORD = "e2e-password-0123456789";

interface Settings {
  pages: string;
  bylines: boolean;
  /** The audience of each card field, by its label. */
  fields: Record<string, string>;
}

/** The card settings as the site has them now. */
async function readSettings(page: Page): Promise<Settings> {
  await page.goto("/admin/people/cards");
  const audiences = page.getByRole("group", { name: "Who sees each field" }).getByRole("combobox");
  await expect(audiences.first()).toBeVisible();
  const fields: Record<string, string> = {};
  for (const select of await audiences.all()) {
    const label = await page.locator(`label[for="${(await select.getAttribute("id")) ?? ""}"]`).textContent();
    fields[(label ?? "").trim()] = await select.inputValue();
  }
  return {
    pages: await page.getByLabel("Public card pages").inputValue(),
    bylines: await page.getByLabel("Name authors on public pages").isChecked(),
    fields,
  };
}

async function writeSettings(page: Page, settings: Settings): Promise<void> {
  await page.goto("/admin/people/cards");
  await page.getByLabel("Public card pages").selectOption(settings.pages);
  await page.getByLabel("Name authors on public pages").setChecked(settings.bylines);
  for (const [label, audience] of Object.entries(settings.fields)) {
    await page.getByRole("group", { name: "Who sees each field" }).getByLabel(label, { exact: true }).selectOption(audience);
  }
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  await expect(page.getByText("Saved the card settings.")).toBeVisible();
}

/** Every card and field private, as on a new site. */
const allPrivate = (settings: Settings): Settings => ({
  pages: "hidden",
  bylines: false,
  fields: Object.fromEntries(Object.keys(settings.fields).map((label) => [label, "own"])),
});

/** Make `username`, an administrator account of this test's own (its card, and its budget of saves), and sign in as it. */
async function useAccount(page: Page, username: string): Promise<void> {
  await login(page);
  await page.goto("/admin/people/new");
  await page.getByLabel("Username").fill(username);
  await page.getByLabel("Email").fill(`${username}@example.com`);
  await page.getByLabel(/^Password/).fill(PASSWORD);
  await page.getByRole("group", { name: "Roles" }).getByLabel("Administrator").check();
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  await expect(page.getByText(`Created ${username}.`)).toBeVisible();
  await page.context().clearCookies();
  await login(page, username, PASSWORD);
}

const save = (page: Page) => submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());

/** A valid 1x1 grey PNG. */
function png(): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const typed = Buffer.concat([Buffer.from(type, "ascii"), data]);
    let crc = 0xffffffff;
    for (const byte of typed) {
      crc ^= byte;
      for (let bit = 0; bit < 8; bit += 1) {
        crc = crc & 1 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
      }
    }
    const ends = Buffer.alloc(8);
    ends.writeUInt32BE(data.length, 0);
    ends.writeUInt32BE((crc ^ 0xffffffff) >>> 0, 4);
    return Buffer.concat([ends.subarray(0, 4), typed, ends.subarray(4)]);
  };
  const header = Buffer.from([0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(Buffer.from([0, Math.floor(Math.random() * 256)]))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/**
 * Each test sets the card settings it needs and uses an account of its own; the settings the site
 * had before are put back after it, whether it passed or not. So the file runs again on the same
 * site, and leaves the specs after it the site they expect.
 */
test.describe("account cards", () => {
  let before: Settings | undefined;
  let account: string | undefined;

  test.beforeEach(async ({ page }) => {
    account = undefined;
    await login(page);
    before = await readSettings(page);
    await writeSettings(page, allPrivate(before));
    await page.context().clearCookies();
  });

  test.afterEach(async ({ page }) => {
    if (before !== undefined) {
      await page.context().clearCookies();
      await login(page);
      await writeSettings(page, before);
    }
    if (account !== undefined) {
      await page.goto(`/admin/people?q=${account}`);
      await confirm(page, `Delete ${account}`, "Delete");
      await expect(page.getByRole("link", { name: account, exact: true })).toHaveCount(0);
    }
  });

  test("an account's card stays private until the site opts in, then shows only its public fields", async ({ page, browser }) => {
    const username = unique("carded");
    account = username;
    await useAccount(page, username);
    const name = `Keeper ${username}`;
    // One's own card: a display name and a portrait, uploaded from the form.
    await page.goto("/admin/account/card");
    await expect(page.getByRole("heading", { name: "Your account card" })).toBeVisible();
    await expect(page.getByText("Cards are private on this site")).toBeVisible();
    await page.getByLabel("Display name").fill(name);
    await page.locator('input[type="file"]').setInputFiles({ name: "me.png", mimeType: "image/png", buffer: png() });
    await expect(page.getByText("Uploaded me.png.")).toBeAttached();
    await page.getByLabel("Alternative text").fill("The keeper");
    await save(page);
    await expect(page.getByText(`Saved the card of ${name}.`)).toBeVisible();
    await expect(page.getByText(/earlier versions of a card are kept/)).toBeVisible();
    const picture = await page.getByRole("img", { name: "The keeper" }).getAttribute("src");
    expect(picture).toMatch(/^\/files\/[0-9a-f-]{36}$/);
    const visitor = await browser.newContext();
    const anonymous = await visitor.newPage();
    const pictureStatus = async () => (await anonymous.request.get(picture ?? "/")).status();
    expect(await pictureStatus()).toBe(404);

    // The site makes cards of accounts that choose public, with bylines and public portraits.
    await writeSettings(page, { pages: "chosen", bylines: true, fields: { Portrait: "public" } });

    // The account turns its card on: the form says the settings changed since its last save
    // and what showing the card makes public; saving agrees to those terms.
    await page.goto("/admin/account/card");
    await expect(page.getByText("The card settings changed")).toBeVisible();
    await expect(page.getByText("If this card is shown publicly, everyone may see its display name and: Portrait.")).toBeVisible();
    await page.getByLabel("Show this card publicly").check();
    await save(page);
    const publicLink = page.getByRole("link", { name: "Public page" });
    await expect(publicLink).toBeVisible();
    const href = await publicLink.getAttribute("href");
    expect(href).toMatch(/^\/cards\/[0-9a-f-]{36}$/);

    // A visitor sees the card's page and its picture; an unknown card answers like any unknown
    // address.
    const shown = await anonymous.goto(href ?? "/");
    expect(shown?.headers()["x-robots-tag"]).toBe("noindex, nofollow");
    await expect(anonymous.getByRole("heading", { name })).toBeVisible();
    const portrait = anonymous.getByRole("img", { name: "The keeper" });
    await expect(portrait).toBeVisible();
    expect(await portrait.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0);
    expect(await pictureStatus()).toBe(200);
    // Nobody is told the name the picture was uploaded under.
    const named = (await anonymous.request.get(picture ?? "/")).headers()["content-disposition"];
    expect(named).toContain('filename="file.png"');
    const missing = await anonymous.goto("/cards/0190a000-0000-7000-8000-000000000000");
    expect(missing?.status()).toBe(404);

    // The people list leads whoever reads it to the card.
    await page.goto(`/admin/people?q=${username}`);
    await expect(page.getByRole("link", { name: `View the account card of ${username}` })).toHaveAttribute("href", href ?? "");

    // Turned off again: gone for visitors, the picture with it.
    await page.goto("/admin/account/card");
    await page.getByLabel("Show this card publicly").uncheck();
    await save(page);
    const gone = await anonymous.goto(href ?? "/");
    expect(gone?.status()).toBe(404);
    expect(await pictureStatus()).toBe(404);
    await visitor.close();
  });

  test("an account translates its own card's display name, and removes the translation", async ({ page }) => {
    const username = unique("carded");
    account = username;
    await useAccount(page, username);
    const name = `Keeper ${username}`;
    await ensureLanguages(page, [["fr", "Français", "ltr"]]);
    await page.goto("/admin/account/card");
    await page.getByLabel("Display name").fill(name);
    await save(page);
    const switcher = page.getByRole("navigation", { name: "Languages of this card" });
    // The site may have other languages, in which the card is not translated either.
    const french = switcher.getByRole("listitem").filter({ has: page.getByText("Français") });
    await expect(french.getByText("(not translated)")).toBeVisible();
    await switcher.getByRole("link", { name: "Français" }).click();
    await expect(page.getByText("Translating into Français")).toBeVisible();
    await expect(page.locator("form.form")).toHaveAttribute("lang", "fr");
    await expect(page.getByLabel("Show this card publicly")).toHaveCount(0);
    await page.getByLabel("Display name").fill(`Gardien ${username}`);
    await save(page);
    await expect(page.getByText(`Saved the card of Gardien ${username}.`)).toBeVisible();
    await expect(french).toBeVisible();
    await expect(french.getByText("(not translated)")).toHaveCount(0);
    await submit(page, () => page.getByRole("button", { name: "Remove the Français translation" }).click());
    await expect(page.getByText("Removed the translation of the card.")).toBeVisible();
    await expect(page.getByLabel("Display name")).toHaveValue(name);
  });
});
