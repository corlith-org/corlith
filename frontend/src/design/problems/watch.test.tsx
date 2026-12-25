import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { designProps } from "../../test/design";
import { ENGLISH } from "../../test/messages";
import type { DesignedComposition } from "../../types/design";
import { DesignActions, DesignActionsProvider } from "../move/actions";
import { DesignStoreProvider } from "../store/hooks";
import { DesignStore } from "../store/store";
import { HiddenParts } from "../structure/hidden";
import { useProblems } from "./watch";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

const PAGE: DesignedComposition = {
  parts: [{ kind: "box", id: "box", parts: [{ kind: "paragraph", id: "pale", text: [{ text: "Rye" }] }] }],
  design: { version: 1, parts: { box: { hide_on: ["phone"] } } },
};

/** The page as it is drawn, with pale words in a box. */
function watch(value = PAGE) {
  const store = new DesignStore(value, { followed: null });
  const actions = new DesignActions(store, (id, args) => ENGLISH.format(id, args));
  const hidden = new HiddenParts();
  const root = document.createElement("div");
  root.append(document.createRange().createContextualFragment('<div data-part="box" style="background-color: rgb(255, 255, 255)"><p data-part="pale" style="color: rgb(200, 200, 200); font-size: 16px">Rye</p></div>'));
  document.body.replaceChildren(root);
  actions.setRoot(root);
  const { site_styles: site, offered } = designProps();
  const rules = { site, offered };
  const wrapper = ({ children }: { children: ReactNode }) => <DesignStoreProvider value={store}><DesignActionsProvider value={actions}>{children}</DesignActionsProvider></DesignStoreProvider>;
  const { result } = renderHook(() => useProblems(rules, hidden), { wrapper });
  const after = () => { act(() => { vi.advanceTimersByTime(10_000); }); };
  after();
  return { store, hidden, after, found: () => result.current.map(({ rule, part }) => `${rule} ${part}`) };
}

it("pale words are no problem on a screen where what holds them is hidden", () => {
  const { store, after, found } = watch();
  expect(found()).toEqual(["contrast pale", "hidden_device box"]);
  act(() => { store.setDevice("phone"); });
  after();
  expect(found()).toEqual(["hidden_device box"]);
});

it("nor while they are put out of the way", () => {
  const { hidden, after, found } = watch();
  act(() => { hidden.toggle(["box"]); });
  after();
  expect(found()).toEqual(["hidden_device box"]);
  act(() => { hidden.showAll(); });
  after();
  expect(found()).toContain("contrast pale");
});
