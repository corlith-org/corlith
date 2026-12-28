import { type APIRequestContext, type Browser, type Page } from "@playwright/test";
import { ADMIN_PASSWORD, ADMIN_USER, expect, login, test, unique, watchCsp } from "./support";

/**
 * Account self-service against the real stack: the application sends its mail to the
 * stack's mail catcher (Mailpit, plain SMTP on the private network), and these specs read
 * the messages through its HTTP API, follow the links in them and use the pages like a
 * person would. `E2E_MAIL_URL` is the catcher's API (default http://127.0.0.1:18269) and
 * `E2E_CLOSED_URL` the same site with sign-up closed (default http://127.0.0.1:8081).
 */
const MAIL_URL = process.env.E2E_MAIL_URL ?? "http://127.0.0.1:18269";
const CLOSED_URL = process.env.E2E_CLOSED_URL ?? "http://127.0.0.1:8081";
const BASE_URL = process.env.E2E_BASE_URL ?? "http://127.0.0.1:8080";

const PASSWORD = "first-long-passphrase-42";
const NEW_PASSWORD = "second-long-passphrase-43";

interface Message {
  ID: string;
  Subject: string;
}

async function messagesTo(request: APIRequestContext, address: string): Promise<Message[]> {
  const response = await request.get(`${MAIL_URL}/api/v1/search`, { params: { query: `to:${address}` } });
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { messages: Message[] }).messages;
}

/** The text of the `index`-th message (oldest first) to `address`, waiting for it to arrive. */
async function mailTo(request: APIRequestContext, address: string, index = 0): Promise<{ subject: string; text: string }> {
  let found: Message | undefined;
  await expect
    .poll(
      async () => {
        const messages = (await messagesTo(request, address)).toReversed();
        found = messages[index];
        return found !== undefined;
      },
      { message: `mail to ${address}`, timeout: 30_000 },
    )
    .toBe(true);
  const response = await request.get(`${MAIL_URL}/api/v1/message/${found?.ID ?? ""}`);
  const body = (await response.json()) as { Text: string; Subject: string };
  return { subject: body.Subject, text: body.Text };
}

/** The first link to `path` (a page of the site) in `text`. */
function linkTo(text: string, path: string): string {
  const match = new RegExp(`${BASE_URL.replaceAll(".", "\\.")}${path}\\?token=[0-9a-f.-]+`).exec(text);
  expect(match, `a ${path} link in the message`).not.toBeNull();
  return match?.[0] ?? "";
}

async function flash(page: Page): Promise<string> {
  const message = page.locator(".flash__message");
  await expect(message).toHaveCount(1);
  return (await message.innerText()).replace(/^[A-Za-z]+: /, "").trim();
}

async function asksForReset(page: Page, email: string): Promise<string> {
  await page.goto("/forgot-password");
  await page.getByLabel("Email").fill(email);
  await page.getByRole("button", { name: "Send the link" }).click();
  await expect(page).toHaveURL(/\/login$/);
  return flash(page);
}

async function logsInAs(browser: Browser, username: string, password: string) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await watchCsp(page);
  await login(page, username, password);
  return { context, page };
}

test.describe.configure({ mode: "serial" });

test.describe("account self-service", () => {
  const username = unique("newcomer");
  const email = `${username}@example.com`;

  test("signing up: the link in the mail confirms the address and sets the username and password", async ({ page, request }) => {
    await page.goto("/login");
    await page.getByRole("link", { name: "Create an account" }).click();
    await expect(page).toHaveURL(/\/register$/);
    // Only the address is asked for here: the username is chosen on the link's page.
    await expect(page.getByLabel("Username")).toHaveCount(0);
    await expect(page.getByRole("checkbox")).toHaveCount(0);
    await page.getByLabel("Email", { exact: true }).fill(email);
    await page.getByRole("button", { name: "Send the link" }).click();
    await expect(page).toHaveURL(/\/login$/);
    const answer = await flash(page);
    expect(answer).toContain("If that address can be used, we have sent a message to it");

    // The account cannot be used before the address is confirmed.
    const { subject, text } = await mailTo(request, email);
    expect(subject).toMatch(/confirm|verify|welcome/i);
    const link = linkTo(text, "/verify");

    // The page that carries the token is never cached and sends no Referer.
    const response = await page.goto(link);
    expect(response?.headers()["referrer-policy"]).toBe("no-referrer");
    expect(response?.headers()["cache-control"]).toBe("no-store");
    await expect(page.getByRole("heading", { level: 1, name: "Choose your username and password" })).toBeVisible();
    // The token is taken out of the address bar.
    await expect(page).toHaveURL(`${BASE_URL}/verify`);

    // Whoever holds the link is asked about update emails, and nothing is ticked for them.
    await expect(page.getByRole("checkbox", { name: "Email me product updates and security updates" })).not.toBeChecked();

    // A username someone holds is refused here, to the link's holder only.
    await page.getByLabel("Username", { exact: true }).fill(ADMIN_USER);
    await page.getByLabel("New password").fill(PASSWORD);
    await page.getByLabel("Repeat the password").fill(PASSWORD);
    await page.getByRole("button", { name: "Confirm and set password" }).click();
    await expect(page.locator(".field__errors")).toContainText("is already taken");

    await page.getByLabel("Username", { exact: true }).fill(username);
    await page.getByLabel("New password").fill(PASSWORD);
    await page.getByLabel("Repeat the password").fill("not the same");
    await page.getByRole("button", { name: "Confirm and set password" }).click();
    await expect(page.locator(".field__errors")).toContainText("does not match");
    // A refused password is cleared from the form.
    await expect(page.getByLabel("New password")).toHaveValue("");
    await expect(page.getByLabel("Repeat the password")).toHaveValue("");
    await page.getByLabel("Username", { exact: true }).fill(username);
    await page.getByLabel("New password").fill("short");
    await page.getByLabel("Repeat the password").fill("short");
    await page.getByRole("button", { name: "Confirm and set password" }).click();
    // The policy's own message, not the stale one of the first attempt.
    await expect(page.locator(".field__errors")).toContainText("at least 12 characters");
    await expect(page.getByLabel("New password")).toHaveValue("");
    await expect(page.getByLabel("Repeat the password")).toHaveValue("");
    await expect(page.getByRole("button", { name: "Confirm and set password" })).toBeVisible();

    await page.getByLabel("Username", { exact: true }).fill(username);
    await page.getByLabel("New password").fill(PASSWORD);
    await page.getByLabel("Repeat the password").fill(PASSWORD);
    await page.getByRole("button", { name: "Confirm and set password" }).click();
    await expect(page).toHaveURL(/\/login$/);
    expect(await flash(page)).toContain("Your address is confirmed");
    // Not logged in by it.
    await expect(page.getByLabel("Username or email")).toBeVisible();

    await login(page, username, PASSWORD);
    await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();

    // The link works once.
    const again = await page.context().newPage();
    await again.goto(link);
    await again.getByLabel("Username", { exact: true }).fill(unique("late"));
    await again.getByLabel("New password").fill(NEW_PASSWORD);
    await again.getByLabel("Repeat the password").fill(NEW_PASSWORD);
    await again.getByRole("button", { name: "Confirm and set password" }).click();
    await expect(again.getByRole("alert")).toContainText("The link is invalid or has expired");
    await again.close();
  });

  test("a pending sign-up shows in People, and its link can be sent again", async ({ page, request }) => {
    const pending = unique("pending");
    const address = `${pending}@example.com`;
    await page.goto("/register");
    await page.getByLabel("Email", { exact: true }).fill(address);
    await page.getByRole("button", { name: "Send the link" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await mailTo(request, address);

    await login(page);
    await page.goto(`/admin/people?q=${pending}`);
    const row = page.getByRole("row", { name: new RegExp(pending) });
    await expect(row).toContainText("Pending");
    await row.getByRole("button", { name: `Resend link to ${address}` }).click();
    await expect(page.locator(".flash__message")).toContainText(`A new verification link will be sent to ${address}`);
    const second = await mailTo(request, address, 1);
    expect(linkTo(second.text, "/verify")).not.toBe(linkTo((await mailTo(request, address, 0)).text, "/verify"));
  });

  test("forgetting the password: the reset ends other sessions and the old password stops working", async ({ page, request, browser }) => {
    // Another browser stays signed in until the reset.
    const other = await logsInAs(browser, username, PASSWORD);
    await expect(other.page.getByRole("button", { name: "Log out" })).toBeVisible();

    const answer = await asksForReset(page, email);
    expect(answer).toContain("If an account uses that address, we have sent a message to it");
    // Messages so far: the sign-up link; this is the second.
    const { text } = await mailTo(request, email, 1);
    const link = linkTo(text, "/reset-password");
    const response = await page.goto(link);
    expect(response?.headers()["referrer-policy"]).toBe("no-referrer");
    expect(response?.headers()["cache-control"]).toBe("no-store");
    await expect(page).toHaveURL(`${BASE_URL}/reset-password`);
    await page.getByLabel("New password").fill(NEW_PASSWORD);
    await page.getByLabel("Repeat the password").fill(NEW_PASSWORD);
    await page.getByRole("button", { name: "Change password" }).click();
    await expect(page).toHaveURL(/\/login$/);
    expect(await flash(page)).toContain("Your password was changed");

    // The owner is told.
    const notice = await mailTo(request, email, 2);
    expect(notice.subject).toContain("password was changed");

    // The session in the other browser is over.
    await other.page.goto("/");
    await expect(other.page.getByRole("link", { name: "Log in" })).toBeVisible();
    await other.context.close();

    // The old password is refused, the new one works.
    await page.goto("/login");
    await page.getByLabel("Username or email").fill(username);
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Log in" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await expect(page.locator(".field__errors")).not.toHaveCount(0);
    await login(page, username, NEW_PASSWORD);
    await expect(page.getByRole("button", { name: "Log out" })).toBeVisible();
  });

  test("an unknown address gets the same answer and no mail", async ({ page, request }) => {
    const known = await asksForReset(page, email);
    const stranger = `${unique("nobody")}@example.com`;
    const unknown = await asksForReset(page, stranger);
    expect(unknown).toBe(known);
    // Give the worker time to (not) send anything.
    await page.waitForTimeout(4000);
    expect(await messagesTo(request, stranger)).toHaveLength(0);
    // The known address did get its link.
    await mailTo(request, email, 3);

    // The same for sign-up: an address with an account gets a notice, not an answer.
    await page.goto("/register");
    await page.getByLabel("Email", { exact: true }).fill(email);
    await page.getByRole("button", { name: "Send the link" }).click();
    await expect(page).toHaveURL(/\/login$/);
    expect(await flash(page)).toContain("If that address can be used, we have sent a message to it");
  });

  test("changing one's address: the new one counts when its link is used, in the account that asked", async ({ page, request, browser }) => {
    const mover = unique("mover");
    const old = `${mover}@example.com`;
    const next = `${mover}-next@example.com`;
    await page.goto("/register");
    await page.getByLabel("Email", { exact: true }).fill(old);
    await page.getByRole("button", { name: "Send the link" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await page.goto(linkTo((await mailTo(request, old)).text, "/verify"));
    await page.getByLabel("Username", { exact: true }).fill(mover);
    await page.getByLabel("New password").fill(PASSWORD);
    await page.getByLabel("Repeat the password").fill(PASSWORD);
    await page.getByRole("button", { name: "Confirm and set password" }).click();
    await expect(page).toHaveURL(/\/login$/);
    await login(page, mover, PASSWORD);
    const other = await logsInAs(browser, mover, PASSWORD);

    // By the keyboard alone, on a telephone's width.
    await page.setViewportSize({ width: 320, height: 640 });
    await page.goto("/account");
    await page.getByRole("link", { name: "Confirm or change your address" }).press("Enter");
    await expect(page.getByRole("heading", { level: 1, name: "Your email address" })).toBeVisible();
    const asks = async (address: string) => {
      const email = page.getByLabel("New email address");
      await email.focus();
      await page.keyboard.type(address);
      await page.keyboard.press("Tab");
      await expect(page.getByLabel("Your current password")).toBeFocused();
      await page.keyboard.type(PASSWORD);
      await page.keyboard.press("Enter");
      await expect(page.locator(".flash__message")).toBeVisible();
      return flash(page);
    };
    // Update emails: not asked for at the sign-up, asked for here, and withdrawn.
    const updates = page.getByRole("checkbox", { name: "Email me product updates and security updates" });
    for (const wanted of [true, false]) {
      await expect(updates).toBeChecked({ checked: !wanted });
      await updates.press("Space");
      await page.getByRole("button", { name: "Save" }).press("Enter");
      await expect(page.locator(".flash__message")).toContainText(wanted ? "We will email you" : "We will not email you");
      await page.goto("/account/address");
    }
    const answer = await asks(next);
    expect(answer).toContain("If that address can be used, we have sent a message to it");
    const { text } = await mailTo(request, next);
    const link = linkTo(text, "/account/address/confirm");
    await page.reload();
    await expect(page.getByText(`We were asked to confirm ${next}.`)).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    // An address with an account is answered alike, and its owner is told.
    await page.goto("/account/address");
    expect(await asks(email)).toBe(answer);

    // That was the last request, so the first link is over: ask again.
    await page.goto(link);
    await page.getByRole("button", { name: "Confirm the address" }).click();
    await expect(page.getByRole("alert")).toContainText("The link is invalid or has expired");
    await page.getByRole("link", { name: "Ask for a new one" }).click();
    await asks(next);
    const again = linkTo((await mailTo(request, next, 1)).text, "/account/address/confirm");

    // Whoever reads that mailbox and is not signed in gets no further.
    const stranger = await browser.newContext();
    const strange = await stranger.newPage();
    const opened = await strange.goto(again);
    expect(opened?.headers()["referrer-policy"]).toBe("no-referrer");
    expect(opened?.headers()["cache-control"]).toBe("no-store");
    await expect(strange.getByText("Sign in first")).toBeVisible();
    await expect(strange.getByRole("button", { name: "Confirm the address" })).toHaveCount(0);
    await stranger.close();

    await page.goto(again);
    await expect(page).toHaveURL(`${BASE_URL}/account/address/confirm`);
    await page.getByRole("button", { name: "Confirm the address" }).press("Enter");
    await expect(page).toHaveURL(/\/account\/address$/);
    expect(await flash(page)).toContain("Your address is changed and confirmed");
    await expect(page.getByText(next, { exact: true })).toBeVisible();

    // The old address is told, and the other browser is signed out.
    expect((await mailTo(request, old, 1)).text).not.toContain(next);
    await other.page.goto("/");
    await expect(other.page.getByRole("link", { name: "Log in" })).toBeVisible();
    await other.context.close();
  });

  test("a link that was never issued says so in one message", async ({ page }) => {
    for (const path of ["/verify", "/reset-password"]) {
      await page.goto(`${path}?token=0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.${"0".repeat(64)}`);
      if (path === "/verify") {
        await page.getByLabel("Username", { exact: true }).fill(unique("never"));
      }
      await page.getByLabel("New password").fill(NEW_PASSWORD);
      await page.getByLabel("Repeat the password").fill(NEW_PASSWORD);
      await page.getByRole("button", { name: /Confirm and set password|Change password/ }).click();
      await expect(page.getByRole("alert")).toContainText("The link is invalid or has expired");
    }
  });

  test("the login page offers the links; the admin sees mail and its suppression list", async ({ page }) => {
    await page.goto("/login");
    await expect(page.getByRole("link", { name: "Forgot your password?" })).toBeVisible();
    await expect(page.getByRole("link", { name: "Create an account" })).toBeVisible();

    await login(page, ADMIN_USER, ADMIN_PASSWORD);
    await page.goto("/admin/mail");
    await expect(page.getByRole("heading", { level: 1, name: "Mail" })).toBeVisible();
    await expect(page.getByText("SMTP", { exact: true })).toBeVisible();
    await page.getByLabel("Address to stop mail to").fill(`${unique("bounced")}@example.com`);
    await page.getByRole("button", { name: "Suppress" }).click();
    await expect(page.locator(".flash__message")).toContainText("No more mail will be sent to");
    await expect(page.getByRole("row", { name: /manual/ })).toBeVisible();
  });
});

test.describe("closed sign-up", () => {
  test("the sign-up routes are not found, like any unknown address", async ({ page }) => {
    const unknown = await page.goto(`${CLOSED_URL}/no-such-page`);
    expect(unknown?.status()).toBe(404);
    const heading = await page.getByRole("heading", { level: 1 }).innerText();
    for (const path of ["/register", "/verify", "/verify?token=abc"]) {
      const response = await page.goto(`${CLOSED_URL}${path}`);
      expect(response?.status(), path).toBe(404);
      await expect(page.getByRole("heading", { level: 1 })).toHaveText(heading);
    }
    await page.goto(`${CLOSED_URL}/login`);
    await expect(page.getByRole("link", { name: "Create an account" })).toHaveCount(0);
    // Password reset is on wherever mail is sent.
    await expect(page.getByRole("link", { name: "Forgot your password?" })).toBeVisible();
  });
});
