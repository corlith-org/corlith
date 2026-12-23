/** What the specs about plugins' pages share: `examples/plugins/fairs` (`fairs.tar.gz`), and axe. */
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { existsSync } from "node:fs";
import { ADMIN_PASSWORD, expect, login } from "./support";

export const PACKAGE = process.env.E2E_FAIRS_PACKAGE ?? "../target/plugins/fairs.tar.gz";
export const hasFairs = existsSync(PACKAGE);
const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"];
/** The host refuses a form sent back faster than a person could. */
export const A_MOMENT = 2500;

/** What axe finds on `page`, by WCAG 2.2 AA and the best practices. */
export async function violations(page: Page): Promise<string[]> {
  const { violations: found } = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  return found.map((violation) => `${violation.id}: ${violation.nodes.map((node) => `${node.target.join(" ")} ${node.failureSummary ?? ""}`).join(" | ")}`);
}

/** Install and enable it, unless that is done. */
export async function enableFairs(browser: { newPage: () => Promise<Page> }): Promise<void> {
  const page = await browser.newPage();
  await login(page);
  await page.goto("/admin/plugins");
  const card = page.getByRole("article", { name: /^Events/ });
  // Drawn, so that a card that is there is seen.
  await expect(page.getByLabel("Plugin package")).toBeVisible();
  if ((await card.count()) === 0) {
    await page.getByLabel("Plugin package").setInputFiles(PACKAGE);
    await page.getByRole("button", { name: "Upload" }).click();
    await card.getByRole("button", { name: "Enable" }).click();
    const dialog = page.getByRole("dialog", { name: "Enable Events?" });
    for (const box of await dialog.getByRole("checkbox").all()) {
      await box.check();
    }
    await dialog.getByLabel("Your current password").fill(ADMIN_PASSWORD);
    await dialog.getByRole("button", { name: "Enable plugin" }).click();
    await expect(card.getByText("Enabled")).toBeVisible();
  }
  await page.close();
}
