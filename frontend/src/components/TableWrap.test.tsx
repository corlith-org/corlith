import { act, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TableWrap } from "./TableWrap";

describe("the box of a table", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("is reached by the keyboard only while it scrolls", () => {
    let resized = () => {};
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(tell: () => void) {
          resized = tell;
        }
        observe() {}
        disconnect() {}
      },
    );
    const { container } = render(
      <TableWrap name="Jobs">
        <table />
      </TableWrap>,
    );
    const box = container.firstElementChild;
    const becomes = (width: number) => {
      Object.defineProperty(box, "scrollWidth", { value: width, configurable: true });
      act(() => {
        resized();
      });
    };
    becomes(0);
    expect(box).not.toHaveAttribute("tabindex");
    becomes(500);
    expect(box).toHaveAttribute("tabindex", "0");
    expect(box).toHaveAccessibleName("Jobs");
    becomes(0);
    expect(box).not.toHaveAttribute("role");
  });
});
