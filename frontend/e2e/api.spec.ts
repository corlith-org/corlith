import type { APIResponse, Page } from "@playwright/test";
import { ADMIN_PASSWORD, confirm, expect, login, test, unique } from "./support";

/**
 * The web API against the real stack (`CORLITH_API__ENABLED` is set in the e2e compose
 * files): a token made on the account's token page (password again, shown once) works as a
 * bearer token, the session cookie needs the CSRF token for writes, revoking a token stops it
 * at once, and the description is served.
 */

interface ApiBody {
  error?: { code: string };
  credential?: { kind: string };
  item?: { id: string };
  openapi?: string;
  paths?: Record<string, unknown>;
}

async function body(response: APIResponse): Promise<ApiBody> {
  return (await response.json()) as ApiBody;
}

function errorCode(value: ApiBody): string | undefined {
  return value.error?.code;
}

async function xsrf(page: Page): Promise<string> {
  const cookie = (await page.context().cookies()).find((item) => item.name === "XSRF-TOKEN");
  return decodeURIComponent(cookie?.value ?? "");
}

async function makeToken(page: Page, name: string): Promise<string> {
  await page.goto("/admin/account/tokens");
  const form = page.getByRole("form", { name: "Make a token" });
  await form.getByLabel("Name").fill(name);
  await form.getByLabel("Your current password").fill(ADMIN_PASSWORD);
  await form.getByRole("button", { name: "Make token" }).click();
  const shown = page.getByLabel("The new token");
  await expect(shown).toBeVisible();
  const token = (await shown.textContent()) ?? "";
  expect(token).toMatch(/^crlt_[0-9a-f]{12}_[0-9a-f]{64}$/);
  return token;
}

test.describe("web API", () => {
  test("a token from the token page reads and writes, and stops when revoked", async ({ page, playwright, baseURL }) => {
    await login(page);
    const name = unique("e2e_token");
    const token = await makeToken(page, name);

    // Shown once: after a reload the page lists the token by its prefix only.
    await page.goto("/admin/account/tokens");
    await expect(page.getByLabel("The new token")).toHaveCount(0);
    const row = page.getByRole("row", { name: new RegExp(name) });
    await expect(row).toContainText(token.slice(0, 17));
    await expect(page.locator("body")).not.toContainText(token);

    const api = await playwright.request.newContext({
      baseURL,
      extraHTTPHeaders: { Authorization: `Bearer ${token}` },
    });
    const me = await api.get("/api/v1/me");
    expect(me.status()).toBe(200);
    expect((await body(me)).credential?.kind).toBe("token");
    expect(me.headers()["cache-control"]).toBe("no-store");

    const created = await api.post("/api/v1/types/article/items", { data: { title: unique("From the API"), published: true } });
    expect(created.status()).toBe(201);
    const etag = created.headers().etag ?? "";
    const id = (await body(created)).item?.id ?? "";
    const changed = await api.patch(`/api/v1/types/article/items/${id}`, {
      data: { title: "Changed through the API" },
      headers: { "If-Match": etag },
    });
    expect(changed.status()).toBe(200);
    const stale = await api.patch(`/api/v1/types/article/items/${id}`, {
      data: { title: "Again" },
      headers: { "If-Match": etag },
    });
    expect(stale.status()).toBe(412);
    expect(errorCode(await body(stale))).toBe("precondition_failed");

    await page.goto("/admin/account/tokens");
    await confirm(page, `Revoke the token ${name}`, "Revoke");
    await expect(page.getByRole("row", { name: new RegExp(name) })).toContainText("revoked");
    const after = await api.get("/api/v1/me");
    expect(after.status()).toBe(401);
    expect(errorCode(await body(after))).toBe("unauthenticated");
    await api.dispose();
  });

  test("the session cookie writes only with the site's CSRF token", async ({ page }) => {
    await login(page);
    const forged = await page.request.post("/api/v1/types/article/items", { data: { title: "Forged" } });
    expect(forged.status()).toBe(403);
    expect(errorCode(await body(forged))).toBe("csrf_failed");
    const real = await page.request.post("/api/v1/types/article/items", {
      data: { title: unique("Same origin") },
      headers: { "X-XSRF-TOKEN": await xsrf(page) },
    });
    expect(real.status()).toBe(201);
  });

  test("the description is public and every error has the envelope", async ({ request }) => {
    const doc = await request.get("/api/v1/openapi.json");
    expect(doc.status()).toBe(200);
    const description = await body(doc);
    expect(description.openapi).toBe("3.1.0");
    expect(Object.keys(description.paths ?? {})).toContain("/api/v1/types/{type}/items");
    const missing = await request.get("/api/v1/no-such-thing");
    expect(missing.status()).toBe(404);
    expect(errorCode(await body(missing))).toBe("route_not_found");
    const anonymous = await request.get("/api/v1/me");
    expect(anonymous.status()).toBe(401);
  });
});
