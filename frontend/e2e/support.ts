import { test as base, expect, type Page } from "@playwright/test";

export { expect };

/** Text of a console message reporting a Content Security Policy violation. */
export function isCspViolation(text: string): boolean {
  return /Content[- ]Security[- ]Policy|Refused to (apply|load|execute|evaluate|connect|frame)/i.test(text);
}

/**
 * `test` with a guard every spec gets automatically: the page must not trigger a single
 * Content Security Policy violation (reported on the console, or as a
 * `securitypolicyviolation` event) while the test runs. The server sends the production
 * policy (`script-src 'self'; style-src 'self'`), so any injected `<style>`, inline script
 * or style attribute in markup fails the test that caused it.
 */
export const test = base.extend<{ cspGuard: undefined }>({
  cspGuard: [
    async ({ page }, use) => {
      const violations = await watchCsp(page);
      await use(undefined);
      expect(violations, "Content Security Policy violations").toEqual([]);
    },
    { auto: true },
  ],
});

/** Start collecting CSP violations on `page` (call before the first navigation). */
export async function watchCsp(page: Page): Promise<string[]> {
  const violations: string[] = [];
  page.on("console", (message) => {
    if (isCspViolation(message.text())) {
      violations.push(message.text());
    }
  });
  await page.exposeFunction("__reportCspViolation", (text: string) => violations.push(text));
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (event) => {
      const report = (window as unknown as { __reportCspViolation?: (text: string) => void }).__reportCspViolation;
      report?.(`${event.violatedDirective} blocked ${event.blockedURI || "inline"} (${event.sourceFile}:${event.lineNumber})`);
    });
  });
  return violations;
}

export const ADMIN_USER = process.env.E2E_ADMIN_USER ?? "admin";
export const ADMIN_PASSWORD = process.env.E2E_ADMIN_PASSWORD ?? "correct-horse-battery-staple";

/** A suffix that keeps names unique across runs against the same database. */
export function unique(prefix: string): string {
  return `${prefix}_${Date.now().toString(36)}${Math.floor(Math.random() * 1000).toString(36)}`;
}

/**
 * Sign in and, unless `{ stepUp: false }`, confirm it is the account straight away, so the
 * spec's privileged changes are not interrupted by the "Confirm it is you" dialog.
 */
export async function login(
  page: Page,
  identifier = ADMIN_USER,
  password = ADMIN_PASSWORD,
  { stepUp: withStepUp = true }: { stepUp?: boolean } = {},
): Promise<void> {
  await page.goto("/login");
  await page.getByLabel("Username or email").fill(identifier);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Log in" }).click();
  await expect(page).not.toHaveURL(/\/login$/);
  if (withStepUp && !new URL(page.url()).pathname.startsWith("/login")) {
    await stepUp(page, password);
  }
}

/**
 * Confirm it is the signed-in account (its password again), as the admin asks in its
 * "Confirm it is you" dialog before privileged changes (sixteenth review G4): for ten minutes
 * the session may then create and change people, roles and grants.
 */
export async function stepUp(page: Page, password = ADMIN_PASSWORD): Promise<void> {
  const cookie = (await page.context().cookies()).find((item) => item.name === "XSRF-TOKEN");
  // Back to the current page, as the dialog is: that page shows (and so uses up) the
  // "Confirmed" message, which would otherwise greet the spec's next page.
  const response = await page.request.post("/admin/account/step-up", {
    data: { password },
    headers: { "X-XSRF-TOKEN": decodeURIComponent(cookie?.value ?? ""), Referer: page.url() },
  });
  expect(response.ok()).toBe(true);
}

export async function logout(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Log out" }).click();
  await expect(page.getByRole("link", { name: "Log in" })).toBeVisible();
}

/** Follow `link` in the administration's menu, whose `group` may be folded (a window that is not tall). */
export async function openInMenu(page: Page, group: string, link: string): Promise<void> {
  const nav = page.getByRole("navigation", { name: "Administration" });
  const heading = nav.getByRole("button", { name: group, exact: true });
  if ((await heading.getAttribute("aria-expanded")) === "false") {
    await heading.click();
  }
  await nav.getByRole("link", { name: link, exact: true }).click();
}

/**
 * Perform `action` (a click that submits through the Inertia client) and wait until the
 * server has answered the mutating request. Navigating away earlier (e.g. `page.goto`)
 * would cancel the request, exactly as it would for a person who clicks and leaves.
 */
export async function submit(page: Page, action: () => Promise<void>): Promise<void> {
  const answered = page.waitForResponse((response) => response.request().method() !== "GET");
  await action();
  await answered;
}

/** Click a destructive button, then confirm in the dialog that opens (and wait for it). */
export async function confirm(page: Page, buttonName: string | RegExp, confirmName: string): Promise<void> {
  await page.getByRole("button", { name: buttonName }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  await submit(page, () => dialog.getByRole("button", { name: confirmName }).click());
}

/** Create a content subtype (on entity type `content`) with a text and a multi-value field. */
export async function createSubtype(page: Page, label: string): Promise<string> {
  await page.goto("/admin/structure/content/new");
  await page.locator("#label").fill(label);
  const key = await page.locator("#name").inputValue();
  await page.getByRole("button", { name: "Add field" }).click();
  await page.locator("#def-0-label").fill("Summary");
  await page.locator("#def-0-type").selectOption("long_text");
  await page.getByRole("button", { name: "Add field" }).click();
  await page.locator("#def-1-label").fill("Tags");
  await page.locator("#def-1-cardinality").selectOption("unlimited");
  await page.getByRole("button", { name: "Save subtype" }).click();
  await expect(page.getByRole("link", { name: label, exact: true })).toBeVisible();
  return key;
}

/** The non-administrator role the permission specs assign (created through the UI). */
export const EDITOR_ROLE = "Editor";
const ADMIN_ACCESS_TITLE = "Use the administration interface";

/**
 * Open an admin page and wait until it is drawn. `goto` ends when the scripts have loaded,
 * which can be before the page is there, and `count()` and `isVisible()` do not wait: a spec
 * that asks what the page already has must open it with this.
 */
export async function openDrawn(page: Page, path: string): Promise<void> {
  await page.goto(path);
  await expect(page.locator("#main").getByRole("heading", { level: 1 })).toBeVisible();
}

/**
 * Wait until the scripts have taken over the page. One the server drew is there before that, and
 * its links are followed by the browser itself until then, with a new document: a test of what a
 * visit within the site does must wait for this.
 */
export async function takenOver(page: Page): Promise<void> {
  // React says it nowhere else: the root it draws in is no longer the server's markup.
  await page.waitForFunction(() => {
    const el = document.getElementById("app");
    const key = Object.keys(el ?? {}).find((name) => name.startsWith("__reactContainer$"));
    const drawn = key === undefined ? undefined : (el as unknown as Record<string, { stateNode: { current: { child: unknown; memoizedState: { isDehydrated: boolean } } } }>)[key]?.stateNode.current;
    return drawn !== undefined && drawn.child !== null && !drawn.memoizedState.isDehydrated;
  });
}

/** The paths of the documents `page` itself loads from now on: none in a visit within the site. */
export function documentsOf(page: Page): string[] {
  const documents: string[] = [];
  page.on("request", (request) => {
    if (request.isNavigationRequest() && request.frame() === page.mainFrame()) {
      documents.push(new URL(request.url()).pathname);
    }
  });
  return documents;
}

/**
 * Make sure the `Editor` role exists and may use the admin area, creating it on the Roles
 * page and granting the permission in the matrix (idempotent across runs).
 */
export async function ensureEditorRole(page: Page): Promise<void> {
  await openDrawn(page, "/admin/people/roles");
  if ((await page.getByRole("link", { name: EDITOR_ROLE, exact: true }).count()) === 0) {
    await page.getByRole("link", { name: "Add role" }).click();
    await page.getByLabel("Label").fill(EDITOR_ROLE);
    await expect(page.getByLabel("Key", { exact: true })).toHaveValue("editor");
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    await page.goto("/admin/people/roles");
    await expect(page.getByRole("link", { name: EDITOR_ROLE, exact: true })).toBeVisible();
  }
  await page.goto("/admin/people/permissions");
  const cell = page.getByRole("checkbox", { name: `${EDITOR_ROLE}: ${ADMIN_ACCESS_TITLE}` });
  if (!(await cell.isChecked())) {
    await cell.check();
    await submit(page, () => page.getByRole("button", { name: "Save permissions" }).click());
  }
}

/** Add each of `languages` (code, name, writing direction) the site lacks, on the languages page (idempotent). */
export async function ensureLanguages(page: Page, languages: readonly (readonly [string, string, "ltr" | "rtl"])[]): Promise<void> {
  await openDrawn(page, "/admin/languages");
  let added = false;
  for (const [code, name, direction] of languages) {
    if ((await page.getByRole("group", { name }).count()) > 0) {
      continue;
    }
    await page.getByRole("button", { name: "Add a language" }).click();
    const group = page.getByRole("group", { name: /^Language \d+$/ }).last();
    await group.getByRole("textbox", { name: /Code/ }).fill(code);
    await group.getByRole("textbox", { name: /Name/ }).fill(name);
    await page.getByRole("group", { name }).getByRole("combobox", { name: "Writing direction" }).selectOption(direction);
    added = true;
  }
  if (added) {
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  }
}
