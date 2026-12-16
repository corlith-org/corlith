import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { EventsIndexProps, StoredEvent } from "../../../types/contract";
import EventsIndex, { SHOWN_CHARS, eventUrl, shortened } from "./Index";
import EventShow from "./Show";

const HOSTILE = "<img src=x onerror=alert(1)>";

function stored(overrides: Partial<StoredEvent> = {}): StoredEvent {
  return {
    id: "0190a000-0000-7000-8000-0000000000e1",
    at: "2026-12-15T10:00:00Z",
    severity: "error",
    source: "mail",
    code: "job.dead",
    message: "A `mail.send` job failed for good.",
    detail: { job_type: "mail.send", error: "relay refused" },
    ...overrides,
  };
}

function props(overrides: Partial<EventsIndexProps> = {}): EventsIndexProps {
  return {
    events: { items: [stored(), stored({ id: "e2", severity: "warning", source: "plugin", code: "log", message: HOSTILE })], total: 120, limit: 50, offset: 0 },
    filters: { severity: "", source: "", since: "", q: "" },
    severities: ["info", "warning", "error"],
    sources: ["mail", "plugin"],
    ranges: ["1h", "24h", "7d", "30d", "other"],
    audit_url: "/admin/audit",
    ...overrides,
  };
}

describe("Admin/Events/Index", () => {
  it("lists events as text, links each and points to the audit log", () => {
    const { container } = renderPage(EventsIndex, props());
    expect(document.title).toBe("Events");
    expect(screen.getByRole("link", { name: "audit log" })).toHaveAttribute("href", "/admin/audit");
    expect(screen.getByText(/the audit log is the security record/)).toBeInTheDocument();
    const table = within(screen.getByRole("table", { name: "Events" }));
    expect(table.getByText("job.dead")).toBeInTheDocument();
    expect(table.getByText("error")).toBeInTheDocument();
    expect(table.getByText(HOSTILE)).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
    expect(table.getAllByRole("link")[0]).toHaveAttribute("href", eventUrl("0190a000-0000-7000-8000-0000000000e1"));
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/events?offset=50");
    expect(screen.queryByRole("link", { name: "Reset" })).not.toBeInTheDocument();
    expect(screen.getByRole("option", { name: "The last hour" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "other" })).toBeInTheDocument();
  });

  it("filters with a GET visit and keeps the filters in page links", async () => {
    const visits = spyVisits();
    renderPage(EventsIndex, props({ filters: { severity: "error", source: "", since: "", q: "relay" } }));
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/events");
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/events?severity=error&q=relay&offset=50");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Source" }), "plugin");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "When" }), "24h");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Severity" }), "warning");
    await userEvent.clear(screen.getByRole("searchbox", { name: "Text" }));
    await userEvent.type(screen.getByRole("searchbox", { name: "Text" }), "suspended");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/events?severity=warning&source=plugin&since=24h&q=suspended", method: "get" });
  });

  it("says when nothing was recorded, or nothing matches", () => {
    const { unmount } = renderPage(EventsIndex, props({ events: { items: [], total: 0, limit: 50, offset: 0 } }));
    expect(screen.getByText("No events recorded.")).toBeInTheDocument();
    unmount();
    renderPage(EventsIndex, props({ events: { items: [], total: 0, limit: 50, offset: 0 }, filters: { severity: "", source: "", since: "1h", q: "" } }));
    expect(screen.getByText("No event matches these filters.")).toBeInTheDocument();
  });

  it("shortens long messages in the table", () => {
    expect(shortened("short")).toBe("short");
    const long = "x".repeat(SHOWN_CHARS + 5);
    expect(shortened(long)).toBe(`${"x".repeat(SHOWN_CHARS)}…`);
  });
});

describe("Admin/Events/Show", () => {
  it("shows every field and detail as text, with links back and to the audit log", () => {
    const { container } = renderPage(EventShow, {
      event: stored({ message: HOSTILE, detail: { error: HOSTILE, queue: "mail" } }),
      audit_url: "/admin/audit",
    });
    expect(document.title).toBe("Event: job.dead");
    expect(screen.getByRole("link", { name: "All events" })).toHaveAttribute("href", "/admin/events");
    expect(screen.getByRole("link", { name: "Audit log" })).toHaveAttribute("href", "/admin/audit");
    expect(screen.getAllByText(HOSTILE)).toHaveLength(2);
    expect(screen.getByText("queue")).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
  });

  it("says when no details were recorded", () => {
    renderPage(EventShow, { event: stored({ detail: {}, severity: "info" }), audit_url: "/admin/audit" });
    expect(screen.getByText("No details were recorded.")).toBeInTheDocument();
    expect(screen.getByText("info")).toBeInTheDocument();
  });
});
