import axe from "axe-core";
import { router } from "@inertiajs/react";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../test/harness";
import type { AddressPageProps } from "../../types/contract";
import Address from "./Address";
import ConfirmAddress from "./ConfirmAddress";

const TOKEN = "0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.0123456789abcdef";
const RULES = { rules: { region: { enabled: false }, "color-contrast": { enabled: false } } };

function props(overrides: Partial<AddressPageProps> = {}): AddressPageProps {
  return { email: "ann@example.com", confirmed: true, waiting: null, second_step: false, updates: { wanted: false, since: null }, ...overrides };
}

describe("Auth/Address", () => {
  it("changes a confirmed address with the password, which it forgets afterwards", async () => {
    const visits = spyVisits();
    const { container } = renderPage(Address, props());
    expect(document.title).toBe("Your email address");
    expect(screen.getByText("confirmed")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Send me the link" })).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/^Code/)).not.toBeInTheDocument();
    const form = screen.getByRole("form", { name: "Change your address" });
    await userEvent.type(within(form).getByLabelText(/New email address/), "new@example.com");
    const password = within(form).getByLabelText(/Your current password/);
    expect(password).toHaveAttribute("autocomplete", "current-password");
    await userEvent.type(password, "my password{Enter}");
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/account/address", method: "post", data: { email: "new@example.com", password: "my password" } });
    await act(async () => {
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(password).toHaveValue("");
    expect((await axe.run(container, RULES)).violations).toEqual([]);
  });

  it("asks for a code with an authenticator", async () => {
    const visits = spyVisits();
    renderPage(Address, props({ second_step: true }), { errors: { otp: "This code is not valid." } });
    const code = screen.getByLabelText(/^Code/);
    expect(code).toHaveAccessibleDescription(/This code is not valid\./);
    await userEvent.type(screen.getByLabelText(/New email address/), "new@example.com");
    await userEvent.type(screen.getByLabelText(/Your current password/), "pw");
    await userEvent.type(code, "123456{Enter}");
    expect(visit(visits)).toMatchObject({ data: { email: "new@example.com", password: "pw", otp: "123456" } });
  });

  it("sends the link to an address that is not confirmed, and shows what waits", async () => {
    const visits = spyVisits();
    const { container } = renderPage(Address, props({ confirmed: false, waiting: { address: "new@example.com", expires_at: "2026-03-01T10:00:00Z" } }));
    expect(screen.getByText("not confirmed")).toBeInTheDocument();
    expect(screen.getByText(/We were asked to confirm new@example\.com\./)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Send me the link" }));
    expect(visit(visits)).toMatchObject({ url: "/account/address/link", method: "post" });
    expect((await axe.run(container, RULES)).violations).toEqual([]);
  });

  it("asks for update emails, and withdraws that", async () => {
    const visits = spyVisits();
    const { unmount } = renderPage(Address, props());
    const box = { name: "Email me product updates and security updates" };
    expect(screen.getByRole("checkbox", box)).not.toBeChecked();
    expect(screen.queryByText(/You asked for them on/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", box));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/account/address/updates", method: "post", data: { updates_opt_in: true } });
    unmount();

    // It can be withdrawn whatever became of the address.
    visits.mockClear();
    renderPage(Address, props({ confirmed: false, updates: { wanted: true, since: "2026-03-01T10:00:00Z" } }));
    expect(screen.getByText(/You asked for them on/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", box));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ data: { updates_opt_in: false } });
  });

  it("does not ask for update emails to an address that is not confirmed", () => {
    renderPage(Address, props({ confirmed: false }));
    const box = screen.getByRole("checkbox", { name: "Email me product updates and security updates" });
    expect(box).toBeDisabled();
    expect(box).toHaveAccessibleDescription("Confirm your address first.");
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });
});

describe("Auth/ConfirmAddress", () => {
  it("uses the link up only when the button is pressed, and takes the token out of the address bar", async () => {
    const visits = spyVisits();
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    window.history.replaceState(window.history.state, "", `/account/address/confirm?token=${TOKEN}`);
    const { container } = renderPage(ConfirmAddress, { token: TOKEN, signed_in: true });
    await waitFor(() => {
      expect(replace).toHaveBeenCalledWith({ url: "/account/address/confirm", preserveState: true, preserveScroll: true });
    });
    window.history.replaceState(window.history.state, "", "/");
    expect(visits).not.toHaveBeenCalled();
    expect((await axe.run(container, RULES)).violations).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Confirm the address" }));
    expect(visit(visits)).toMatchObject({ url: "/account/address/confirm", method: "post", data: { token: TOKEN } });
  });

  it("says to sign in first, with nothing to press", () => {
    renderPage(ConfirmAddress, { token: TOKEN, signed_in: false });
    expect(screen.getByText(/then open the link in the message again/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Log in" })).toHaveAttribute("href", "/login");
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("shows the one message for any unusable link, and keeps the button for one that is busy", () => {
    const { unmount } = renderPage(ConfirmAddress, { token: TOKEN, signed_in: true }, { errors: { token: "is invalid or has expired" } });
    expect(screen.getByRole("alert")).toHaveTextContent("The link is invalid or has expired.");
    expect(screen.getByRole("link", { name: "Ask for a new one" })).toHaveAttribute("href", "/account/address");
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    unmount();
    renderPage(ConfirmAddress, { token: TOKEN, signed_in: true }, { errors: { token: "has been tried too many times; wait a while and try again" } });
    expect(screen.getByRole("button", { name: "Confirm the address" })).toBeInTheDocument();
  });
});
