import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ENGLISH } from "../../test/messages";
import { BAKERY } from "../../test/design";
import { DesignStoreProvider } from "../store/hooks";
import { DesignStore } from "../store/store";
import { DesignActions, DesignActionsProvider } from "./actions";
import { NumberField, PointField, SliderField, StopsField } from "./handles";

let store: DesignStore;
let actions: DesignActions;
const nextFrame = () => act(async () => { await new Promise((done) => requestAnimationFrame(done)); });

beforeEach(() => {
  document.body.replaceChildren();
  Element.prototype.setPointerCapture = () => undefined;
});

describe("handles", () => {
  const Actions = ({ children }: { children: React.ReactNode }) => (
    <DesignStoreProvider value={store}>
      <DesignActionsProvider value={actions}>{children}</DesignActionsProvider>
    </DesignStoreProvider>
  );
  beforeEach(() => {
    store = new DesignStore(BAKERY, { followed: null });
    actions = new DesignActions(store, (id, args) => ENGLISH.format(id, args));
  });

  it("a number that cannot be read changes nothing, and one outside the limits is held to them", () => {
    const seen = vi.fn();
    render(<NumberField label="Size" value={10} least={5} most={100} onChange={seen} />, { wrapper: Actions });
    const field = screen.getByRole("spinbutton", { name: "Size" });
    // "40" begins with a 4, which is too small: it is left alone while it is typed.
    for (const text of ["", "4", "40"]) {
      fireEvent.change(field, { target: { value: text } });
      expect(field).toHaveValue(text === "" ? null : text === "40" ? 10 : 4);
    }
    expect(seen.mock.calls).toEqual([[40]]);
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.blur(field);
    expect(field).toHaveValue(10);
    fireEvent.change(field, { target: { value: "500" } });
    fireEvent.blur(field);
    expect(seen).toHaveBeenLastCalledWith(100);
  });

  it("a slider, stops and a point are dragged on their track", async () => {
    const [slider, stops, point] = [vi.fn(), vi.fn(), vi.fn()];
    render(
      <>
        <SliderField label="Space" value={5} least={0} most={10} unit="px" onChange={slider} />
        <StopsField colours={["red", "blue"]} value={[0, 100]} onChange={stops} />
        <PointField label="Point that stays in sight" value={{ x: 50, y: 50 }} onChange={point} />
      </>,
      { wrapper: Actions },
    );
    fireEvent.change(screen.getByRole("slider", { name: "Space" }), { target: { value: "7" } });
    expect(slider.mock.calls[0]?.[0]).toBe(7);
    const drag = async (name: string, x: number, y: number) => {
      const handle = screen.getByRole("slider", { name });
      handle.parentElement!.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100);
      fireEvent.pointerDown(handle, { pointerId: 1, button: 0, clientX: 0, clientY: 0 });
      fireEvent.pointerMove(handle, { pointerId: 1, clientX: x, clientY: y });
      await nextFrame();
      fireEvent.pointerUp(handle, { pointerId: 1, clientX: x, clientY: y });
    };
    await drag("Place of colour 1", 30, 5);
    expect(stops.mock.calls.at(-1)?.slice(0, 2)).toEqual([[30, 100], expect.any(String)]);
    await drag("Point that stays in sight", 25, 200);
    expect(point.mock.calls.at(-1)?.[0]).toEqual({ x: 25, y: 100 });
  });
});
