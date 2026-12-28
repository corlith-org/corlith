import { createHmac } from "node:crypto";
import { type Page } from "@playwright/test";
import { expectAccessible } from "./accessible";
import { corlith } from "./corlith";
import { ADMIN_PASSWORD, confirm, expect, login, logout, submit, test, unique } from "./support";

/**
 * Two-step sign-in with an authenticator app and recovery codes, against the real stack.
 * A dedicated administrator account does all of it (the shared `admin` account never gets an
 * authenticator, so other specs are not affected) and removes the authenticator at the end.
 * The codes are computed here like an authenticator app does (RFC 6238: HMAC-SHA-1, 30-second
 * steps, six digits); the server refuses a time step it has already accepted, so each sign-in
 * uses a step that was not used before.
 */
test.describe.configure({ mode: "serial" });

const PASSWORD = "e2e-two-step-passphrase-0123";
const STEP_SECONDS = 30;
const username = unique("twostep");

/** RFC 4648 base32 (no padding) to bytes. */
function base32Decode(text: string): Buffer {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0;
  let value = 0;
  const bytes: number[] = [];
  for (const char of text.replaceAll(/[\s=]/g, "").toUpperCase()) {
    value = (value << 5) | alphabet.indexOf(char);
    bits += 5;
    if (bits >= 8) {
      bytes.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return Buffer.from(bytes);
}

/** The six-digit code for time step `step` (the number of 30-second steps since the epoch). */
function codeForStep(secret: string, step: number): string {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const digest = createHmac("sha1", base32Decode(secret)).update(counter).digest();
  const offset = (digest[digest.length - 1] ?? 0) & 0x0f;
  const binary = digest.readUInt32BE(offset) & 0x7fffffff;
  return (binary % 1_000_000).toString().padStart(6, "0");
}

const currentStep = () => Math.floor(Date.now() / 1000 / STEP_SECONDS);

let secret = "";
let recoveryCodes: string[] = [];
/** The step the setup used: the server will not take it again. */
let usedStep = 0;

async function passwordStep(page: Page): Promise<void> {
  await page.goto("/login");
  await page.getByLabel("Username or email").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await submit(page, () => page.getByRole("button", { name: "Log in" }).click());
  await expect(page).toHaveURL(/\/login\/two-step$/);
  await expect(page.getByRole("heading", { level: 1, name: "Two-step sign-in" })).toBeVisible();
}

async function enterCode(page: Page, code: string): Promise<void> {
  await page.locator("#otp").fill(code);
  await submit(page, () => page.getByRole("button", { name: "Continue" }).click());
}

test.describe("two-step sign-in", () => {
  test("an administrator sets up an authenticator and gets recovery codes", async ({ page }) => {
    await login(page);
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(username);
    await page.getByLabel("Email").fill(`${username}@example.com`);
    await page.getByRole("checkbox", { name: "Administrator", exact: true }).check();
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await logout(page);

    await login(page, username, PASSWORD);
    await page.getByRole("button", { name: `Signed in as ${username}` }).click();
    await page.getByRole("link", { name: "Sign-in security" }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Sign-in security" })).toBeVisible();
    await expect(page.locator(".badge", { hasText: /^Off$/ })).toBeVisible();

    await page.getByRole("form", { name: "Set up an authenticator" }).getByLabel(/Your current password/).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Set up authenticator" }).click());
    await expect(page.getByRole("img", { name: "QR code for your authenticator app" })).toBeVisible();
    secret = (await page.getByLabel("Setup key").innerText()).replaceAll(/\s/g, "");
    expect(secret).toMatch(/^[A-Z2-7]{16,}$/);

    // A wrong code is refused; the setup stays in progress, but its key is never shown again
    // (fifteenth review F4): the confirmation asks for the code and the password.
    await page.locator("#enrol-otp").fill("000000");
    await page.locator("#enrol-password").fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Turn on" }).click());
    await expect(page.locator(".field__errors")).toContainText("This code is not valid.");
    await expect(page.getByLabel("Setup key")).toHaveCount(0);

    usedStep = currentStep();
    await page.locator("#enrol-otp").fill(codeForStep(secret, usedStep));
    await page.locator("#enrol-password").fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Turn on" }).click());
    await expect(page.getByText("They are shown only this once")).toBeVisible();
    recoveryCodes = await page.getByRole("list", { name: "Recovery codes" }).locator("code").allTextContents();
    expect(recoveryCodes).toHaveLength(10);
    await expect(page.locator(".badge", { hasText: /^On$/ })).toBeVisible();
    await logout(page);
  });

  test("signing in needs the second step: a wrong code fails, a right one works", async ({ page }) => {
    await passwordStep(page);
    // Nothing is granted before the second step.
    await page.goto("/admin");
    await expect(page).toHaveURL(/\/login/);

    await passwordStep(page);
    await enterCode(page, "000000");
    await expect(page.locator(".field__errors")).toContainText("This code is not valid.");
    await expect(page.locator("#otp")).toHaveValue("");
    await expectAccessible(page, "Auth/TwoStep");

    // The step used during setup is spent: take the next one (accepted a step ahead).
    await enterCode(page, codeForStep(secret, Math.max(currentStep(), usedStep) + 1));
    await expect(page).toHaveURL(/\/admin/);
    await expect(page.getByRole("banner")).toContainText(username);
    await logout(page);
  });

  test("a recovery code signs in once", async ({ page }) => {
    const [first, second] = recoveryCodes;
    expect(first).toBeDefined();
    await passwordStep(page);
    await enterCode(page, first ?? "");
    await expect(page).toHaveURL(/\/admin/);
    await logout(page);

    await passwordStep(page);
    await enterCode(page, first ?? "");
    await expect(page.locator(".field__errors")).toContainText("This code is not valid.");
    // "Cancel and start over" forgets the pending sign-in.
    await submit(page, () => page.getByRole("button", { name: "Cancel and start over" }).click());
    await expect(page).toHaveURL(/\/login$/);

    await passwordStep(page);
    await enterCode(page, second ?? "");
    await expect(page).toHaveURL(/\/admin/);
  });

  test("the authenticator is removed again", async ({ page }) => {
    // Every test has a fresh browser context: sign in again, with the last unused recovery code.
    await passwordStep(page);
    const [, , third] = recoveryCodes;
    await enterCode(page, third ?? "");
    await expect(page).toHaveURL(/\/admin/);

    await page.goto("/admin/account/security");
    await expect(page.locator(".badge", { hasText: /^On$/ })).toBeVisible();
    // Removing needs the password and a second factor (fifteenth review F10): the last code.
    const removal = page.getByRole("form", { name: "Remove the authenticator" });
    await removal.getByLabel(/Your current password/).fill(PASSWORD);
    await removal.getByLabel(/Code from your authenticator app/).fill(recoveryCodes[3] ?? "");
    await confirm(page, "Remove authenticator", "Remove authenticator");
    await page.goto("/admin/account/security");
    await expect(page.locator(".badge", { hasText: /^Off$/ })).toBeVisible();
    await logout(page);

    // Back to the password alone.
    await login(page, username, PASSWORD);
    await expect(page).toHaveURL(/\/admin/);
    await logout(page);
  });

  test("an account whose role asks for two steps sets them up as it signs in", async ({ page }) => {
    await login(page);
    const role = unique("Careful");
    await page.goto("/admin/people/roles/new");
    await page.getByLabel("Label").fill(role);
    await page.locator("#two_step_required").check();
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    const careful = unique("careful").toLowerCase();
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(careful);
    await page.getByLabel("Email").fill(`${careful}@example.com`);
    await page.getByRole("checkbox", { name: role, exact: true }).check();
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await logout(page);

    await login(page, careful, PASSWORD);
    await expect(page).toHaveURL(/\/login\/two-step\/setup$/);
    await expect(page.locator("#enrolment-code")).toBeVisible();
    await expectAccessible(page, "Auth/TwoStepSetup");
    const code = /[A-Z0-9]{4,}(?:-[A-Z0-9]{4,})+/.exec(corlith("user", "two-step-enrolment-code", careful))?.[0];
    await page.locator("#enrolment-code").fill(code ?? "");
    await submit(page, () => page.getByRole("button", { name: "Continue" }).click());
    await expect(page.getByRole("img", { name: "QR code for your authenticator app" })).toBeVisible();
    await expectAccessible(page, "Auth/TwoStepSetup");
    const key = (await page.getByLabel("Setup key").innerText()).replaceAll(/\s/g, "");
    await page.locator("#enrol-otp").fill(codeForStep(key, currentStep()));
    await submit(page, () => page.locator('#main button[type="submit"], main button[type="submit"]').first().click());
    await expect(page.getByRole("list", { name: "Recovery codes" })).toBeVisible();
    await expectAccessible(page, "Auth/TwoStepCodes");
  });

  test("a person without the administration sets it up on the site and signs out elsewhere", async ({ page, browser }) => {
    await login(page);
    const person = unique("visitor").toLowerCase();
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(person);
    await page.getByLabel("Email").fill(`${person}@example.com`);
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await logout(page);

    const elsewhere = await browser.newContext();
    const other = await elsewhere.newPage();
    await login(other, person, PASSWORD);
    await login(page, person, PASSWORD);
    await page.goto("/account");
    await page.getByRole("link", { name: "Sign-in security" }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Sign-in security" })).toBeVisible();
    await expectAccessible(page, "Auth/Security");
    const sessions = page.getByRole("form", { name: "Sign out elsewhere" });
    await expect(sessions.getByRole("radio")).toHaveCount(2);
    await sessions.getByRole("radio").last().check();
    await sessions.getByLabel(/Your current password/).fill(PASSWORD);
    await submit(page, () => sessions.getByRole("button", { name: "Sign out there" }).click());
    await expect(page.getByText("You are signed in nowhere else.")).toBeVisible();
    await other.goto("/account");
    await expect(other).toHaveURL(/\/login$/);
    await elsewhere.close();

    await page.getByRole("form", { name: "Set up an authenticator" }).getByLabel(/Your current password/).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Set up authenticator" }).click());
    const key = (await page.getByLabel("Setup key").innerText()).replaceAll(/\s/g, "");
    await page.locator("#enrol-otp").fill(codeForStep(key, currentStep()));
    await page.locator("#enrol-password").fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Turn on" }).click());
    await expect(page.getByRole("list", { name: "Recovery codes" })).toBeVisible();
    // The browser is left at the address of the form; a reload shows the page without the codes.
    await page.reload();
    await expect(page).toHaveURL(/\/account\/security$/);
    await expect(page.locator(".badge", { hasText: /^On$/ })).toBeVisible();
    await expect(page.getByRole("list", { name: "Recovery codes" })).toHaveCount(0);
  });

  test("an administrator makes an enrolment code on the person's page", async ({ page }) => {
    await login(page);
    const role = unique("Guarded");
    await page.goto("/admin/people/roles/new");
    await page.getByLabel("Label").fill(role);
    await page.locator("#two_step_required").check();
    await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
    const guarded = unique("guarded").toLowerCase();
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(guarded);
    await page.getByLabel("Email").fill(`${guarded}@example.com`);
    await page.getByRole("checkbox", { name: role, exact: true }).check();
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());
    await page.goto(`/admin/people?q=${guarded}`);
    await page.getByRole("link", { name: guarded }).first().click();
    await page.getByRole("button", { name: "Make an enrolment code" }).click();
    const dialog = page.getByRole("dialog");
    await expectAccessible(page, "Admin/People/Form");
    await dialog.getByLabel(/Your current password/).fill(ADMIN_PASSWORD);
    await submit(page, () => dialog.getByRole("button", { name: "Make the code" }).click());
    const code = await page.locator("code.enrolment__secret").innerText();
    await page.reload();
    await expect(page.getByRole("heading", { level: 1 })).toContainText(guarded);
    await expect(page.locator("code.enrolment__secret")).toHaveCount(0);
    await logout(page);

    await login(page, guarded, PASSWORD);
    await expect(page).toHaveURL(/\/login\/two-step\/setup$/);
    await page.locator("#enrolment-code").fill(code);
    await submit(page, () => page.getByRole("button", { name: "Continue" }).click());
    await expect(page.getByRole("img", { name: "QR code for your authenticator app" })).toBeVisible();
  });
});
