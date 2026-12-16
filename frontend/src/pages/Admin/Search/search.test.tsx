import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { router } from "@inertiajs/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { t } from "../../../test/messages";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AdminSearchProps, SearchStatus } from "../../../types/contract";
import AdminSearch, { ADMIN_SEARCH_TEXT, POLL_INTERVAL, SEARCH_REBUILD_URL, SEARCH_STATUS_URL } from "./Index";

function props(overrides: Partial<AdminSearchProps> = {}): AdminSearchProps {
  return {
    settings: { fields: { "content.article": ["body"] }, excluded: ["content.page"], page_size: 10 },
    options: {
      subtypes: [
        {
          key: "content.article",
          entity_type: "content",
          subtype: "article",
          label: "Article",
          fields: [
            { name: "body", label: "Body", field_type: "formatted_text" },
            { name: "summary", label: "Summary", field_type: "text" },
            { name: "notes", label: "Notes", field_type: "long_text" },
          ],
          title_only: false,
        },
        { key: "content.page", entity_type: "content", subtype: "page", label: "Basic page", fields: [], title_only: true },
      ],
      limits: { max_fields: 2, max_page_size: 50 },
    },
    status: { index: "sqlite-fts5", documents: 12, rebuild: null },
    ...overrides,
  };
}

function running(done: number): SearchStatus {
  return {
    index: "sqlite-fts5",
    documents: 12,
    rebuild: { state: "running", total: 10, done, started_at: "2026-01-01T00:00:00Z", finished_at: null, error: null },
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("Admin/Search/Index", () => {
  it("shows the index, what is searched and the title-only note", () => {
    renderPage(AdminSearch, props());
    expect(document.title).toBe("Search");
    expect(screen.getByText(t(ADMIN_SEARCH_TEXT.index, { name: "sqlite-fts5", documents: 12 }))).toBeInTheDocument();
    expect(screen.getByText(t(ADMIN_SEARCH_TEXT.never))).toBeInTheDocument();
    const article = within(screen.getByRole("group", { name: "Article" }));
    expect(article.getByRole("checkbox", { name: "Searched" })).toBeChecked();
    expect(article.getByRole("checkbox", { name: "Body" })).toBeChecked();
    expect(article.queryByText(t(ADMIN_SEARCH_TEXT.titleOnly))).not.toBeInTheDocument();
    const page = within(screen.getByRole("group", { name: "Basic page" }));
    expect(page.getByRole("checkbox", { name: "Searched" })).not.toBeChecked();
    expect(page.getByText(t(ADMIN_SEARCH_TEXT.titleOnly))).toBeInTheDocument();
    expect(page.getByText(t(ADMIN_SEARCH_TEXT.noFields))).toBeInTheDocument();
  });

  it("chooses fields up to the bound and saves the settings", async () => {
    const visits = spyVisits();
    renderPage(AdminSearch, props());
    const article = within(screen.getByRole("group", { name: "Article" }));
    await userEvent.click(article.getByRole("checkbox", { name: "Summary" }));
    // At the bound: the third field cannot be added.
    expect(article.getByRole("checkbox", { name: "Notes" })).toBeDisabled();
    await userEvent.click(article.getByRole("checkbox", { name: "Body" }));
    await userEvent.click(within(screen.getByRole("group", { name: "Basic page" })).getByRole("checkbox", { name: "Searched" }));
    fireEvent.change(screen.getByRole("spinbutton", { name: t(ADMIN_SEARCH_TEXT.pageSize) }), { target: { value: "20" } });
    await userEvent.click(screen.getByRole("button", { name: t(ADMIN_SEARCH_TEXT.save) }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/search",
      method: "put",
      data: { fields: { "content.article": ["summary"] }, excluded: [], page_size: 20 },
    });
    // Unticking every field leaves the type searched by title; excluding it disables its fields.
    await userEvent.click(article.getByRole("checkbox", { name: "Summary" }));
    await userEvent.click(article.getByRole("checkbox", { name: "Searched" }));
    expect(article.getByRole("checkbox", { name: "Body" })).toBeDisabled();
    fireEvent.change(screen.getByRole("spinbutton", { name: t(ADMIN_SEARCH_TEXT.pageSize) }), { target: { value: "" } });
    await userEvent.click(screen.getByRole("button", { name: t(ADMIN_SEARCH_TEXT.save) }));
    expect(visit(visits)).toMatchObject({ data: { fields: {}, excluded: ["content.article"], page_size: 1 } });
  });

  it("queues a rebuild", async () => {
    const post = vi.spyOn(router, "post").mockImplementation(() => undefined);
    renderPage(AdminSearch, props());
    await userEvent.click(screen.getByRole("button", { name: t(ADMIN_SEARCH_TEXT.rebuild) }));
    expect(post).toHaveBeenCalledWith(SEARCH_REBUILD_URL, {}, { preserveScroll: true });
  });

  it("polls the status while a rebuild runs, and stops when it is done", async () => {
    vi.useFakeTimers();
    const answers: (SearchStatus | null)[] = [running(6), null, { ...running(10), rebuild: { state: "done", total: 10, done: 10, started_at: null, finished_at: "x", error: null } }];
    const fetchMock = vi.fn(() => {
      const next = answers.shift() ?? null;
      return Promise.resolve({ ok: next !== null, json: () => Promise.resolve(next) });
    });
    vi.stubGlobal("fetch", fetchMock);
    renderPage(AdminSearch, props({ status: running(4) }));
    expect(screen.getByRole("status")).toHaveTextContent("Running: 4 of 10 items indexed.");
    expect(screen.getByRole("button", { name: t(ADMIN_SEARCH_TEXT.rebuild) })).toBeDisabled();
    expect(screen.getByLabelText(t(ADMIN_SEARCH_TEXT.progress))).toHaveAttribute("value", "4");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(POLL_INTERVAL);
    });
    expect(fetchMock).toHaveBeenCalledWith(SEARCH_STATUS_URL, expect.objectContaining({ credentials: "same-origin" }));
    expect(screen.getByRole("status")).toHaveTextContent("Running: 6 of 10");
    // A failed check keeps the last status.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(POLL_INTERVAL);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Running: 6 of 10");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(POLL_INTERVAL);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Finished: 10 of 10");
    expect(screen.getByLabelText(t(ADMIN_SEARCH_TEXT.progress))).toHaveAttribute("value", "10");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(POLL_INTERVAL * 3);
    });
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });

  it("shows a failed rebuild's error, and survives a network error while polling", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn(() => Promise.reject(new Error("offline"))));
    renderPage(
      AdminSearch,
      props({ status: { index: "terms", documents: 0, rebuild: { state: "queued", total: 0, done: 0, started_at: null, finished_at: null, error: null } } }),
    );
    expect(screen.getByRole("status")).toHaveTextContent("Waiting to start: 0 of 0");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(POLL_INTERVAL);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Waiting to start");
  });

  it("shows the error of a failed rebuild", () => {
    renderPage(
      AdminSearch,
      props({ status: { index: "terms", documents: 0, rebuild: { state: "failed", total: 0, done: 0, started_at: null, finished_at: "x", error: "It broke." } } }),
    );
    expect(screen.getByRole("status")).toHaveTextContent("Failed");
    expect(screen.getByText("It broke.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t(ADMIN_SEARCH_TEXT.rebuild) })).toBeEnabled();
  });
});
