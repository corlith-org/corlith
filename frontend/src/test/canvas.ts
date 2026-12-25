/**
 * The designer's canvas in jsdom, which has no layout, no constructed stylesheets and no document
 * in a frame: the frame gets its document, a sheet that keeps its rules, and boxes made from the
 * order of the parts (every part without others in it is 1000 by 40 pixels, one below the other).
 * What engines really do is for `e2e/design-editor.spec.ts`.
 */
import { act, fireEvent } from "@testing-library/react";
import { FRAME_DOCUMENT } from "../design/canvas/frame";

const HEIGHT = 40;

export class FakeSheet {
  readonly cssRules: string[] = [];
  insertRule(rule: string, at: number): void {
    this.cssRules.splice(at, 0, rule);
  }
  deleteRule(at: number): void {
    this.cssRules.splice(at, 1);
  }
}

export interface TestCanvas {
  frame: HTMLIFrameElement;
  doc: Document;
  part: (id: string) => HTMLElement;
  /** The ids of the parts, in the order of the page. */
  ids: () => string[];
  /** The stop of the canvas: where keys go. */
  stop: () => HTMLElement;
  rules: () => string;
}

export function loadCanvas(frame = document.querySelector("iframe")): TestCanvas {
  const doc = frame?.contentDocument;
  const view = doc?.defaultView;
  if (frame === null || doc === null || doc === undefined || view === null || view === undefined) {
    throw new Error("there is no frame");
  }
  // In standards mode, as `FRAME_DOCUMENT` is.
  // eslint-disable-next-line @typescript-eslint/no-deprecated -- the one way to give jsdom's frame a document of its own.
  doc.write(FRAME_DOCUMENT);
  doc.close();
  const sheets: FakeSheet[] = [];
  Object.defineProperty(doc, "adoptedStyleSheets", { value: sheets, writable: true });
  const all = () => [...doc.querySelectorAll<HTMLElement>("[data-part]")];
  const leaves = () => all().filter((element) => element.querySelector("[data-part]") === null);
  function box(this: Element): DOMRect {
    const around = this.closest("[data-part]");
    const own = this.querySelector("[data-part]") === null && around !== null ? around : this;
    const inside = leaves().flatMap((leaf, index) => (own.contains(leaf) ? [index] : []));
    return inside.length === 0 ? new DOMRect(0, 0, 0, 0) : new DOMRect(0, (inside[0] ?? 0) * HEIGHT, 1000, inside.length * HEIGHT);
  }
  Object.assign(view, {
    CSSStyleSheet: FakeSheet,
    ResizeObserver: class {
      observe() {
        // Nothing here changes its size.
      }
      disconnect() {
        // Nothing to stop.
      }
    },
    requestAnimationFrame: window.requestAnimationFrame.bind(window),
    cancelAnimationFrame: window.cancelAnimationFrame.bind(window),
    scrollBy: () => undefined,
  });
  view.Element.prototype.getBoundingClientRect = box;
  view.Element.prototype.scrollIntoView = () => undefined;
  frame.getBoundingClientRect = () => new DOMRect(0, 0, 1000, 800);
  Object.defineProperty(frame, "offsetWidth", { value: 1000 });
  for (const one of [window, view]) {
    one.Element.prototype.setPointerCapture = () => undefined;
  }
  act(() => {
    fireEvent.load(frame);
  });
  return {
    frame,
    doc,
    part: (id) => {
      const found = doc.querySelector<HTMLElement>(`[data-part="${id}"]`);
      if (found === null) {
        throw new Error(`${id} is not on the page`);
      }
      return found;
    },
    ids: () => all().map((element) => element.dataset.part ?? ""),
    stop: () => {
      const found = doc.querySelector<HTMLElement>(".canvas-focus");
      if (found === null) {
        throw new Error("the canvas has no stop");
      }
      return found;
    },
    rules: () => (doc.adoptedStyleSheets as unknown as FakeSheet[]).flatMap((sheet) => sheet.cssRules).join("\n"),
  };
}

/** Press on `from`, move to `to` (points of its own document), and let go. */
export async function dragTo(from: Element, to: { x: number; y: number }, { drop = true }: { drop?: boolean } = {}): Promise<void> {
  const box = from.getBoundingClientRect();
  const at = { pointerId: 1, button: 0, buttons: 1 };
  const start = { clientX: box.left + 5, clientY: box.top + 5 };
  // Events go to what holds the pointer: the pressed element, or the page around it.
  fireEvent.pointerDown(from, { ...at, ...start });
  fireEvent.pointerMove(from, { ...at, clientX: start.clientX + 10, clientY: start.clientY + 10 });
  fireEvent.pointerMove(from, { ...at, clientX: to.x, clientY: to.y });
  await act(async () => {
    await new Promise((done) => requestAnimationFrame(done));
  });
  if (drop) {
    fireEvent.pointerUp(from, { ...at, clientX: to.x, clientY: to.y });
  }
}
