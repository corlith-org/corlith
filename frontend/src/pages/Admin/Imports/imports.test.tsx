import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { router } from "@inertiajs/react";
import { forgetInterrupted, goOn, hasInterrupted } from "../../../lib/stepUp";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ImportCount, ImportRun, ImportShowProps } from "../../../types/contract";
import ImportsIndex from "./Index";
import ImportShow from "./Show";

const HOSTILE = "<img src=x onerror=alert(1)>";
const ID = "0190a000-0000-7000-8000-0000000000f1";

function count(overrides: Partial<ImportCount> = {}): ImportCount {
  return { found: 0, new: 0, updated: 0, unchanged: 0, used: 0, kept: 0, not_imported: 0, ...overrides };
}

function run(overrides: Partial<ImportRun> = {}): ImportRun {
  return {
    id: ID,
    state: "completed",
    works: false,
    source: "wordpress-export",
    site: "old.example",
    file: "export.xml",
    started_at: "2026-12-24T10:00:00Z",
    updated_at: "2026-12-24T10:05:00Z",
    counts: {
      "entries of type post": count({ found: 4, new: 3, not_imported: 1 }),
      "terms of category": count({ found: 2, new: 1, updated: 1 }),
    },
    ...overrides,
  };
}

function show(overrides: Partial<ImportShowProps> = {}): ImportShowProps {
  return {
    run: run(),
    messages: [
      { id: "m1", level: "not_imported", kind: "entry", foreign_id: "12", title: HOSTILE, message: "It has no title." },
      { id: "m2", level: "other", kind: "", foreign_id: "", title: "", message: "Comments are not brought." },
    ],
    filters: { level: "" },
    levels: ["not_imported", "changed", "note", "kept"],
    first: true,
    next: null,
    ...overrides,
  };
}

afterEach(() => {
  forgetInterrupted();
});

describe("Admin/Imports/Index", () => {
  it("lists the runs as text and says where one begins", () => {
    const { container } = renderPage(ImportsIndex, {
      runs: [run({ file: HOSTILE }), run({ id: "r2", state: "interrupted" }), run({ id: "r3", state: "newer" as ImportRun["state"] })],
    });
    expect(document.title).toBe("Imports");
    const table = within(screen.getByRole("table", { name: "Imports" }));
    expect(table.getByRole("link", { name: HOSTILE })).toHaveAttribute("href", `/admin/imports/${ID}`);
    expect(container.querySelector("img")).toBeNull();
    expect(table.getAllByText("4 new, 1 changed, 1 not imported")).toHaveLength(3);
    expect(table.getByText("completed")).toBeInTheDocument();
    expect(table.getByText("interrupted")).toBeInTheDocument();
    expect(table.getByText("newer")).toBeInTheDocument();
    expect(screen.getByText(/begins on the command line/)).toBeInTheDocument();
  });

  it("says when nothing was imported", () => {
    renderPage(ImportsIndex, { runs: [] });
    expect(screen.getByText("Nothing was imported yet.")).toBeInTheDocument();
  });
});

describe("Admin/Imports/Show", () => {
  it("shows the counts and the messages as text", () => {
    const { container } = renderPage(ImportShow, show());
    const counts = within(screen.getByRole("table", { name: "What it counted" }));
    expect(counts.getByRole("rowheader", { name: "entries of type post" })).toBeInTheDocument();
    const messages = within(screen.getByRole("table", { name: "Messages" }));
    expect(messages.getByRole("rowheader", { name: `entry 12 ${HOSTILE}` })).toBeInTheDocument();
    expect(messages.getByText("not imported")).toBeInTheDocument();
    expect(messages.getByRole("rowheader", { name: "the whole file" })).toBeInTheDocument();
    expect(messages.getByText("other")).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Pages of messages" })).not.toBeInTheDocument();
  });

  it("filters with a GET visit and keeps the filter in page links", async () => {
    const visits = spyVisits();
    renderPage(ImportShow, show({ filters: { level: "note" }, first: false, next: "m2" }));
    expect(screen.getByRole("link", { name: "First page" })).toHaveAttribute("href", `/admin/imports/${ID}?level=note`);
    expect(screen.getByRole("link", { name: "Next page" })).toHaveAttribute("href", `/admin/imports/${ID}?level=note&after=m2`);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Kind" }), "kept");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/imports/${ID}?level=kept`, method: "get" });
  });

  it("rolls back after a confirmation, and goes on once the account confirmed itself", async () => {
    const visits = spyVisits();
    renderPage(ImportShow, show());
    await userEvent.click(screen.getByRole("button", { name: "Roll back" }));
    expect(visits).not.toHaveBeenCalled();
    const dialog = within(screen.getByRole("dialog", { name: "Roll back the import of export.xml?" }));
    await userEvent.click(dialog.getByRole("button", { name: "Roll back" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: `/admin/imports/${ID}/rollback`, method: "post" });
    act(() => sent.options.onError?.({ run: "It works." }));
    expect(hasInterrupted()).toBe(false);
    act(() => sent.options.onError?.({ step_up: "Confirm it is you." }));
    expect(hasInterrupted()).toBe(true);
    act(goOn);
    expect(visits).toHaveBeenCalledTimes(2);
  });

  it("offers no rollback of what works or was rolled back", async () => {
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    const { unmount } = renderPage(ImportShow, show({ run: run({ state: "running", works: true }) }));
    expect(screen.queryByRole("button", { name: "Roll back" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Look again" }));
    expect(reload).toHaveBeenCalled();
    unmount();
    const done = renderPage(ImportShow, show({ run: run({ state: "rolled_back", counts: {} }), messages: [] }));
    expect(screen.queryByRole("button", { name: "Roll back" })).not.toBeInTheDocument();
    expect(screen.getByText("It counted nothing.")).toBeInTheDocument();
    expect(screen.getByText("No messages.")).toBeInTheDocument();
    done.unmount();
    renderPage(ImportShow, show({ run: run({ state: "interrupted" }) }));
    expect(screen.getByRole("alert")).toHaveTextContent(/no sign of life/);
    expect(screen.getByRole("button", { name: "Roll back" })).toBeInTheDocument();
  });
});
