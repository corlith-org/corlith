import type { Page } from "@playwright/test";
import { expect, login, submit, test, unique } from "./support";

/**
 * Text that would run script in a browser if any of it survived — script elements, event
 * handlers, `javascript:` links, SVG, frames — next to markup each format keeps.
 */
const HOSTILE = [
  "Intro **md** text",
  "",
  "<script>window.__pwned = 'script'</script>",
  '<img src="x" onerror="window.__pwned = \'img\'">',
  '<a href="javascript:window.__pwned = \'link\'">a link</a>',
  '<p onclick="window.__pwned = \'click\'">kept <strong>bold</strong></p>',
  '<svg onload="window.__pwned = \'svg\'"></svg>',
  '<iframe src="javascript:alert(1)"></iframe>',
  "<details open ontoggle=\"alert('toggle')\"><summary>s</summary>d</details>",
  "[md link](javascript:alert('md'))",
].join("\n");

/** What each format keeps of `HOSTILE`, as the visitor sees it. */
const KEPT: Record<string, (page: Page) => Promise<void>> = {
  // Plain text: every character is text.
  plain: async (page) => {
    await expect(page.locator(".formatted-text").getByText("<script>window.__pwned", { exact: false })).toBeVisible();
  },
  basic: async (page) => {
    await expect(page.locator(".formatted-text strong", { hasText: "bold" })).toBeVisible();
  },
  rich: async (page) => {
    await expect(page.locator(".formatted-text strong", { hasText: "bold" })).toBeVisible();
    await expect(page.locator(".formatted-text details")).toBeVisible();
  },
  markdown: async (page) => {
    await expect(page.locator(".formatted-text strong", { hasText: "md" })).toBeVisible();
  },
};

/** No script ran: no flag set, no dialog opened, and nothing script-capable in the text. */
async function expectNoScript(page: Page, dialogs: string[]): Promise<void> {
  // Give any handler (load, error, toggle) a moment to fire.
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => (window as unknown as { __pwned?: unknown }).__pwned)).toBeUndefined();
  expect(dialogs).toEqual([]);
  const text = page.locator(".formatted-text");
  await expect(text.locator("script, iframe, svg, object, embed, style")).toHaveCount(0);
  const attributes = await text.evaluateAll((roots) =>
    roots.flatMap((root) =>
      Array.from(root.querySelectorAll("*")).flatMap((element) =>
        Array.from(element.attributes)
          .filter((attribute) => attribute.name.startsWith("on") || /^\s*javascript:/i.test(attribute.value))
          .map((attribute) => `${element.tagName} ${attribute.name}`),
      ),
    ),
  );
  expect(attributes).toEqual([]);
}

/** A content subtype with a formatted-text `Body` field, created through the structure page. */
async function createFormattedSubtype(page: Page, label: string): Promise<string> {
  await page.goto("/admin/structure/content/new");
  await page.locator("#label").fill(label);
  const machineName = await page.locator("#name").inputValue();
  await page.getByRole("button", { name: "Add field" }).click();
  await page.locator("#def-0-label").fill("Body");
  await page.locator("#def-0-type").selectOption("formatted_text");
  await page.getByRole("button", { name: "Save subtype" }).click();
  await expect(page.getByRole("link", { name: label, exact: true })).toBeVisible();
  return machineName;
}

test.describe("formatted text", () => {
  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("script-bearing text in every format never runs, in the preview or on the page", async ({ page }) => {
    const dialogs: string[] = [];
    page.on("dialog", (dialog) => {
      dialogs.push(dialog.message());
      void dialog.dismiss();
    });
    const subtype = await createFormattedSubtype(page, unique("Formatted"));
    for (const format of ["plain", "basic", "rich", "markdown"]) {
      const title = unique(`Text_${format}`);
      await page.goto(`/admin/content/content/new/${subtype}`);
      await page.getByLabel("Title", { exact: true }).fill(title);
      await page.getByRole("textbox", { name: "Body" }).fill(HOSTILE);
      await page.getByRole("combobox", { name: "Text format" }).selectOption(format);

      // The server-rendered preview, through the same component as the page.
      // (The first Preview button is the field's; the second opens the whole item's preview.)
      await page.getByRole("button", { name: "Preview" }).first().click();
      const preview = page.getByRole("region", { name: "Preview of Body" });
      await expect(preview).toBeVisible();
      await KEPT[format]?.(page);
      await expectNoScript(page, dialogs);

      await page.getByRole("checkbox", { name: "Published" }).check();
      await submit(page, () => page.getByRole("button", { name: "Save" }).click());

      // The public page (rendered on the server when SSR is on, hydrated in the browser).
      await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
      await page.getByRole("link", { name: title, exact: true }).click();
      await expect(page.getByRole("textbox", { name: "Body" })).toHaveValue(HOSTILE);
      const id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";
      const response = await page.goto(`/content/${id}`);
      const csp = response?.headers()["content-security-policy"] ?? "";
      expect(csp).toContain("script-src 'self'");
      expect(csp).not.toContain("unsafe-inline");
      await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
      await KEPT[format]?.(page);
      await expectNoScript(page, dialogs);
      // Images are lazy and send no referrer; none comes from another host.
      for (const image of await page.locator(".formatted-text img").all()) {
        await expect(image).toHaveAttribute("loading", "lazy");
        await expect(image).toHaveAttribute("referrerpolicy", "no-referrer");
      }
    }
  });

  test("the text formats page shows each format and who may use it", async ({ page }) => {
    await page.goto("/admin/text-formats");
    await expect(page.getByRole("heading", { level: 1, name: "Text formats" })).toBeVisible();
    await expect(page.getByRole("row", { name: /Rich HTML/ })).toContainText("More than basic HTML");
    await page.getByRole("link", { name: "Basic HTML" }).click();
    await expect(page.getByRole("checkbox", { name: "<strong>" })).toBeChecked();
    await expect(page.getByRole("checkbox", { name: "<img>" })).not.toBeChecked();
    await expect(page.getByRole("form", { name: "Who may use this format" })).toBeVisible();
    // The permission its roles are granted, by key (seventeenth review H6).
    await expect(page.getByRole("form", { name: "Who may use this format" }).locator("code")).toHaveText(/^text\.format\.basic/);
  });
});
