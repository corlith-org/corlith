import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AuditEntry, AuditIndexProps } from "../../../types/contract";
import AuditIndex from "./Index";

const entry: AuditEntry = {
  id: "a1",
  at: "2026-12-11T10:00:00Z",
  source: "admin",
  actor_kind: "user",
  actor_id: "u1",
  actor_name: "root",
  action: "user.update",
  target_kind: "user",
  target: "bob (u2)",
  summary: { before: { email: "bob@example.com" }, after: { email: "robert@example.com" } },
  redacted: false,
  seq: 7,
  ip: "203.0.113.9",
  session: "0123456789abcdef",
};

function props(overrides: Partial<AuditIndexProps> = {}): AuditIndexProps {
  return {
    entries: { items: [entry], total: 1, limit: 50, offset: 0 },
    filters: { action: "", source: "", q: "" },
    actions: ["user.", "role.", "config."],
    sources: ["admin", "cli", "import", "system", "self-service", "plugin"],
    chain: { intact: true, problem: null, records: 7, unchained: 0, head_seq: 7, head_hash: "ab".repeat(32) },
    ...overrides,
  };
}

describe("Admin/Audit/Index", () => {
  it("shows where each change came from and that the chain is intact", () => {
    renderPage(AuditIndex, props());
    expect(screen.getByText("The audit log is intact")).toBeInTheDocument();
    expect(screen.getByText(/203\.0\.113\.9/)).toBeInTheDocument();
    expect(screen.getByText("0123456789abcdef")).toBeInTheDocument();
  });

  it("warns when the chain was tampered with", () => {
    renderPage(
      AuditIndex,
      props({
        chain: { intact: false, problem: "record 3 was changed", records: 2, unchained: 0, head_seq: 2, head_hash: null },
      }),
    );
    expect(screen.getByRole("alert")).toHaveTextContent("record 3 was changed");
  });

  it("lists recorded changes with who, where from, what and the details", async () => {
    renderPage(AuditIndex, props());
    expect(document.title).toBe("Audit log");
    expect(screen.getByRole("rowheader")).toBeInTheDocument();
    expect(screen.getByText("root")).toBeInTheDocument();
    expect(screen.getByText("user.update")).toBeInTheDocument();
    expect(screen.getByText("bob (u2)")).toBeInTheDocument();
    await userEvent.click(screen.getByText("Show"));
    expect(screen.getByText(/robert@example\.com/)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Reset" })).not.toBeInTheDocument();
  });

  it("marks a record hidden from the reader, unlike one recorded without a target", () => {
    const hidden: AuditEntry = {
      ...entry,
      id: "a2",
      action: "redirect.create",
      target_kind: "redirect",
      target: "",
      summary: null,
      redacted: true,
    };
    const untargeted: AuditEntry = { ...entry, id: "a3", action: "config.import", target: "", redacted: false };
    renderPage(AuditIndex, props({ entries: { items: [hidden, untargeted], total: 2, limit: 50, offset: 0 } }));
    expect(screen.getByText("Hidden")).toBeInTheDocument();
    expect(screen.getByText("Hidden from you: it may name addresses you do not administer.")).toBeInTheDocument();
    // The record recorded without a target still offers its details; the hidden one does not.
    expect(screen.getAllByText("Show")).toHaveLength(1);
  });

  it("filters by change, source and text, and resets", async () => {
    const visits = spyVisits();
    renderPage(AuditIndex, props());
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Change" }), "role.");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Made from" }), "cli");
    await userEvent.type(screen.getByRole("searchbox", { name: "Who or what" }), "editor");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/audit?action=role.&source=cli&q=editor", method: "get" });
  });

  it("shows the empty states", () => {
    const { unmount } = renderPage(AuditIndex, props({ entries: { items: [], total: 0, limit: 50, offset: 0 } }));
    expect(screen.getByText("No changes recorded yet.")).toBeInTheDocument();
    unmount();
    renderPage(
      AuditIndex,
      props({ entries: { items: [], total: 0, limit: 50, offset: 0 }, filters: { action: "user.", source: "", q: "" } }),
    );
    expect(screen.getByText("No recorded change matches these filters.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/audit");
  });
});
