import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { router } from "@inertiajs/react";
import { enrolment } from "../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../test/harness";
import TwoStep from "./TwoStep";
import TwoStepCodes from "./TwoStepCodes";
import TwoStepSetup from "./TwoStepSetup";

describe("Auth/TwoStep", () => {
  it("asks for a code and posts it", async () => {
    const visits = spyVisits();
    renderPage(TwoStep, {}, { errors: { otp: "This code is not valid." } });
    expect(document.title).toBe("Two-step sign-in");
    const code = screen.getByRole("textbox", { name: /Code/ });
    expect(code).toHaveAccessibleDescription(
      "The six-digit code from your authenticator app, or one of your recovery codes. This code is not valid.",
    );
    expect(code).toHaveAttribute("autocomplete", "one-time-code");
    expect(code).toHaveAttribute("inputmode", "text");
    await userEvent.type(code, "ABCD-2345");
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/login/two-step", method: "post", data: { otp: "ABCD-2345" } });
    await act(async () => {
      sent.options.onError?.({});
      await Promise.resolve();
    });
    expect(code).toHaveValue("");
  });

  it("starts over by posting the cancel", async () => {
    const post = vi.spyOn(router, "post").mockImplementation(() => undefined);
    renderPage(TwoStep, {});
    await userEvent.click(screen.getByRole("button", { name: "Cancel and start over" }));
    expect(post).toHaveBeenCalledWith("/login/two-step/cancel");
  });
});

describe("Auth/TwoStepSetup", () => {
  it("asks for the mailed enrolment code first, and shows no key", async () => {
    const visits = spyVisits();
    renderPage(TwoStepSetup, { stage: "proof", mailed: true, enrolment: null }, { errors: { otp: "This code is not valid." } });
    expect(screen.queryByRole("img", { name: /QR code/ })).not.toBeInTheDocument();
    const field = screen.getByRole("textbox", { name: /Enrolment code/ });
    expect(field).toHaveAccessibleDescription(/We sent a code to your email address\..*This code is not valid\./);
    await userEvent.type(field, "abcd-efgh");
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/login/two-step/setup", method: "post", data: { otp: "abcd-efgh" } });
    await act(async () => {
      sent.options.onError?.({});
      await Promise.resolve();
    });
    expect(field).toHaveValue("");
  });

  it("asks for an administrator's code when none was mailed", () => {
    renderPage(TwoStepSetup, { stage: "proof", mailed: false, enrolment: null });
    expect(screen.getByRole("textbox", { name: /Enrolment code/ })).toHaveAccessibleDescription(/Ask an administrator/);
  });

  it("asks only for the code once the key was shown", () => {
    renderPage(TwoStepSetup, { stage: "setup", mailed: false, enrolment: null });
    expect(screen.queryByLabelText("Setup key")).not.toBeInTheDocument();
    expect(screen.getByText("A new authenticator is being set up")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Turn on and sign in" })).toBeInTheDocument();
  });

  it("explains the requirement and posts the confirming code", async () => {
    const visits = spyVisits();
    renderPage(TwoStepSetup, { stage: "setup", mailed: true, enrolment: enrolment() });
    expect(document.title).toBe("Set up two-step sign-in");
    expect(screen.getByText(/requires two-step sign-in for your account/)).toBeInTheDocument();
    expect(screen.getByRole("img", { name: /QR code/ })).toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: /Code/ }), "654321");
    await userEvent.click(screen.getByRole("button", { name: "Turn on and sign in" }));
    expect(visit(visits)).toMatchObject({ url: "/login/two-step/setup", method: "post", data: { otp: "654321" } });
  });

  it("can start over", async () => {
    const post = vi.spyOn(router, "post").mockImplementation(() => undefined);
    renderPage(TwoStepSetup, { stage: "setup", mailed: false, enrolment: enrolment() });
    await userEvent.click(screen.getByRole("button", { name: "Cancel and start over" }));
    expect(post).toHaveBeenCalledWith("/login/two-step/cancel");
  });
});

describe("Auth/TwoStepCodes", () => {
  it("shows the codes once and links on", () => {
    renderPage(TwoStepCodes, { recovery_codes: ["AAAA-BBBB-CCCC-DDDD"], continue_url: "/admin" });
    expect(document.title).toBe("Two-step sign-in is on");
    expect(screen.getByText("AAAA-BBBB-CCCC-DDDD")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy all" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Continue" })).toHaveAttribute("href", "/admin");
  });
});
