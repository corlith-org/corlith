import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { RedirectRow, RedirectsIndexProps } from "../../../types/contract";
import RedirectsIndex from "./Index";

function row(overrides: Partial<RedirectRow> = {}): RedirectRow {
  return {
    id: "r1",
    source: "/old",
    target: "/new",
    target_kind: "path",
    status: 301,
    automatic: false,
    hits: 12,
    last_used_at: "2026-01-02T03:04:05Z",
    created_at: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

function props(overrides: Partial<RedirectsIndexProps> = {}): RedirectsIndexProps {
  return {
    redirects: {
      items: [row(), row({ id: "r2", source: "/auto", target: "https://example.org/", target_kind: "url", status: 302, automatic: true, hits: 0, last_used_at: null })],
      total: 2,
      limit: 50,
      offset: 0,
    },
    filters: { q: "" },
    statuses: [301, 302, 307, 308],
    can_external: true,
    ...overrides,
  };
}

describe("Admin/Redirects/Index", () => {
  it("lists redirects with origin, hits and last use", () => {
    renderPage(RedirectsIndex, props());
    expect(document.title).toBe("Redirects");
    const table = screen.getByRole("table", { name: "Redirects" });
    expect(within(table).getByText("/old")).toBeInTheDocument();
    expect(within(table).getByText("https://example.org/")).toBeInTheDocument();
    expect(within(table).getByText("Automatic")).toBeInTheDocument();
    expect(within(table).getByText("By hand")).toBeInTheDocument();
    expect(within(table).getByText("12")).toBeInTheDocument();
    expect(within(table).getByText("Never")).toBeInTheDocument();
    expect(within(table).getByText("url")).toBeInTheDocument();
    expect(within(screen.getByRole("navigation", { name: "Addresses" })).getByRole("link", { name: "Redirects" })).toHaveAttribute("aria-current", "page");
  });

  it("creates a redirect with status 301 by default", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props());
    const form = screen.getByRole("form", { name: "Add a redirect" });
    expect(within(form).getByRole("combobox", { name: "Status" })).toHaveValue("301");
    await userEvent.type(within(form).getByRole("textbox", { name: "Old address" }), "/a");
    await userEvent.type(within(form).getByRole("textbox", { name: "Goes to" }), "/b");
    await userEvent.selectOptions(within(form).getByRole("combobox", { name: "Status" }), "307");
    await userEvent.click(within(form).getByRole("button", { name: "Add redirect" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/redirects", method: "post", data: { source: "/a", target: "/b", status: 307 } });
    sent.options.onSuccess?.({} as never);
  });

  it("explains the restricted permission for other sites, and shows errors under the submitted form only", async () => {
    renderPage(RedirectsIndex, props({ can_external: false }), { errors: { target: "needs the restricted permission" } });
    const form = screen.getByRole("form", { name: "Add a redirect" });
    expect(within(form).getByRole("textbox", { name: "Goes to" })).toHaveAccessibleDescription(/restricted permission/);
    expect(screen.queryByText("needs the restricted permission")).not.toBeInTheDocument();
    spyVisits();
    await userEvent.type(within(form).getByRole("textbox", { name: "Old address" }), "/a");
    await userEvent.click(within(form).getByRole("button", { name: "Add redirect" }));
    expect(within(form).getByRole("textbox", { name: "Goes to" })).toHaveAccessibleDescription(/needs the restricted permission/);
  });

  it("allows other sites in the hint when the user may", () => {
    renderPage(RedirectsIndex, props());
    expect(screen.getByRole("textbox", { name: "Goes to" })).toHaveAccessibleDescription("A path on this site, or an http(s) address elsewhere.");
  });

  it("edits a redirect and cancels", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Edit the redirect from /old" }));
    const form = screen.getByRole("form", { name: "Edit the redirect from /old" });
    const target = within(form).getByRole("textbox", { name: "Goes to" });
    expect(target).toHaveValue("/new");
    await userEvent.clear(target);
    await userEvent.type(target, "/newer");
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/redirects/r1", method: "put", data: { source: "/old", target: "/newer", status: 301 } });
    await userEvent.click(within(form).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "Edit the redirect from /old" })).not.toBeInTheDocument();
  });

  it("closes the editor after a successful save", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Edit the redirect from /old" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    act(() => {
      sent.options.onSuccess?.({} as never);
    });
    expect(screen.queryByRole("form", { name: "Edit the redirect from /old" })).not.toBeInTheDocument();
  });

  it("deletes after confirmation", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Delete the redirect from /old" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/redirects/r1", method: "delete" });
  });

  it("prunes unused automatic redirects, 365 days by default", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props(), { errors: { unused_days: "must be between 1 and 3650" } });
    const days = screen.getByRole("spinbutton", { name: "Unused for at least (days)" });
    expect(days).toHaveValue(365);
    expect(days).toHaveAccessibleDescription(/must be between 1 and 3650/);
    await userEvent.clear(days);
    await userEvent.type(days, "90");
    await userEvent.click(screen.getByRole("button", { name: "Delete unused automatic redirects" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/redirects/prune", method: "post", data: { unused_days: 90 } });
  });

  it("searches, paginates and shows empty states", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props({ redirects: { items: [row()], total: 80, limit: 50, offset: 0 }, filters: { q: "old" } }));
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/redirects?q=old&offset=50");
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/redirects");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/redirects?q=old", method: "get" });
    renderPage(RedirectsIndex, props({ redirects: { items: [], total: 0, limit: 50, offset: 0 } }));
    expect(screen.getByText("No redirects yet.")).toBeInTheDocument();
    renderPage(RedirectsIndex, props({ redirects: { items: [], total: 0, limit: 50, offset: 0 }, filters: { q: "zz" } }));
    expect(screen.getByText("No redirect matches this search.")).toBeInTheDocument();
  });

  it("offers the first status when 301 is not allowed", async () => {
    const visits = spyVisits();
    renderPage(RedirectsIndex, props({ statuses: [302] }));
    await userEvent.type(screen.getByRole("textbox", { name: "Old address" }), "/a");
    await userEvent.type(screen.getAllByRole("textbox", { name: "Goes to" })[0] as HTMLElement, "/b");
    await userEvent.click(screen.getByRole("button", { name: "Add redirect" }));
    expect(visit(visits)).toMatchObject({ data: { status: 302 } });
  });
});
