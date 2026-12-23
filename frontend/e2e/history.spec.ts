import { createServer, request } from "node:http";
import type { AddressInfo } from "node:net";
import type { BrowserContext, Page } from "@playwright/test";
import { expect, login, logout, test as base } from "./support";

/**
 * What Back shows after a sign-out, of the pages the browser itself keeps (fifty-eighth review
 * AY1): the documents of its HTTP cache, which `auth.spec.ts`'s tests of the client library's own
 * history do not reach, and those of its back/forward cache, scripts and state included. Ordinary
 * browsers have that on. Playwright turns it off by default, and its headless shell has none: these
 * tests run in Chromium itself, which `playwright install chromium` brings too.
 */
base.use({ channel: "chromium", launchOptions: { ignoreDefaultArgs: ["--disable-back-forward-cache"] } });

const PEOPLE = "/admin/people";
/** How late each answer comes on the slow line: much longer than a page takes to be drawn. */
const LATE_MS = 2_000;

/**
 * What lies between the browser and the server. A real one: answers that Playwright's `route` gives
 * turn the HTTP cache off, and Chromium still judges a page by the headers the server sent.
 */
interface Line {
  state: "fast" | "slow" | "down";
  /**
   * The browser may keep pages whole, as one does that sees nothing against it in `no-store`.
   * Chromium does unless a cookie changed since, which the session's does when it is renewed.
   */
  keepsWhole: boolean;
}

interface Fixtures {
  keepsWhole: boolean;
  line: Line;
}

const test = base.extend<Fixtures>({
  keepsWhole: [false, { option: true }],
  line: async ({ keepsWhole }, provide) => {
    await provide({ state: "fast", keepsWhole });
  },
  baseURL: async ({ baseURL, line }, provide) => {
    const target = new URL(baseURL ?? "http://127.0.0.1:8080");
    let own = "";
    const proxy = createServer((incoming, outgoing) => {
      if (line.state === "down") {
        incoming.socket.destroy();
        return;
      }
      const headers = { ...incoming.headers, host: target.host };
      for (const name of ["origin", "referer"] as const) {
        const from = headers[name];
        if (from !== undefined) {
          headers[name] = from.replace(own, target.origin);
        }
      }
      const { url: path, method } = incoming;
      const passedOn = request(target, { path, method, headers }, (answer) => {
        const back = { ...answer.headers };
        for (const name of ["location", "x-inertia-location"]) {
          const to = back[name];
          if (typeof to === "string") {
            back[name] = to.replace(target.origin, own);
          }
        }
        if (line.keepsWhole && back["cache-control"]?.includes("no-store")) {
          back["cache-control"] = "private, no-cache";
        }
        setTimeout(
          () => {
            outgoing.writeHead(answer.statusCode ?? 502, back);
            answer.pipe(outgoing);
          },
          line.state === "slow" ? LATE_MS : 0,
        );
      });
      passedOn.on("error", () => outgoing.destroy());
      incoming.pipe(passedOn);
    });
    await new Promise<void>((resolve) => {
      proxy.listen(0, target.hostname, resolve);
    });
    own = `${target.protocol}//${target.hostname}:${String((proxy.address() as AddressInfo).port)}`;
    await provide(own);
    proxy.closeAllConnections();
    proxy.close();
  },
});

/** A tab that counts, for each document shown, the frames in which something of an account was visible. */
async function watched(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  await page.addInitScript(() => {
    const state = window as unknown as { drawn: number; restored: boolean };
    state.drawn = 0;
    state.restored = false;
    window.addEventListener("pageshow", (event) => {
      state.restored = event.persisted;
      state.drawn = 0;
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

/** The page that was kept whole is there, and nothing of it is seen but the notice. */
async function expectHeldBack(page: Page): Promise<void> {
  await expect.poll(() => shown(page)).toMatchObject({ drawn: 0, restored: true, notice: true });
}

/** The People page with something typed and, in the same tab, the site: another document. */
async function siteAfterPeople(page: Page): Promise<void> {
  await page.goto(PEOPLE);
  await page.getByLabel("Username or email").fill("typed, not sent");
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();
}

/** Back without waiting for a load, which a page that was kept whole has not. */
async function back(page: Page): Promise<void> {
  await page.evaluate(() => {
    window.history.back();
  });
}

for (const whole of [false, true]) {
  test.describe(whole ? "a page the browser kept whole" : "a page the browser may not store", () => {
    test.use({ keepsWhole: whole });

    for (const where of ["the same tab", "another tab"]) {
      test(`Back draws nothing of it over a slow line after a sign-out in ${where}`, async ({ page, context, line }) => {
        await login(page);
        const tab = await watched(context);
        await siteAfterPeople(tab);
        await logout(where === "the same tab" ? tab : page);
        line.state = "slow";
        await back(tab);
        if (whole) {
          await expectHeldBack(tab);
        }
        await expect(tab.getByLabel("Password", { exact: true })).toBeVisible({ timeout: 30_000 });
        expect(await shown(tab)).toMatchObject({ drawn: 0 });
        await expect(tab.getByRole("button", { name: "Log out" })).toHaveCount(0);
      });

      test(`Back without a connection shows neither it nor nothing after a sign-out in ${where}`, async ({
        page,
        context,
        line,
      }) => {
        await login(page);
        const tab = await watched(context);
        await siteAfterPeople(tab);
        await logout(where === "the same tab" ? tab : page);
        line.state = "down";
        await back(tab);
        if (whole) {
          await expectHeldBack(tab);
          // There again, the server is asked when the person says so.
          line.state = "fast";
          await tab.evaluate(() => {
            document.querySelector<HTMLElement>("dialog.held-page button")?.click();
          });
          await expect(tab.getByLabel("Password", { exact: true })).toBeVisible();
          expect(await shown(tab)).toMatchObject({ drawn: 0, notice: false });
        } else {
          // The browser's own page says that there is no connection.
          await expect.poll(async () => (await shown(tab))?.text).toContain("ERR_");
        }
      });
    }
  });
}

test.describe("while the account is signed in", () => {
  test.use({ keepsWhole: true });

  test("a page kept whole is there at once, with what was typed", async ({ page, context, line }) => {
    await login(page);
    const tab = await watched(context);
    await siteAfterPeople(tab);
    // Nothing is asked of the server.
    line.state = "down";
    await back(tab);
    await expect.poll(() => shown(tab)).toMatchObject({ restored: true, notice: false });
    expect(await tab.evaluate(() => document.querySelector<HTMLInputElement>("main input")?.value)).toBe("typed, not sent");
    await expect.poll(async () => (await shown(tab))?.drawn).toBeGreaterThan(0);
  });
});
