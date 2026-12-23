import { router } from "@inertiajs/react";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { entity, entryForm, subtype, summary, uploadRules } from "../test/fixtures";
import { renderPage, userAuth } from "../test/harness";
import ContentForm from "../pages/Admin/Content/Form";
import ContentIndex from "../pages/Admin/Content/Index";
import Dashboard from "../pages/Admin/Dashboard";
import type { PluginPart } from "../types/contract";

const PART: PluginPart = { plugin: "seo", plugin_name: "SEO", name: "check", title: "Search result" };
const DOCUMENT = { version: 1, title: "x", body: [{ type: "text", text: "Looks good" }] };

function answering(answers: Record<string, unknown>) {
  const fetched = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>((url) => {
    const found = Object.entries(answers).find(([path]) => url.endsWith(path));
    return Promise.resolve(
      new Response(JSON.stringify(found?.[1] ?? {}), {
        status: found === undefined ? 500 : 200,
        headers: { "Content-Type": "application/json" },
      }),
    );
  });
  vi.stubGlobal("fetch", fetched);
  return fetched;
}

function bodyOf(call: [string, RequestInit?] | undefined): unknown {
  const body = call?.[1]?.body;
  return typeof body === "string" ? JSON.parse(body) : undefined;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("parts of packages in the administration", () => {
  it("shows a panel, and takes a proposal over only when the person does", async () => {
    const fetched = answering({
      "/panels/check": { document: DOCUMENT, proposals: [{ field: "title", label: "Shorter title", value: "Short" }] },
    });
    renderPage(ContentForm, {
      subtype: subtype(),
      entity: entity({ title: "A long title" }),
      entry_form: entryForm(),
      terms: {},
      text_formats: [],
      media: {},
      upload: uploadRules(),
      panels: [PART],
    });
    const panel = await screen.findByRole("region", { name: "Search result" });
    expect(await within(panel).findByText("Looks good")).toBeInTheDocument();
    expect(within(panel).getByText("From the package SEO")).toBeInTheDocument();
    expect(bodyOf(fetched.mock.calls.find(([url]) => url.endsWith("/panels/check")))).toMatchObject({ title: "A long title" });
    const title = screen.getByRole("textbox", { name: /^Title/ });
    expect(title).toHaveValue("A long title");
    await userEvent.click(within(panel).getByRole("button", { name: "Use this: Shorter title" }));
    expect(title).toHaveValue("Short");
  });

  it("shows a card that says something, and nothing of one that does not", async () => {
    const empty = { version: 1, title: "x", body: [{ type: "heading", level: 2, text: "Nothing yet" }, { type: "section", children: [] }] };
    answering({ "/cards/check": { document: DOCUMENT }, "/cards/idle": { document: empty }, "/cards/bare": { document: { ...DOCUMENT, body: [] } } });
    const cards = [PART, { ...PART, name: "idle", title: "Idle" }, { ...PART, name: "bare", title: "Bare" }];
    renderPage(Dashboard, { stats: { content: 1, users: 1, plugins: 1 }, recent: [], warnings: [], cards });
    const card = await screen.findByRole("region", { name: "Search result" });
    expect(within(card).getByText("Looks good")).toBeInTheDocument();
    expect(within(card).getByText("From the package SEO")).toBeInTheDocument();
    expect(screen.queryByText("Idle")).not.toBeInTheDocument();
    expect(screen.queryByText("Bare")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Recently updated" })).toBeInTheDocument();
  });

  it("tells whoever looks after plugins of a card that failed, and nobody else", async () => {
    const props = { stats: { content: 1, users: 1, plugins: 1 }, recent: [], warnings: [], cards: [PART] };
    const asked = answering({});
    const { unmount } = renderPage(Dashboard, props);
    expect(await screen.findByRole("alert")).toHaveTextContent("SEO: Search result");
    expect(screen.queryByRole("heading", { name: "Search result" })).not.toBeInTheDocument();
    unmount();
    asked.mockClear();
    renderPage(Dashboard, props, { auth: userAuth(["admin.access", "plugin.seo.view"]) });
    await waitFor(() => {
      expect(asked).toHaveBeenCalled();
    });
    await new Promise((done) => setTimeout(done, 20));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByText(/Search result/)).not.toBeInTheDocument();
  });

  it("fills a column and runs an action with the chosen items after asking", async () => {
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    const row = summary();
    const fetched = answering({
      "/columns/score": { cells: { [row.id]: "87 points" } },
      "/actions/recheck": { done: [], failed: { [row.id]: "No text" }, message: "Checked" },
    });
    renderPage(ContentIndex, {
      entity_type: "content",
      subtypes: [subtype()],
      items: { items: [row], total: 1, limit: 25, offset: 0 },
      filters: { subtype: "", status: "", q: "" },
      columns: [{ ...PART, name: "score", title: "Score" }],
      actions: [{ ...PART, name: "recheck", title: "Check again", confirm: "Really?", bulk: true }],
    });
    expect(await screen.findByText("87 points")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: `Choose “${row.title}”` }));
    await userEvent.click(screen.getByRole("button", { name: "Check again: 1 item chosen" }));
    const dialog = screen.getAllByRole("dialog").find((one) => one.hasAttribute("open"));
    expect(dialog).toHaveTextContent("Really?");
    expect(fetched.mock.calls.some(([url]) => url.endsWith("/actions/recheck"))).toBe(false);
    const buttons = within(dialog as HTMLElement).getAllByRole("button");
    await userEvent.click(buttons.find((button) => button.textContent === "Check again") as HTMLElement);
    await waitFor(() => {
      expect(screen.getByText(/No text/)).toBeInTheDocument();
    });
    expect(bodyOf(fetched.mock.calls.find(([url]) => url.endsWith("/actions/recheck")))).toEqual({ entity_type: "content", ids: [row.id] });
    expect(reload).toHaveBeenCalledOnce();
    reload.mockRestore();
  });
});
