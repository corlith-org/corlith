import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AuditShowProps } from "../../../types/contract";
import AuditShow from "./Show";

function props(undo: Partial<AuditShowProps["undo"]> = {}): AuditShowProps {
  return {
    record: {
      id: "a1",
      at: "2026-12-11T10:00:00Z",
      source: "admin",
      actor_kind: "user",
      actor_id: "u1",
      actor_name: "root",
      action: "role.grants",
      target_kind: "role",
      target: "editor",
      summary: { granted: ["a.b"], revoked: [] },
      redacted: false,
      seq: 7,
      ip: null,
      session: null,
    },
    undo: { possible: true, ready: true, problem: null, now: ["a.b"], then: [], translations: [], left: [], ...undo },
  };
}

describe("Admin/Audit/Show", () => {
  it("shows what undoing would change and undoes after a confirmation", async () => {
    const visits = spyVisits();
    renderPage(AuditShow, props());
    expect(screen.getByRole("heading", { name: "After undoing" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Undo" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Undo" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/audit/a1/undo", method: "post" });
  });

  it("says which translations come back and which do not", () => {
    renderPage(AuditShow, props({ translations: ["fr", "pt-BR"], left: ["The translation into de does not come back: no."] }));
    expect(screen.getByText("The translations come back with it: fr, pt-BR")).toBeInTheDocument();
    expect(screen.getByText("The translation into de does not come back: no.")).toBeInTheDocument();
  });

  it("says what is in the way, or why it cannot be undone, and offers nothing", () => {
    const { unmount } = renderPage(AuditShow, props({ ready: false, problem: "Changed again." }));
    expect(screen.getByText("Something is in the way")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    unmount();
    renderPage(AuditShow, props({ possible: false, ready: false, problem: "Not kept.", now: null, then: null }));
    expect(screen.getByText("This cannot be undone here")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Now" })).not.toBeInTheDocument();
  });
});
