import { test as unguarded } from "@playwright/test";
import { expect, isCspViolation, login, test, watchCsp } from "./support";

test.describe("content security policy", () => {
  test("pages are served with the production policy", async ({ page }) => {
    const response = await page.goto("/login");
    const csp = response?.headers()["content-security-policy"] ?? "";
    expect(csp).toContain("script-src 'self';");
    expect(csp).toContain("style-src 'self';");
    expect(csp).not.toContain("unsafe-inline");
    expect(csp).not.toContain("nonce-");
  });

  // The upload form refuses a file over the limit before sending it. A client that sends
  // one anyway (here: a page whose stated limit was tampered with) gets the server's
  // readable 413 — the body is drained, not the connection reset — rendered as the Error
  // page, and the guard proves nothing (such as Inertia's debug dialog) injected styles.
  test("an oversized upload is refused in the form, and by the server with a readable 413", async ({ page }) => {
    await login(page);
    await page.goto("/admin/plugins");
    const big = { name: "oversized.tar.gz", mimeType: "application/gzip", buffer: Buffer.alloc(9 * 1024 * 1024) };
    await page.getByLabel("Plugin package").setInputFiles(big);
    await expect(page.getByLabel("Plugin package")).toHaveAccessibleDescription(/the site accepts files up to/);
    await expect(page.getByRole("button", { name: "Upload" })).toBeDisabled();

    await page.route("**/admin/plugins", async (route) => {
      if (route.request().method() !== "GET") {
        await route.continue();
        return;
      }
      const response = await route.fetch();
      const body = (await response.text()).replace(/"max_upload_bytes":\d+/, '"max_upload_bytes":1073741824');
      await route.fulfill({ response, body });
    });
    await page.goto("/admin/plugins");
    await page.getByLabel("Plugin package").setInputFiles(big);
    await page.getByRole("button", { name: "Upload" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    await expect(page.getByText("Error 413")).toBeVisible();
    await expect(page.getByText(/larger than this site accepts/)).toBeVisible();
    await expect(page.locator("dialog#inertia-error-dialog")).toHaveCount(0);
  });

  // Proves the guard every other test runs under is not vacuous: an injected <style> is
  // blocked by the policy and reported.
  unguarded("the violation guard sees an injected style element", async ({ page }) => {
    const violations = await watchCsp(page);
    await page.goto("/login");
    await page.evaluate(() => {
      const style = document.createElement("style");
      style.textContent = "body { outline: 1px solid red; }";
      document.head.append(style);
    });
    await expect.poll(() => violations.length).toBeGreaterThan(0);
    expect(violations.some(isCspViolation) || violations.some((v) => v.includes("style-src"))).toBe(true);
  });
});
