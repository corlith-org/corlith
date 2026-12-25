import { PAGES } from "./accessible-pages";
import { expect, test } from "./support";

/**
 * What a first visit leaves and whom it tells: no cookie, nothing kept in the browser, and not one
 * request to another host, on any page that anybody can open without an account.
 */
const PUBLIC = Object.entries(PAGES).flatMap(([name, check]) =>
  "at" in check && check.as === "visitor" ? check.at.filter((at) => typeof at === "string").map((at) => [name, at] as const) : [],
);
/** Forms hold a token against forged requests, and need the session it belongs to. */
const WITH_A_SESSION = /^Auth\//;

test("a first visit sets no cookie, keeps nothing and asks no other host", async ({ browser }) => {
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
    if (WITH_A_SESSION.test(name)) {
      expect(cookies.every((cookie) => cookie === "XSRF-TOKEN" || cookie.includes("session")), `${address}: ${cookies.join(", ")}`).toBe(true);
    } else {
      expect(cookies, address).toEqual([]);
    }
    const kept = await page.evaluate(() => [...Object.keys(localStorage), ...Object.keys(sessionStorage)]);
    expect(kept, address).toEqual([]);
    await context.close();
  }
});
