import type { BrowserContext, Page } from "@playwright/test";
import { recording, test, type Recording } from "./line";
import { ADMIN_PASSWORD, ADMIN_USER, expect, login, logout, openDrawn, submit, unique } from "./support";

/**
 * What Back shows after a sign-out, of the pages the browser itself keeps (fifty-eighth review
 * AY1): the documents of its HTTP cache, which `auth.spec.ts`'s tests of the client library's own
 * history do not reach, and those of its back/forward cache, scripts and state included. Ordinary
 * browsers have that on. Playwright turns it off by default, and its headless shell has none: these
 * tests run in Chromium itself, which `playwright install chromium` brings too.
 */
test.use({ channel: "chromium", launchOptions: { ignoreDefaultArgs: ["--disable-back-forward-cache"] } });

const PEOPLE = "/admin/people";

/** What a browser does with a page of an account that is left (`history-key.ts`). */
interface Browser {
  name: string;
  /** It is kept whole, scripts and state included, `no-store` or not. */
  keepsWhole: boolean;
  /** A page kept whole is thrown out when a message for it comes, as in Chromium. */
  throwsOut: boolean;
}

const BROWSERS: readonly Browser[] = [
  { name: "a page the browser may not store", keepsWhole: false, throwsOut: true },
  { name: "a page the browser kept whole", keepsWhole: true, throwsOut: true },
  { name: "a page the browser kept whole and does not throw out", keepsWhole: true, throwsOut: false },
];

/** A tab that counts, for each document shown, the frames in which something of an account was visible. */
async function watched(context: BrowserContext, { throwsOut }: Pick<Browser, "throwsOut"> = { throwsOut: true }): Promise<Page> {
  const page = await context.newPage();
  if (!throwsOut) {
    // Without a channel no message reaches a page that is kept: the mark alone tells it.
    await page.addInitScript(() => {
      Reflect.deleteProperty(window, "BroadcastChannel");
    });
  }
  await page.addInitScript(() => {
    const state = window as unknown as { drawn: number; restored: boolean };
    state.drawn = 0;
    state.restored = false;
    window.addEventListener("pageshow", (event) => {
      state.restored = event.persisted;
      state.drawn = 0;
      try {
        // Where the documents that follow do not wipe it out: one that came back whole is soon gone.
        const before = JSON.parse(sessionStorage.getItem("test.shown") ?? "[]") as unknown[];
        sessionStorage.setItem("test.shown", JSON.stringify([...before, { path: location.pathname, whole: event.persisted }]));
      } catch {
        // The tests where storage is refused do not ask.
      }
    });
    // Looked at just before each frame is drawn. Both shells have the button only for an account.
    const look = () => {
      for (const button of document.querySelectorAll("header button")) {
        const seen = button.checkVisibility({ visibilityProperty: true, opacityProperty: true });
        if (button.textContent === "Log out" && seen) {
          state.drawn += 1;
        }
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  return page;
}

interface Shown {
  /** Frames in which something of an account was visible. */
  drawn: number;
  /** The document came whole out of the back/forward cache. */
  restored: boolean;
  /** The notice in the place of a page held back. */
  notice: boolean;
  text: string;
}

/**
 * What is on the screen; `null` when that cannot be told. Asked of the document itself:
 * Playwright's locators wait for the load that a page kept whole, and the browser's own error page,
 * never report.
 */
async function shown(page: Page): Promise<Shown | null> {
  const look = page.evaluate(() => ({
    drawn: (window as unknown as { drawn: number }).drawn,
    restored: (window as unknown as { restored: boolean }).restored,
    notice: document.querySelector("dialog.held-page")?.checkVisibility({ visibilityProperty: true }) ?? false,
    text: document.body.innerText,
  }));
  // Between two documents there is nobody to ask.
  return look.catch(() => null);
}

/** How often the document at `path` came whole out of the back/forward cache in this tab. */
async function cameBackWhole(page: Page, path: string): Promise<number> {
  const shown = await page.evaluate(() => JSON.parse(sessionStorage.getItem("test.shown") ?? "[]") as { path: string; whole: boolean }[]);
  // Otherwise nothing is recorded, and nothing would be noticed.
  expect(shown.length).toBeGreaterThan(1);
  return shown.filter((document) => document.path === path && document.whole).length;
}

/** The page that was kept whole is there, and nothing of it is seen but the notice. */
async function expectHeldBack(page: Page): Promise<void> {
  await expect.poll(() => shown(page)).toMatchObject({ drawn: 0, restored: true, notice: true });
}

/** The People page with something typed and, in the same tab, the site: another document. */
async function siteAfterPeople(page: Page, frames?: Recording): Promise<void> {
  await page.goto(PEOPLE);
  await page.getByLabel("Username or email").fill("typed, not sent");
  await frames?.presented();
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();
}

/** Back without waiting for a load, which a page that was kept whole has not. */
async function back(page: Page): Promise<void> {
  await page.evaluate(() => {
    window.history.back();
  });
}

/** What is in the field of the People page. */
const typed = (page: Page) => page.evaluate(() => document.querySelector<HTMLInputElement>("main input")?.value);

/** The frames that the picture of a page kept whole may last: it is there for some 20 ms. */
const LAST_PICTURE = 3;

/**
 * No frame that was presented since showed the page that was left. A browser that keeps it and
 * does not throw it out may show it as it was last drawn until it draws it anew, hidden: this is
 * the limit ARCHITECTURE names, and after that nothing of it comes.
 */
async function expectNeverPresented(frames: Recording, { throwsOut }: Browser): Promise<void> {
  // The recording is a little behind the page.
  await expect.poll(async () => (await frames.marked()).at(-1)).toBe(false);
  const marked = await frames.marked();
  const inOrder = marked.map((seen) => (seen ? "page" : "-")).join(" ");
  expect(inOrder).toMatch(throwsOut ? /^-( -)*$/ : new RegExp(`^(- )*(page ){0,${String(LAST_PICTURE)}}-( -)*$`));
}

for (const browser of BROWSERS) {
  const kept = browser.keepsWhole && !browser.throwsOut;
  test.describe(browser.name, () => {
    test.use({ keepsWhole: browser.keepsWhole });

    for (const where of ["the same tab", "another tab"]) {
      test(`Back draws nothing of it over a slow line after a sign-out in ${where}`, async ({ page, context, line }) => {
        await login(page);
        const tab = await watched(context, browser);
        const frames = await recording(tab, PEOPLE);
        await siteAfterPeople(tab, frames);
        await logout(where === "the same tab" ? tab : page);
        line.state = "slow";
        frames.restart();
        await back(tab);
        if (kept) {
          await expectHeldBack(tab);
        }
        await expect(tab.getByLabel("Password", { exact: true })).toBeVisible({ timeout: 30_000 });
        await expect.poll(() => shown(tab)).toMatchObject({ drawn: 0, notice: false, restored: false });
        await expect(tab.getByRole("button", { name: "Log out" })).toHaveCount(0);
        expect(await cameBackWhole(tab, PEOPLE)).toBe(kept ? 1 : 0);
        await expectNeverPresented(frames, browser);
      });

      test(`Back without a connection shows neither it nor nothing after a sign-out in ${where}`, async ({
        page,
        context,
        line,
      }) => {
        await login(page);
        const tab = await watched(context, browser);
        const frames = await recording(tab, PEOPLE);
        await siteAfterPeople(tab, frames);
        await logout(where === "the same tab" ? tab : page);
        line.state = "down";
        frames.restart();
        await back(tab);
        if (kept) {
          await expectHeldBack(tab);
          // There again, the server is asked when the person says so.
          line.state = "fast";
          await tab.evaluate(() => {
            document.querySelector<HTMLElement>("dialog.held-page button")?.click();
          });
          await expect(tab.getByLabel("Password", { exact: true })).toBeVisible();
          await expect.poll(() => shown(tab)).toMatchObject({ drawn: 0, notice: false });
        } else {
          // The browser's own page says that there is no connection.
          await expect.poll(async () => (await shown(tab))?.text).toContain("ERR_");
        }
        await expectNeverPresented(frames, browser);
      });
    }

    test("Back shows no picture of a page that was on the screen during the sign-out and left after it", async ({ page, context, line }) => {
      await login(page);
      const tab = await watched(context, browser);
      const frames = await recording(tab, PEOPLE);
      await tab.goto(PEOPLE);
      await expect(tab.getByLabel("Username or email")).toBeVisible();
      await frames.presented();
      await logout(page);
      await tab.goto("/");
      await expect(tab.getByRole("link", { name: "Log in" })).toBeVisible();
      line.state = "slow";
      frames.restart();
      await back(tab);
      if (kept) {
        await expectHeldBack(tab);
      }
      await expect(tab.getByLabel("Password", { exact: true })).toBeVisible({ timeout: 30_000 });
      await expect.poll(() => shown(tab)).toMatchObject({ drawn: 0, notice: false, restored: false });
      expect(await cameBackWhole(tab, PEOPLE)).toBe(kept ? 1 : 0);
      await expectNeverPresented(frames, browser);
    });

    test("Forward shows no picture of a page left after the sign-out for one kept whole (sixty-third review BD1)", async ({
      page,
      context,
      line,
    }) => {
      const tab = await watched(context, browser);
      const frames = await recording(tab, PEOPLE);
      // A visitor's page, which the browser may keep.
      await openDrawn(tab, "/");
      await login(page);
      await tab.goto(PEOPLE);
      await expect(tab.getByLabel("Username or email")).toBeVisible();
      await frames.presented();
      await logout(page);
      await back(tab);
      // Out of the back/forward cache where the browser keeps pages whole.
      await expect.poll(() => shown(tab)).toMatchObject({ restored: browser.keepsWhole });
      await expect(tab.getByRole("link", { name: "Log in" })).toBeVisible();
      // Whoever goes on at once is quicker than the message: that is the limit.
      await tab.waitForTimeout(500);
      line.state = "slow";
      frames.restart();
      await tab.evaluate(() => {
        window.history.forward();
      });
      await expect(tab.getByLabel("Password", { exact: true })).toBeVisible({ timeout: 30_000 });
      await expect.poll(() => shown(tab)).toMatchObject({ drawn: 0, notice: false, restored: false });
      expect(await cameBackWhole(tab, PEOPLE)).toBe(kept ? 1 : 0);
      await expectNeverPresented(frames, browser);
    });

    test("what one account typed is not shown to the next one (sixtieth review BA2)", async ({ page, context }) => {
      const next = unique("next");
      const password = `${ADMIN_PASSWORD}-next`;
      await login(page);
      await openDrawn(page, "/admin/people/new");
      await page.getByLabel("Username").fill(next);
      await page.getByLabel("Email").fill(`${next}@example.com`);
      await page.getByRole("checkbox", { name: "Administrator" }).check();
      await page.getByLabel("Password", { exact: false }).fill(password);
      await submit(page, () => page.getByRole("button", { name: "Save" }).click());
      const tab = await watched(context, browser);
      const frames = await recording(tab, PEOPLE, next);
      await siteAfterPeople(tab, frames);
      await logout(page);
      await login(page, next, password);
      frames.restart();
      await back(tab);
      await expect(tab.getByRole("banner")).toContainText(`Signed in as ${next}`);
      await expect.poll(() => shown(tab)).toMatchObject({ restored: false, notice: false });
      expect(await typed(tab)).toBe("");
      expect(await cameBackWhole(tab, PEOPLE)).toBe(kept ? 1 : 0);
      await expectNeverPresented(frames, browser);
    });

    test("a page of the site is loaded anew for the visitor after a sign-out", async ({ page, context }) => {
      await login(page);
      const tab = await watched(context, browser);
      const frames = await recording(tab, "/");
      await openDrawn(tab, "/");
      await expect(tab.getByRole("button", { name: "Log out" })).toBeVisible();
      await frames.presented();
      await tab.goto(PEOPLE);
      await logout(page);
      frames.restart();
      await back(tab);
      await expect(tab.getByRole("link", { name: "Log in" })).toBeVisible();
      await expect.poll(() => shown(tab)).toMatchObject({ restored: false, notice: false, drawn: 0 });
      expect(await cameBackWhole(tab, "/")).toBe(kept ? 1 : 0);
      await expectNeverPresented(frames, browser);
    });
  });
}

test.describe("while the account is signed in", () => {
  test.use({ keepsWhole: true });

  for (const { name, throwsOut } of BROWSERS.filter(({ keepsWhole }) => keepsWhole)) {
    test(`${name} is there at once, with what was typed`, async ({ page, context, line }) => {
      await login(page);
      const tab = await watched(context, { throwsOut });
      const frames = await recording(tab, PEOPLE);
      await siteAfterPeople(tab, frames);
      // Nothing is asked of the server.
      line.state = "down";
      frames.restart();
      await back(tab);
      await expect.poll(() => shown(tab)).toMatchObject({ restored: true, notice: false });
      expect(await typed(tab)).toBe("typed, not sent");
      await expect.poll(async () => (await shown(tab))?.drawn).toBeGreaterThan(0);
      // So the record and the recording do see a page that comes back.
      expect(await cameBackWhole(tab, PEOPLE)).toBe(1);
      await expect.poll(async () => (await frames.marked()).includes(true)).toBe(true);
    });
  }

  test("a page held back is asked for once more, not the sign-in page, when somebody signs in meanwhile (sixty-third review BD4)", async ({
    page,
    context,
    line,
  }) => {
    await login(page);
    const tab = await watched(context, { throwsOut: false });
    await siteAfterPeople(tab);
    await logout(page);
    // Starts the session that the form is sent with.
    await page.goto("/login");
    const token = (await context.cookies()).find(({ name }) => name === "XSRF-TOKEN");
    line.asked.length = 0;
    line.state = "slow";
    await back(tab);
    // The answer that sends the tab to the sign-in page is under way while somebody signs in.
    await expect.poll(() => line.asked, { timeout: 10_000, intervals: [50] }).toContain("GET /login");
    line.state = "fast";
    // Not from the form: the browser's cache lets it wait for the other request to that address.
    const signedIn = await page.request.post("/login", {
      data: { identifier: ADMIN_USER, password: ADMIN_PASSWORD },
      headers: { "X-XSRF-TOKEN": decodeURIComponent(token?.value ?? "") },
      maxRedirects: 0,
    });
    expect(signedIn.status()).toBe(302);
    // The first page of the new session has the order that tells the other tabs.
    await openDrawn(page, "/admin");
    await expect(tab.getByRole("button", { name: "Log out" })).toBeVisible({ timeout: 15_000 });
    await expect.poll(() => shown(tab)).toMatchObject({ notice: false });
    expect(new URL(tab.url()).pathname).toBe(PEOPLE);
    // It is the same account's, and that answer did not take its place.
    expect(await typed(tab)).toBe("typed, not sent");
  });

  test("a request under way in another tab does not end a sign-in (sixty-third review BD3)", async ({ page, context, line }) => {
    await login(page);
    const tab = await watched(context, { throwsOut: false });
    await openDrawn(tab, "/");
    await expect(tab.getByRole("button", { name: "Log out" })).toBeVisible();
    await tab.goto(PEOPLE);
    await logout(page);
    await page.goto("/login");
    const token = (await context.cookies()).find(({ name }) => name === "XSRF-TOKEN");
    line.asked.length = 0;
    // The order is what matters, so each answer waits for what is to come before it.
    const [first, signedIn, second] = [line.hold("GET /"), line.hold("POST /login"), line.hold("GET /")];
    await back(tab);
    await first.given;
    // Not from the form: a click in a tab behind another one can wait for a second.
    const signingIn = page.request.post("/login", {
      data: { identifier: ADMIN_USER, password: ADMIN_PASSWORD },
      headers: { "X-XSRF-TOKEN": decodeURIComponent(token?.value ?? "") },
      maxRedirects: 0,
    });
    // The tab's next request leaves after the server has signed the person in, and before the
    // browser knows.
    await signedIn.given;
    first.letGo();
    await second.given;
    expect(line.asked).toEqual(["GET /", "POST /login", "GET /"]);
    // Its answer comes last.
    signedIn.letGo();
    expect((await signingIn).status()).toBe(302);
    second.letGo();
    await expect(tab.getByRole("link", { name: "Log in" })).toBeVisible({ timeout: 15_000 });
    // Still signed in: the page asked for, not the sign-in page.
    await openDrawn(page, PEOPLE);
    await expect(page).toHaveURL(new RegExp(`${PEOPLE}$`));
    await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();
  });

  test("the same account signed in again finds what it typed, where the page was kept", async ({ page, context }) => {
    await login(page);
    const tab = await watched(context, { throwsOut: false });
    await siteAfterPeople(tab);
    await logout(page);
    await login(page);
    await back(tab);
    await expect.poll(() => shown(tab)).toMatchObject({ restored: true, notice: false });
    await expect(tab.getByRole("button", { name: "Log out" })).toBeVisible();
    expect(await typed(tab)).toBe("typed, not sent");
  });
});

test.describe("where the browser refuses storage (sixtieth review BA4)", () => {
  test.use({ keepsWhole: true });

  for (const signedOut of [false, true]) {
    test(`a page kept whole is loaded again, once, ${signedOut ? "after a sign-out" : "while signed in"}`, async ({
      page,
      context,
      line,
    }) => {
      await login(page);
      const tab = await watched(context, { throwsOut: false });
      await tab.addInitScript(() => {
        for (const name of ["localStorage", "sessionStorage"]) {
          Object.defineProperty(window, name, {
            get: () => {
              throw new DOMException("The operation is insecure.", "SecurityError");
            },
          });
        }
      });
      await siteAfterPeople(tab);
      if (signedOut) {
        await logout(page);
      }
      line.asked.length = 0;
      await back(tab);
      await expect(signedOut ? tab.getByLabel("Password", { exact: true }) : tab.getByLabel("Username or email")).toBeVisible();
      await expect.poll(() => shown(tab)).toMatchObject({ restored: false, notice: false });
      // Time for a loop to show itself.
      await tab.waitForTimeout(1_000);
      expect(line.asked.filter((asked) => asked === `GET ${PEOPLE}`)).toHaveLength(1);
    });
  }
});
