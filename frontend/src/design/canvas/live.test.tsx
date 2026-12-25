import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DesignedPart, ShownLive } from "../../types/design";
import { LiveParts, LivePartsProvider, useLive, useLiveSheets, type LiveAnswer } from "./live";

const slogan = (id: string, more: object = {}): DesignedPart => ({ kind: "site", id, shows: "slogan", ...more });
const shown = (text: string): ShownLive => ({ part: "site", shows: "slogan", text });

function One({ part }: { part: DesignedPart }) {
  const live = useLive(part);
  return <p>{`${part.id}: ${live === undefined ? "asking" : live === null ? "nothing" : (live as { text: string }).text}`}</p>;
}
const Sheets = () => <output>{useLiveSheets().join()}</output>;

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});
const pass = (time: number) => act(async () => { await vi.advanceTimersByTimeAsync(time); });

describe("what live parts show on the canvas", () => {
  it("is asked for together, at most once a second, once for the same choice, and gives sheets", async () => {
    const ask = vi.fn((parts: readonly DesignedPart[]): Promise<LiveAnswer> => Promise.resolve({ parts: new Map(parts.flatMap((part) => ("links_home" in part ? [] : [[part.id, shown(`said ${part.id}`)] as const]))), sheets: ["/design-styles/a.css"] }));
    const live = new LiveParts(ask);
    const page = (...parts: DesignedPart[]) => (
      <LivePartsProvider value={live}>
        {parts.map((part) => <One key={part.id} part={part} />)}
        <Sheets />
      </LivePartsProvider>
    );
    const { rerender } = render(page(slogan("a"), slogan("b"), slogan("c", { links_home: true }), { kind: "paragraph", id: "d", text: [] }));
    expect(ask).not.toHaveBeenCalled();
    await pass(100);
    expect(ask).toHaveBeenCalledTimes(1);
    expect(ask.mock.calls[0]![0]).toEqual([slogan("p0"), slogan("p1", { links_home: true })]);
    expect(screen.getByText("a: said p0")).toBeInTheDocument();
    expect(screen.getByText("b: said p0")).toBeInTheDocument();
    expect(screen.getByText("c: nothing")).toBeInTheDocument();
    expect(screen.getByText("d: asking")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("/design-styles/a.css");
    // Typed through: only the last is asked for, and not before a second has gone by.
    const typed = (limit: number): DesignedPart => ({ kind: "listing", id: "a", listing: "news", limit });
    rerender(page(typed(1)));
    rerender(page(typed(12)));
    await pass(500);
    expect(ask).toHaveBeenCalledTimes(1);
    await pass(600);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(ask.mock.calls[1]![0]).toEqual([{ ...typed(12), id: "p0" }]);
    // Brought back by undo: known.
    rerender(page(slogan("z")));
    expect(screen.getByText("z: said p0")).toBeInTheDocument();
    await pass(3000);
    expect(ask).toHaveBeenCalledTimes(2);
  });

  it("is asked for again when the server had no room for it", async () => {
    const ask = vi.fn<(parts: readonly DesignedPart[]) => Promise<LiveAnswer>>()
      .mockResolvedValueOnce({ parts: new Map([["p0", shown("first")]]), later: ["p1"], sheets: [] })
      .mockResolvedValue({ parts: new Map([["p0", shown("second")]]), later: [], sheets: [] });
    render(<LivePartsProvider value={new LiveParts(ask)}><One part={slogan("a")} /><One part={slogan("b", { links_home: true })} /></LivePartsProvider>);
    await pass(100);
    expect(screen.getByText("a: first")).toBeInTheDocument();
    expect(screen.getByText("b: asking")).toBeInTheDocument();
    await pass(1100);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(screen.getByText("b: second")).toBeInTheDocument();
  });

  it("is asked for again when the server could not be reached, while someone looks", async () => {
    const ask = vi.fn<(parts: readonly DesignedPart[]) => Promise<LiveAnswer>>().mockRejectedValueOnce(new Error("away")).mockResolvedValue({ parts: new Map([["p0", shown("here")]]), sheets: [] });
    render(<LivePartsProvider value={new LiveParts(ask)}><One part={slogan("a")} /></LivePartsProvider>);
    await pass(100);
    expect(screen.getByText("a: asking")).toBeInTheDocument();
    await pass(6000);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(screen.getByText("a: here")).toBeInTheDocument();
  });
});
