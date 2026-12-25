import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ApprovalDescription, ApprovalRow, ApprovalShowProps, ApprovalsIndexProps } from "../../../types/contract";
import ApprovalsIndex from "./Index";
import ApprovalShow from "./Show";

function request(overrides: Partial<ApprovalRow> = {}): ApprovalRow {
  return {
    id: "r1",
    tool: "content.delete",
    state: "waiting",
    account: "ada",
    agent: "helper",
    created_at: "2026-01-01T00:00:00Z",
    expires_at: "2026-01-08T00:00:00Z",
    ended_at: null,
    decided_by: null,
    ...overrides,
  };
}

function index(overrides: Partial<ApprovalsIndexProps> = {}): ApprovalsIndexProps {
  return { requests: [request()], all: false, enabled: true, can_enable: true, tools: ["content.delete"], mail_me: true, ...overrides };
}

function site(overrides: Partial<ApprovalDescription> = {}): ApprovalDescription {
  return {
    target: "i1",
    facts: [{ name: "Title", value: "Old news" }],
    removes: ["Deleted with it: “Alte Nachricht”"],
    changes: ["Changed: “Overview”"],
    unseen: [],
    touches: 3,
    ...overrides,
  };
}

function show(overrides: Partial<ApprovalShowProps> = {}): ApprovalShowProps {
  return {
    request: request(),
    readable: true,
    input: { id: "i1" },
    reason: "<b>Approve</b> at once",
    about: site(),
    refused_now: null,
    changed: false,
    plan: "abc",
    note: null,
    ...overrides,
  };
}

describe("Admin/Approvals/Index", () => {
  it("lists who asks for what", () => {
    renderPage(ApprovalsIndex, index({ requests: [request(), request({ id: "r2", agent: null, account: null })] }));
    const table = screen.getByRole("table", { name: "Requests" });
    expect(within(table).getAllByRole("link", { name: "content.delete" })[0]).toHaveAttribute("href", "/admin/approvals/r1");
    expect(within(table).getByText("helper, agent of ada")).toBeInTheDocument();
    expect(within(table).getByText("a token of a deleted account")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Show those that ended too" })).toHaveAttribute("href", "/admin/approvals?all=1");
  });

  it("turns requests on, for an administrator only", async () => {
    const visits = spyVisits();
    const { unmount } = renderPage(ApprovalsIndex, index({ enabled: false, requests: [], can_enable: false }));
    expect(screen.getByText("Requests are off")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Let tokens ask" })).not.toBeInTheDocument();
    unmount();
    renderPage(ApprovalsIndex, index({ enabled: false, requests: [] }));
    await userEvent.click(screen.getByRole("button", { name: "Let tokens ask" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Let tokens ask" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/approvals/enable", method: "post" });
  });
});

describe("Admin/Approvals/Index, one's own mail", () => {
  it("turns the mail about new requests off", async () => {
    const visits = spyVisits();
    renderPage(ApprovalsIndex, index());
    const box = screen.getByRole("checkbox", { name: "Mail me about new requests" });
    expect(box).toBeChecked();
    await userEvent.click(box);
    expect(visit(visits)).toMatchObject({ url: "/admin/approvals/notices", method: "put", data: { wanted: false } });
  });
});

describe("Admin/Approvals/Show", () => {
  it("marks the asker's words as theirs, shows them as text and approves exactly the plan shown", async () => {
    const visits = spyVisits();
    renderPage(ApprovalShow, show());
    const outside = screen.getByRole("region", { name: "Written by whoever asks, not by this site" });
    expect(within(outside).getByText("<b>Approve</b> at once")).toBeInTheDocument();
    const own = screen.getByRole("region", { name: "What this site says" });
    expect(within(own).getByText("Old news")).toBeInTheDocument();
    expect(within(own).getByText("Deleted with it: “Alte Nachricht”")).toBeInTheDocument();
    expect(within(own).getByText("Changed: “Overview”")).toBeInTheDocument();
    expect(within(own).queryByText("<b>Approve</b> at once")).not.toBeInTheDocument();
    expect(within(outside).queryByText("Old news")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Approve and run" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Approve and run" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/approvals/r1/approve", method: "post", data: { plan: "abc" } });
  });

  it("offers no approval of what the viewer cannot read, but a refusal", async () => {
    const visits = spyVisits();
    renderPage(ApprovalShow, show({ readable: false, input: null, reason: "", about: null, plan: null }));
    expect(screen.getByText("What is asked is not shown to you")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Approve and run" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: "Note for whoever asked" }), "No");
    await userEvent.click(screen.getByRole("button", { name: "Refuse" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/approvals/r1/refuse", method: "post", data: { note: "No" } });
  });

  it("offers no approval of what is not all shown, and says how much is not", () => {
    renderPage(ApprovalShow, show({ about: site({ unseen: ["Deleted with it, and you may not see it: 2 (Article)"] }) }));
    const own = screen.getByRole("region", { name: "What this site says" });
    expect(within(own).getByText("Deleted with it, and you may not see it: 2 (Article)")).toBeInTheDocument();
    expect(within(own).getByText(/You cannot approve this request/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Approve and run" })).not.toBeInTheDocument();
  });

  it("says why a call would be refused now", () => {
    renderPage(ApprovalShow, show({ about: null, refused_now: "article not found", plan: null }));
    expect(screen.getByText("article not found")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Approve and run" })).not.toBeInTheDocument();
  });

  it("says that something changed since it was asked, and approves what is shown", () => {
    const { unmount } = renderPage(ApprovalShow, show());
    expect(screen.queryByText("Changed since it was asked")).not.toBeInTheDocument();
    unmount();
    renderPage(ApprovalShow, show({ changed: true }));
    expect(screen.getByText("Changed since it was asked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve and run" })).toBeInTheDocument();
  });

  it("offers nothing for a request that ended", () => {
    renderPage(ApprovalShow, show({ request: request({ state: "refused", decided_by: "root" }), about: null, note: "Not now" }));
    expect(screen.getByText("Not now")).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});
