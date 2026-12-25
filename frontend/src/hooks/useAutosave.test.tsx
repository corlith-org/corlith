import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftLine } from "../lib/drafts";
import { StreamError } from "../lib/stream";
import { useAutosave } from "./useAutosave";

const postJson = vi.fn();
vi.mock("../lib/stream", async (original) => {
  const actual = await original<Record<string, unknown>>();
  return { ...actual, postJson: (...args: unknown[]) => postJson(...args) as unknown };
});

describe("useAutosave", () => {
  let line: DraftLine;
  beforeEach(() => {
    vi.useFakeTimers();
    postJson.mockReset();
    line = new DraftLine(null);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("saves a changed payload after the delay and reports the server's answer", async () => {
    postJson.mockResolvedValue({ saved_at: "2026-01-01T00:00:00Z", conflict: true });
    const { result, rerender } = renderHook(({ payload }) => useAutosave("/save", payload, line, true, 100), {
      initialProps: { payload: { a: 1 } },
    });
    expect(result.current.status).toBe("idle");
    rerender({ payload: { a: 2 } });
    expect(result.current.status).toBe("pending");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(150);
    });
    expect(postJson).toHaveBeenCalledWith("/save", { a: 2, saved_at: null });
    expect(result.current).toMatchObject({ status: "saved", savedAt: "2026-01-01T00:00:00Z", conflict: true, problem: null });
    // Flushing an already stored payload stores nothing more.
    let flushed = false;
    await act(async () => {
      flushed = await result.current.flush();
    });
    expect(flushed).toBe(true);
    expect(postJson).toHaveBeenCalledTimes(1);
  });

  it("saves nothing while disabled or unchanged", async () => {
    const { rerender } = renderHook(({ enabled }) => useAutosave("/save", { a: 1 }, line, enabled, 10), { initialProps: { enabled: false } });
    rerender({ enabled: true });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(postJson).not.toHaveBeenCalled();
  });

  it("keeps an answer without a timestamp and stays pending when the payload moved on during the save", async () => {
    let finish: (value: unknown) => void = () => undefined;
    postJson.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    const { result, rerender } = renderHook(({ payload }) => useAutosave("/save", payload, line, true, 10), { initialProps: { payload: { n: 1 } } });
    rerender({ payload: { n: 2 } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(20);
    });
    expect(result.current.status).toBe("saving");
    rerender({ payload: { n: 3 } });
    await act(async () => {
      finish({});
      await Promise.resolve();
    });
    expect(result.current.savedAt).toBeNull();
    expect(result.current.status).toBe("pending");
  });

  it("reports the server's message, or a generic one, when a save fails", async () => {
    postJson.mockRejectedValueOnce(new StreamError("refused", 422, { body: ["Too long."] }));
    const { result, rerender } = renderHook(({ payload }) => useAutosave("/save", payload, line, true, 10), { initialProps: { payload: { n: 1 } } });
    rerender({ payload: { n: 2 } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(20);
    });
    expect(result.current).toMatchObject({ status: "failed", problem: "Too long." });

    postJson.mockRejectedValueOnce(new StreamError("refused", 500));
    await act(async () => {
      await result.current.flush();
    });
    expect(result.current.problem).toBe("refused");

    postJson.mockRejectedValueOnce(new Error("offline"));
    let ok = true;
    await act(async () => {
      ok = await result.current.flush();
    });
    expect(ok).toBe(false);
    expect(result.current.problem).toMatch(/still in this page/);
  });
});
