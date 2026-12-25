import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { MailIndexProps } from "../../../types/contract";
import MailIndex from "./Index";

function props(overrides: Partial<MailIndexProps> = {}): MailIndexProps {
  return {
    transport: { kind: "smtp", configured: true, host: "smtp.example.com", port: 587, tls: "start_tls", from: "Site <no-reply@example.com>" },
    accounts: { registration: true, password_reset: true },
    queue: { queue: "mail", pending: 2, running: 1, dead: 4 },
    senders: [
      { address: "sales@example.com", added_at: "2026-01-01T00:00:00Z", confirmed_at: "2026-01-02T00:00:00Z" },
      { address: "new@example.com", added_at: "2026-01-01T00:00:00Z", confirmed_at: null },
    ],
    suppressions: [{ address: "bounced@example.com", reason: "bounce", created_at: "2026-01-01T00:00:00Z" }],
    paging: { offset: 0, page_size: 100, more: false },
    ...overrides,
  };
}

describe("Admin/Mail/Index", () => {
  it("shows the transport, the account pages and the queue", () => {
    renderPage(MailIndex, props());
    expect(document.title).toBe("Mail");
    expect(screen.getByText("SMTP")).toBeInTheDocument();
    expect(screen.getByText("smtp.example.com:587 (start_tls)")).toBeInTheDocument();
    expect(screen.getByText("Site <no-reply@example.com>")).toBeInTheDocument();
    expect(screen.getByText("Open")).toBeInTheDocument();
    expect(screen.getByText("On")).toBeInTheDocument();
    expect(screen.getByText("Waiting to be sent").nextSibling).toHaveTextContent("3");
    expect(screen.getByRole("link", { name: "Show on the jobs page" })).toHaveAttribute("href", "/admin/jobs?queue=mail&state=dead");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("warns that the log transport sends nothing", () => {
    renderPage(
      MailIndex,
      props({
        transport: { kind: "log", configured: false, host: null, port: null, tls: null, from: "x@example.com" },
        accounts: { registration: false, password_reset: false },
        suppressions: [],
      }),
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Mail is not being sent");
    expect(screen.getByText("Log only (nothing is sent)")).toBeInTheDocument();
    expect(screen.getByText("Closed")).toBeInTheDocument();
    expect(screen.getByText("Off")).toBeInTheDocument();
    expect(screen.getByText("No address is suppressed.")).toBeInTheDocument();
    expect(screen.queryByText("Server")).not.toBeInTheDocument();
  });

  it("adds and removes senders, and says what they need", async () => {
    const visits = spyVisits();
    renderPage(MailIndex, props(), { errors: { sender: "It is confirmed already." } });
    expect(screen.getByText(/SPF and DKIM/)).toHaveTextContent("Corlith cannot check it");
    expect(screen.getByRole("row", { name: /new@example.com/ })).toHaveTextContent("Waiting");
    const field = screen.getByLabelText("New sender address");
    expect(field).toHaveAccessibleDescription("It is confirmed already.");
    await userEvent.type(field, "info@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Send the link" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/mail/senders", method: "post", data: { sender: "info@example.com" } });
    await userEvent.click(screen.getByRole("button", { name: "Remove sales@example.com" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
    expect(visit(visits, 1)).toMatchObject({ url: "/admin/mail/senders/remove", data: { sender: "sales@example.com" } });
  });

  it("adds a suppression and shows its error", async () => {
    const visits = spyVisits();
    renderPage(MailIndex, props(), { errors: { email: "the address is not a valid email address" } });
    expect(screen.getByLabelText("Address to stop mail to")).toHaveAccessibleDescription("the address is not a valid email address");
    await userEvent.type(screen.getByLabelText("Address to stop mail to"), "x@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Suppress" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/mail/suppress", method: "post", data: { email: "x@example.com" } });
    sent.options.onSuccess?.({} as never);
  });

  it("removes a suppression after confirmation", async () => {
    const visits = spyVisits();
    renderPage(MailIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Allow again: mail to bounced@example.com" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Allow again" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/mail/unsuppress", method: "post", data: { email: "bounced@example.com" } });
  });

  it("pages through a long list", () => {
    renderPage(MailIndex, props({ paging: { offset: 100, page_size: 100, more: true } }));
    expect(screen.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/admin/mail");
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/mail?offset=200");
  });
});
