import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { enrolment } from "../test/fixtures";
import { renderPage, spyVisits, visit } from "../test/harness";
import { EnrolmentPanel, groupSecret } from "./EnrolmentPanel";
import { QrCode, qrPath } from "./QrCode";
import { RecoveryCodes } from "./RecoveryCodes";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("QrCode", () => {
  it("draws only the dark modules, with a four-module quiet zone", () => {
    const { container } = render(<QrCode modules={["101", "010", "111"]} />);
    const svg = screen.getByRole("img", { name: "QR code for your authenticator app" });
    expect(svg).toHaveAttribute("viewBox", "0 0 11 11");
    expect(svg).toHaveAttribute("shape-rendering", "crispEdges");
    const path = container.querySelector("path");
    expect(path).toHaveAttribute("d", "M4 4h1v1h-1zM6 4h1v1h-1zM5 5h1v1h-1zM4 6h3v1h-3z");
    expect(path).toHaveAttribute("fill", "#000000");
    expect(container.querySelector("rect")).toHaveAttribute("fill", "#ffffff");
  });

  it("uses no style attribute, style element or external reference", () => {
    const { container } = render(<QrCode modules={["11", "11"]} label="Scan me" />);
    expect(screen.getByRole("img", { name: "Scan me" })).toBeInTheDocument();
    expect(container.querySelector("[style]")).toBeNull();
    expect(container.querySelector("style, image, use, foreignObject")).toBeNull();
  });

  it("has no dark modules to draw in an empty symbol", () => {
    expect(qrPath([])).toBe("");
    expect(qrPath(["000"])).toBe("");
    const { container } = render(<QrCode modules={[]} />);
    expect(container.querySelector("svg")).toHaveAttribute("viewBox", "0 0 8 8");
  });
});

describe("RecoveryCodes", () => {
  it("lists the codes with a warning, and copies them all", async () => {
    const write = vi.fn<(text: string) => Promise<void>>(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    render(<RecoveryCodes codes={["AAAA-BBBB-CCCC-DDDD", "EEEE-FFFF-GGGG-HHHH"]} />);
    expect(screen.getByText(/shown only this once/)).toBeInTheDocument();
    expect(screen.getByText(/Each works once/)).toBeInTheDocument();
    const list = screen.getByRole("list", { name: "Recovery codes" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    expect(within(list).getByText("EEEE-FFFF-GGGG-HHHH").tagName).toBe("CODE");
    await act(async () => {
      await userEvent.click(screen.getByRole("button", { name: "Copy all" }));
    });
    expect(write).toHaveBeenCalledWith("AAAA-BBBB-CCCC-DDDD\nEEEE-FFFF-GGGG-HHHH");
    expect(screen.getByRole("button", { name: "Copied" })).toBeInTheDocument();
  });
});

describe("EnrolmentPanel", () => {
  it("groups the secret in fours", () => {
    expect(groupSecret("ABCDEFGHIJ")).toBe("ABCD EFGH IJ");
    expect(groupSecret("ABCDEFGH")).toBe("ABCD EFGH");
    expect(groupSecret("")).toBe("");
  });

  it("shows the QR code and the secret, and posts the code", async () => {
    const visits = spyVisits();
    renderPage(EnrolmentPanel, { enrolment: enrolment(), action: "/somewhere", submitLabel: "Turn on", actions: <span>extra</span> });
    expect(screen.getByRole("img", { name: /QR code/ })).toBeInTheDocument();
    expect(screen.getByLabelText("Setup key")).toHaveTextContent("JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP");
    expect(screen.getByText("extra")).toBeInTheDocument();
    const code = screen.getByRole("textbox", { name: /Code/ });
    expect(code).toHaveAttribute("autocomplete", "one-time-code");
    const submit = screen.getByRole("button", { name: "Turn on" });
    expect(submit).toBeDisabled();
    await userEvent.type(code, "123456");
    await userEvent.click(submit);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/somewhere", method: "post", data: { otp: "123456" } });
    expect(sent.options.preserveState).toBe("errors");
    await act(async () => {
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(code).toHaveValue("");
  });

  it("shows the server's error beside the code", () => {
    renderPage(
      EnrolmentPanel,
      { enrolment: enrolment(), action: "/somewhere", submitLabel: "Turn on" },
      { errors: { otp: "This code is not valid." } },
    );
    expect(screen.getByRole("textbox", { name: /Code/ })).toHaveAccessibleDescription(/This code is not valid\./);
  });
});
