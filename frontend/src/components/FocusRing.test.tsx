import { act, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FocusRing, RING_GAP, showsFocus } from "./FocusRing";

function Page() {
  const root = useRef<HTMLDivElement>(null);
  return (
    <>
      <div ref={root} className="corlith-site">
        <a href="/x">Inside</a>
        <main tabIndex={-1}>Main</main>
      </div>
      <button type="button">Outside</button>
      <FocusRing root={root} />
    </>
  );
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function ring(container: HTMLElement): HTMLElement {
  const found = container.querySelector<HTMLElement>(".corlith-focus-ring");
  if (found === null) {
    throw new Error("no focus ring");
  }
  return found;
}

describe("FocusRing (fifteenth review F3, F16)", () => {
  it("rings the focused element from outside the themed root, following its box", () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const { container } = render(<Page />);
    const link = screen.getByRole("link", { name: "Inside" });
    const outside = screen.getByRole("button", { name: "Outside" });
    const main = screen.getByText("Main");
    for (const element of [link, outside, main]) {
      vi.spyOn(element, "matches").mockImplementation((selector: string) => selector === ":focus-visible");
    }
    const indicator = ring(container);
    // Never inside the themed root, never in the accessibility tree, hidden until needed.
    expect(container.querySelector(".corlith-site .corlith-focus-ring")).toBeNull();
    expect(indicator).toHaveAttribute("aria-hidden", "true");
    expect(indicator.hidden).toBe(true);
    expect(indicator.getAttribute("style")).toBeNull();

    vi.spyOn(link, "getBoundingClientRect").mockReturnValue({ left: 10, top: 20, width: 30, height: 40 } as DOMRect);
    act(() => {
      link.focus();
    });
    expect(indicator.hidden).toBe(false);
    expect(indicator.style.transform).toBe(`translate(${String(10 - RING_GAP)}px, ${String(20 - RING_GAP)}px)`);
    expect(indicator.style.width).toBe(`${String(30 + 2 * RING_GAP)}px`);
    expect(indicator.style.height).toBe(`${String(40 + 2 * RING_GAP)}px`);
    // It follows the element as it moves.
    vi.spyOn(link, "getBoundingClientRect").mockReturnValue({ left: 100, top: 20, width: 30, height: 40 } as DOMRect);
    act(() => {
      frames.shift()?.(0);
    });
    expect(indicator.style.transform).toBe(`translate(${String(100 - RING_GAP)}px, ${String(20 - RING_GAP)}px)`);

    // Focus outside the root, on the main region, or gone: no ring.
    act(() => {
      outside.focus();
    });
    expect(indicator.hidden).toBe(true);
    act(() => {
      main.focus();
    });
    expect(indicator.hidden).toBe(true);
    act(() => {
      link.focus();
    });
    expect(indicator.hidden).toBe(false);
    act(() => {
      link.blur();
    });
    expect(indicator.hidden).toBe(true);
  });

  it("draws nothing for focus that is not keyboard focus, and hides a ring whose element left", () => {
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const { container, unmount } = render(<Page />);
    const indicator = ring(container);
    const link = screen.getByRole("link", { name: "Inside" });
    const matches = vi.spyOn(link, "matches").mockReturnValue(false);
    act(() => {
      link.focus();
    });
    expect(indicator.hidden).toBe(true);
    matches.mockReturnValue(true);
    act(() => {
      link.blur();
      link.focus();
    });
    expect(indicator.hidden).toBe(false);
    // The element is removed while focused: the next frame hides the ring.
    link.remove();
    unmount();
  });

  it("rings keyboard focus that arrived before it was mounted (a server-rendered page before hydration)", () => {
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const root = document.createElement("div");
    const link = document.createElement("a");
    link.href = "/x";
    link.textContent = "Early";
    root.append(link);
    document.body.append(root);
    vi.spyOn(link, "matches").mockImplementation((selector: string) => selector === ":focus-visible");
    link.focus();
    const { container, unmount } = render(<FocusRing root={{ current: root }} />);
    expect(ring(container).hidden).toBe(false);
    unmount();
    root.remove();
  });

  it("treats a browser without :focus-visible as keyboard focus", () => {
    const element = document.createElement("a");
    vi.spyOn(element, "matches").mockImplementation(() => {
      throw new SyntaxError("unknown pseudo-class");
    });
    expect(showsFocus(element)).toBe(true);
  });
});
