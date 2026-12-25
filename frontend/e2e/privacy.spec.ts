import { PAGES } from "./accessible-pages";
import { expect, test } from "./support";

/**
 * What a first visit leaves and whom it tells: no cookie but the two of a page with a form of the
 * account, nothing kept in the browser, and not one request to another host, on any page with a
 * fixed address that anybody can open without an account. It looks at the default theme, without
 * packages, until the page has loaded: not at what another theme, a click or leaving the page does.
 */
const PUBLIC = Object.entries(PAGES).flatMap(([name, check]) =>
  "at" in check && check.as === "visitor" ? check.at.filter((at) => typeof at === "string").map((at) => [name, at] as const) : [],
);
/** Forms hold a token against forged requests, and need the session it belongs to. */
const WITH_A_SESSION = /^Auth\//;
/** Those two, by the names the server gives them (`crates/corlith-http/src/headers.rs`). */
const OF_A_FORM = ["XSRF-TOKEN", "corlith_session"];

test("loading a public page of the default theme sets no cookie but those of an account form, keeps nothing else and asks no other host", async ({ browser }) => {
  for (const [name, address] of PUBLIC) {
    const context = await browser.newContext();
    const page = await context.newPage();
    const asked: string[] = [];
    page.on("request", (request) => asked.push(request.url()));
    page.on("websocket", (socket) => asked.push(socket.url()));
    await page.goto(address, { waitUntil: "networkidle" });
    const own = new URL(page.url()).origin;
    expect(asked.length, address).toBeGreaterThan(1);
    expect(asked.filter((url) => !/^(data|blob):/.test(url) && new URL(url).origin !== own), address).toEqual([]);
    // Nor does the page name one the browser would connect to on its own.
    const hinted = await page.locator('link[rel~="preconnect"], link[rel~="dns-prefetch"], link[rel~="prerender"]').count();
    expect(hinted, address).toBe(0);
    const cookies = (await context.cookies()).map((cookie) => cookie.name);
    const allowed = WITH_A_SESSION.test(name) ? OF_A_FORM : [];
    expect(
      cookies.filter((cookie) => !allowed.includes(cookie)),
      address,
    ).toEqual([]);
    const kept = await page.evaluate(async () => ({
      local: Object.keys(localStorage),
      session: Object.keys(sessionStorage),
      databases: (await indexedDB.databases()).map((database) => database.name),
      // The browser has these two only for a page it calls secure, such as one of this machine.
      caches: "caches" in window ? await caches.keys() : [],
      workers: "serviceWorker" in navigator ? (await navigator.serviceWorker.getRegistrations()).map((worker) => worker.scope) : [],
    }));
    expect(kept, address).toEqual({ local: [], session: [], databases: [], caches: [], workers: [] });
    await context.close();
  }
});
