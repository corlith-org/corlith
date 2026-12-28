import { router } from "@inertiajs/react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { enrolment } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AccountSecurityProps } from "../../../types/contract";
import OwnSecurity from "../../Auth/Security";
import AccountSecurity from "./Security";

function props(overrides: Partial<AccountSecurityProps> = {}, two_step: Partial<AccountSecurityProps["two_step"]> = {}): AccountSecurityProps {
  return {
    two_step: { enrolled: false, enrolled_at: null, recovery_codes_left: 0, required: false, setup_in_progress: false, ...two_step },
    enrolment: null,
    recovery_codes: null,
    address: null,
    sessions: { here: { signed_in_at: "2026-03-01T09:00:00Z" }, others: [], complete: true },
    preview_links: { links: [], complete: true },
    ...overrides,
  };
}

const ENROLLED = { enrolled: true, enrolled_at: "2026-03-01T10:00:00Z", recovery_codes_left: 7 };

describe("Admin/Account/Security", () => {
  it("offers to set up when nothing is enrolled", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props());
    expect(document.title).toBe("Sign-in security");
    expect(screen.getByText("Off")).toBeInTheDocument();
    expect(screen.queryByText(/Recovery codes left/)).not.toBeInTheDocument();
    expect(screen.queryByText("Required by your role")).not.toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Remove the authenticator" })).not.toBeInTheDocument();
    const form = screen.getByRole("form", { name: "Set up an authenticator" });
    const button = within(form).getByRole("button", { name: "Set up authenticator" });
    expect(button).toBeDisabled();
    const password = within(form).getByLabelText(/Your current password/);
    await userEvent.type(password, "my password");
    await userEvent.click(button);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/account/security/two-step", method: "post", data: { password: "my password" } });
    await act(async () => {
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(password).toHaveValue("");
  });

  it("shows the status of an enrolled account and offers to replace with a code", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props({}, ENROLLED));
    expect(screen.getByText("On")).toBeInTheDocument();
    expect(screen.getByText(/Recovery codes left: 7/)).toBeInTheDocument();
    const form = screen.getByRole("form", { name: "Replace the authenticator" });
    const button = within(form).getByRole("button", { name: "Replace authenticator" });
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    expect(button).toBeDisabled();
    await userEvent.type(within(form).getByLabelText(/Code from your authenticator app/), "123456");
    await userEvent.click(button);
    expect(visit(visits)).toMatchObject({ url: "/admin/account/security/two-step", method: "post", data: { password: "pw", otp: "123456" } });
  });

  it("leads to the account's address where the site sends mail", () => {
    const { unmount } = renderPage(AccountSecurity, props());
    expect(screen.queryByRole("heading", { name: "Your email address" })).not.toBeInTheDocument();
    unmount();
    renderPage(AccountSecurity, props({ address: { href: "/account/address", email: "ann@example.com", confirmed: false } }));
    expect(screen.getByText("ann@example.com")).toBeInTheDocument();
    expect(screen.getByText("not confirmed")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Confirm or change your address" })).toHaveAttribute("href", "/account/address");
  });

  it("shows when the role requires it", () => {
    renderPage(AccountSecurity, props({}, { required: true }));
    expect(screen.getByText("Required by your role")).toBeInTheDocument();
  });

  it("confirms a new authenticator with a code and the password, or cancels the setup", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props({ enrolment: enrolment() }, ENROLLED), { errors: { otp: "This code is not valid." } });
    expect(screen.queryByRole("form", { name: "Set up an authenticator" })).not.toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Replace the authenticator" })).not.toBeInTheDocument();
    const confirm = screen.getByRole("form", { name: "Confirm the authenticator" });
    const code = within(confirm).getByRole("textbox", { name: /Code/ });
    expect(code).toHaveAccessibleDescription(/This code is not valid\./);
    await userEvent.type(code, "111222");
    const turnOn = within(confirm).getByRole("button", { name: "Turn on" });
    expect(turnOn).toBeDisabled();
    await userEvent.type(within(confirm).getByLabelText(/Your current password/), "pw");
    await userEvent.click(turnOn);
    expect(visit(visits)).toMatchObject({ url: "/admin/account/security/two-step/confirm", method: "post", data: { otp: "111222", password: "pw" } });
    // Inertia's own form helpers go through `router.post`, so spy on it only now.
    const post = vi.spyOn(router, "post").mockImplementation(() => undefined);
    await userEvent.click(screen.getByRole("button", { name: "Cancel setup" }));
    expect(post).toHaveBeenCalledWith("/admin/account/security/two-step/cancel");
  });

  it("never shows the key again: a setup in progress only asks for its code", () => {
    renderPage(AccountSecurity, props({}, { setup_in_progress: true }));
    expect(screen.getByText("A new authenticator is being set up")).toBeInTheDocument();
    expect(screen.queryByLabelText("Setup key")).not.toBeInTheDocument();
    expect(screen.queryByRole("img", { name: /QR code/ })).not.toBeInTheDocument();
    expect(screen.getByRole("form", { name: "Confirm the authenticator" })).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Set up an authenticator" })).not.toBeInTheDocument();
  });

  it("shows new recovery codes once", () => {
    renderPage(AccountSecurity, props({ recovery_codes: ["AAAA-BBBB-CCCC-DDDD"] }, ENROLLED));
    expect(screen.getByRole("list", { name: "Recovery codes" })).toHaveTextContent("AAAA-BBBB-CCCC-DDDD");
  });

  it("makes new recovery codes only after the password and a confirmation", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props({}, ENROLLED), { errors: { password: "That password is not right." } });
    const form = screen.getByRole("form", { name: "Make new recovery codes" });
    expect(within(form).getByLabelText(/Your current password/)).toHaveAccessibleDescription(/That password is not right\./);
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    await userEvent.type(within(form).getByLabelText(/Code from your authenticator app/), "RC");
    await userEvent.click(within(form).getByRole("button", { name: "Make new codes" }));
    expect(visits).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Make new recovery codes?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(form).getByRole("button", { name: "Make new codes" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Make new codes" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/security/recovery-codes", method: "post", data: { password: "pw", otp: "RC" } });
  });

  it("removes the authenticator after the password and a confirmation", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props({}, ENROLLED));
    const form = screen.getByRole("form", { name: "Remove the authenticator" });
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    await userEvent.type(within(form).getByLabelText(/Code from your authenticator app/), "654321");
    await userEvent.click(within(form).getByRole("button", { name: "Remove authenticator" }));
    const dialog = screen.getByRole("dialog", { name: "Remove the authenticator?" });
    expect(dialog).toHaveTextContent("Signing in will need only your password");
    await userEvent.click(within(dialog).getByRole("button", { name: "Remove authenticator" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/security/two-step", method: "delete", data: { password: "pw", otp: "654321" } });
  });

  it("offers no removal while a role requires an authenticator", () => {
    renderPage(AccountSecurity, props({}, { ...ENROLLED, required: true }));
    expect(screen.getByText("Required by your role")).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Remove the authenticator" })).not.toBeInTheDocument();
    expect(screen.getByRole("form", { name: "Replace the authenticator" })).toBeInTheDocument();
  });
});

describe("Auth/Security", () => {
  it("is the same page, whose forms go to the site and not to the administration", async () => {
    const visits = spyVisits();
    renderPage(OwnSecurity, props());
    expect(document.title).toBe("Sign-in security");
    const form = screen.getByRole("form", { name: "Set up an authenticator" });
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    await userEvent.click(within(form).getByRole("button", { name: "Set up authenticator" }));
    expect(visit(visits)).toMatchObject({ url: "/account/security/two-step", method: "post", data: { password: "pw" } });
    expect(screen.getByRole("link", { name: "Your account" })).toHaveAttribute("href", "/account");
  });
});

describe("the account's sessions", () => {
  const other = (key: string) => ({ key, signed_in_at: "2026-03-01T10:00:00Z", expires_at: "2026-03-01T12:00:00Z" });
  const sessions = (keys: string[], complete = true) => ({ here: { signed_in_at: null }, others: keys.map(other), complete });

  it("offers nothing to end when this browser is the only one", () => {
    renderPage(OwnSecurity, props());
    expect(screen.getByText("You are signed in nowhere else.")).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Sign out elsewhere" })).toBeNull();
  });

  it("ends every other one unless one is chosen, with the password and the code", async () => {
    const visits = spyVisits();
    renderPage(OwnSecurity, props({ sessions: sessions(["k1", "k2"]) }, ENROLLED));
    const form = screen.getByRole("form", { name: "Sign out elsewhere" });
    const choices = within(form).getAllByRole("radio");
    expect(choices).toHaveLength(3);
    expect(choices[0]).toBeChecked();
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    const button = within(form).getByRole("button", { name: "Sign out there" });
    expect(button).toBeDisabled();
    await userEvent.type(within(form).getByLabelText(/Code from your authenticator app/), "123456");
    await userEvent.click(button);
    expect(visit(visits)).toMatchObject({ url: "/account/security/sessions", method: "post", data: { session: "all", password: "pw", otp: "123456" } });
  });

  it("ends the one that is chosen", async () => {
    const visits = spyVisits();
    renderPage(AccountSecurity, props({ sessions: sessions(["k1", "k2"]) }));
    const form = screen.getByRole("form", { name: "Sign out elsewhere" });
    await userEvent.click(within(form).getAllByRole("radio")[2] as HTMLElement);
    await userEvent.type(within(form).getByLabelText(/Your current password/), "pw");
    await userEvent.click(within(form).getByRole("button", { name: "Sign out there" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/security/sessions", data: { session: "k2", password: "pw" } });
  });

  it("says when there may be more than are shown", () => {
    renderPage(OwnSecurity, props({ sessions: sessions([], false) }));
    expect(screen.getByText(/may be signed in in more places/)).toBeInTheDocument();
    expect(screen.getByRole("form", { name: "Sign out elsewhere" })).toBeInTheDocument();
  });
});

describe("the account's links to previews", () => {
  const link = (id: string, title: string | null, by_token = false) => ({
    id,
    title,
    by_token,
    made_at: "2026-03-01T10:00:00Z",
    until: "2026-03-08T10:00:00Z",
    first_opened_at: null,
  });
  const HEADING = "Links to previews that you made";

  it("says nothing to whoever has none", () => {
    renderPage(OwnSecurity, props());
    expect(screen.queryByRole("heading", { name: HEADING })).toBeNull();
  });

  it("withdraws one after a question, without a password", async () => {
    const gone = vi.spyOn(router, "delete").mockImplementation(() => undefined);
    renderPage(OwnSecurity, props({ preview_links: { links: [link("a", "Plans"), link("b", null, true)], complete: false } }));
    expect(screen.getByRole("heading", { name: HEADING })).toBeInTheDocument();
    expect(screen.getByText(/You have more links than are listed here/)).toBeInTheDocument();
    expect(screen.getByRole("rowheader", { name: /An item that you can no longer open.*, with an API token/ })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Withdraw the link to .*Plans/ }));
    expect(gone).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Withdraw" }));
    expect(gone).toHaveBeenCalledWith("/account/security/preview-links/a", { preserveScroll: true });
  });

  it("withdraws all of them", async () => {
    const gone = vi.spyOn(router, "delete").mockImplementation(() => undefined);
    renderPage(AccountSecurity, props({ preview_links: { links: [link("a", "Plans"), link("b", "Prices")], complete: true } }));
    await userEvent.click(screen.getByRole("button", { name: "Withdraw all my links" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Withdraw all my links" }));
    expect(gone).toHaveBeenCalledWith("/admin/account/security/preview-links", { preserveScroll: true });
  });
});
