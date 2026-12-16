import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ReferenceCandidate } from "../types/contract";
import { fetchCandidates, ReferencePicker, referenceSearchUrl } from "./ReferencePicker";

const APPLE: ReferenceCandidate = { id: "0190a1b2-0000-7000-8000-000000000001", title: "Apple pie", subtype: "article", published: true };
const DRAFT: ReferenceCandidate = { id: "0190a1b2-0000-7000-8000-000000000002", title: "Apple draft", subtype: "article", published: false };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function Picker({ initial = "", spy }: { initial?: string; spy?: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  return (
    <>
      <label htmlFor="ref">About</label>
      <ReferencePicker
        targetType="content"
        targetSubtypes={["article"]}
        value={value}
        onChange={(next) => {
          setValue(next);
          spy?.(next);
        }}
        control={{ id: "ref", required: true }}
      />
    </>
  );
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("referenceSearchUrl", () => {
  it("builds title searches and id lookups", () => {
    expect(referenceSearchUrl("content", ["article", "page"], { q: "a b" })).toBe(
      "/admin/references?type=content&subtypes=article%2Cpage&q=a+b",
    );
    expect(referenceSearchUrl("term", [], { ids: ["x", "y"] })).toBe("/admin/references?type=term&ids=x%2Cy");
    expect(referenceSearchUrl("term", [], {})).toBe("/admin/references?type=term&q=");
  });
});

describe("fetchCandidates", () => {
  it("returns the items, or null on any failure", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    fetch.mockResolvedValueOnce(json({ items: [APPLE] }));
    await expect(fetchCandidates("/admin/references?type=content&q=a")).resolves.toEqual([APPLE]);
    const init = fetch.mock.calls[0]?.[1];
    expect(init).toMatchObject({ credentials: "same-origin", headers: { Accept: "application/json" } });
    fetch.mockResolvedValueOnce(json({ items: [] }, 403));
    await expect(fetchCandidates("/x")).resolves.toBeNull();
    fetch.mockResolvedValueOnce(json({ nope: true }));
    await expect(fetchCandidates("/x")).resolves.toBeNull();
    fetch.mockRejectedValueOnce(new TypeError("offline"));
    await expect(fetchCandidates("/x")).resolves.toBeNull();
  });
});

describe("ReferencePicker", () => {
  it("searches by title within the allowed subtypes and picks a result", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(json({ items: [APPLE, DRAFT] }));
    const spy = vi.fn();
    render(<Picker spy={spy} />);
    expect(screen.getByText("Nothing selected.")).toBeInTheDocument();
    const search = screen.getByRole("searchbox", { name: "About" });
    // The value is required, not the search text.
    expect(search).not.toBeRequired();
    await userEvent.type(search, "apple");
    expect(await screen.findByRole("button", { name: "Apple pie" })).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("2 found.");
    expect(screen.getByText("article · unpublished")).toBeInTheDocument();
    expect(fetch).toHaveBeenLastCalledWith(
      "/admin/references?type=content&subtypes=article&q=apple",
      expect.objectContaining({ credentials: "same-origin" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Apple pie" }));
    expect(spy).toHaveBeenCalledWith(APPLE.id);
    expect(screen.getByText("Apple pie", { selector: "strong" })).toBeInTheDocument();
    expect(search).toHaveValue("");
    expect(screen.queryByRole("button", { name: "Apple draft" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(spy).toHaveBeenLastCalledWith("");
    expect(screen.getByText("Nothing selected.")).toBeInTheDocument();
  });

  it("labels the current value, or says it cannot be shown", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(json({ items: [APPLE] }));
    const { unmount } = render(<Picker initial={APPLE.id} />);
    expect(await screen.findByText("Apple pie", { selector: "strong" })).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledWith(`/admin/references?type=content&subtypes=article&ids=${APPLE.id}`, expect.anything());
    unmount();
    fetch.mockResolvedValueOnce(json({ items: [] }));
    render(<Picker initial={DRAFT.id} />);
    await waitFor(() => {
      expect(fetch).toHaveBeenCalledTimes(2);
    });
    expect(screen.getByText("an item you cannot see, or a missing one")).toBeInTheDocument();
  });

  it("shows empty results and failures, and debounces typing", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(json({ items: [] }));
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
    render(<Picker />);
    const search = screen.getByRole("searchbox", { name: "About" });
    await user.type(search, "zz");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(await screen.findByText("Nothing found.")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledTimes(1);
    fetch.mockResolvedValueOnce(json({}, 500));
    await user.type(search, "z");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(await screen.findByText("The search failed. Try again.")).toBeInTheDocument();
    await user.clear(search);
    expect(screen.getByRole("status")).toHaveTextContent("");
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
  });
});
