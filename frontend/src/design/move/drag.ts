/**
 * Dragging with a pointer. The pressed element keeps the pointer over the frame's edge, in both
 * directions; its events are of its own window and are turned into points of the editor's. While
 * something is dragged React draws nothing: the line and the label are moved directly, and the
 * change is made once, by the same command a key gives.
 */
import type { DropPlace, Places, Point } from "../canvas/geometry";
import { toEditor } from "../canvas/frame";

/** What the canvas lends to whatever is dragged over it. */
export interface DropTarget {
  frame: HTMLIFrameElement;
  scale: () => number;
  /** Measure where `moving` (or a new part) can go. */
  measure: (moving: readonly string[]) => Places;
  /** Draw the line of a place, or none. */
  show: (drop: DropPlace | null) => void;
  /** Scroll the page by some pixels of its own. */
  scroll: (by: number) => void;
}

/** A point of the editor's window as one of the canvas's document; `null` when it is not over the canvas. */
export function toCanvas(point: Point, { frame, scale }: Pick<DropTarget, "frame" | "scale">): Point | null {
  const box = frame.getBoundingClientRect();
  const view = frame.contentWindow;
  if (view === null || point.x < box.left || point.x >= box.right || point.y < box.top || point.y >= box.bottom) {
    return null;
  }
  return { x: (point.x - box.left) / scale() + view.scrollX, y: (point.y - box.top) / scale() + view.scrollY };
}

export interface GestureHandlers {
  /**
   * Take the pointer only once it is a drag. For an element with others in it: the browser sends
   * the click to whatever holds the pointer, and a plain press must reach what is under it.
   */
  late?: boolean;
  /** The pointer moved far enough to mean it. `false` lets the gesture go. */
  start: () => boolean;
  /** At most once a frame and before `drop`, with the pointer's place in the editor's window. */
  move: (point: Point) => void;
  /** Let go. */
  drop: () => void;
  /** Always, last: after a drop, an Escape or a lost pointer. */
  end: (dropped: boolean) => void;
}

/** Pixels before a press is a drag. */
const FAR_ENOUGH = 4;

/**
 * Presses that turned into drags: the click the browser sends after them means nothing. How soon
 * it comes differs between browsers, so it is waited for until the next press or key.
 */
const afterDrag = new WeakSet<Document>();
export function wasDragged(doc: Document): boolean {
  return afterDrag.has(doc);
}

/** Follow the pointer that pressed `element` until it is let go. */
export function followPointer(event: PointerEvent, element: HTMLElement, frame: HTMLIFrameElement, scale: () => number, handlers: GestureHandlers): void {
  const doc = element.ownerDocument;
  const view = doc.defaultView;
  if (view === null || event.button !== 0) {
    return;
  }
  const from = toEditor(event, element, frame, scale());
  let point = from;
  let started = false;
  let asked = 0;
  const other = doc === frame.contentDocument ? frame.ownerDocument : frame.contentDocument;
  const finish = (dropped: boolean) => {
    element.removeEventListener("pointermove", onMove);
    element.removeEventListener("pointerup", onUp);
    element.removeEventListener("pointercancel", onCancel);
    element.removeEventListener("lostpointercapture", onCancel);
    doc.removeEventListener("keydown", onKey, true);
    other?.removeEventListener("keydown", onKey, true);
    view.cancelAnimationFrame(asked);
    if (started) {
      started = false;
      afterDrag.add(doc);
      const over = () => {
        afterDrag.delete(doc);
        doc.removeEventListener("pointerdown", over, true);
        doc.removeEventListener("keydown", over, true);
      };
      doc.addEventListener("pointerdown", over, true);
      doc.addEventListener("keydown", over, true);
      handlers.end(dropped);
    }
  };
  const onMove = (move: PointerEvent) => {
    if (move.pointerId !== event.pointerId) {
      return;
    }
    point = toEditor(move, element, frame, scale());
    if (!started) {
      if (Math.hypot(point.x - from.x, point.y - from.y) < FAR_ENOUGH) {
        return;
      }
      if (!handlers.start()) {
        finish(false);
        return;
      }
      started = true;
      if (handlers.late === true) {
        element.setPointerCapture(event.pointerId);
      }
    }
    if (asked === 0) {
      asked = view.requestAnimationFrame(() => {
        asked = 0;
        handlers.move(point);
      });
    }
  };
  const onUp = (up: PointerEvent) => {
    if (up.pointerId !== event.pointerId) {
      return;
    }
    if (started) {
      point = toEditor(up, element, frame, scale());
      // The last move may still wait for its frame.
      handlers.move(point);
      handlers.drop();
    }
    finish(true);
  };
  const onCancel = () => {
    finish(false);
  };
  const onKey = (key: KeyboardEvent) => {
    if (key.key === "Escape" && started) {
      key.preventDefault();
      key.stopPropagation();
      finish(false);
    }
  };
  if (handlers.late !== true) {
    element.setPointerCapture(event.pointerId);
  }
  element.addEventListener("pointermove", onMove);
  element.addEventListener("pointerup", onUp);
  element.addEventListener("pointercancel", onCancel);
  element.addEventListener("lostpointercapture", onCancel);
  doc.addEventListener("keydown", onKey, true);
  other?.addEventListener("keydown", onKey, true);
}

/** Drag parts (or a new one) over the canvas: `drop` gets the place, `null` when let go elsewhere. */
export function dragParts(
  event: PointerEvent,
  element: HTMLElement,
  target: DropTarget,
  { moving, label, late, begin, drop }: { moving: readonly string[]; label: string; late?: boolean; begin?: () => void; drop: (place: DropPlace["place"] | null) => void },
): void {
  let places: Places | null = null;
  let found: DropPlace | null = null;
  let last: Point = { x: 0, y: 0 };
  let scrolling = 0;
  const editor = target.frame.ownerDocument;
  const tag = editor.createElement("div");
  tag.className = "design-drag";
  tag.textContent = label;
  tag.setAttribute("aria-hidden", "true");
  const look = () => {
    const inside = toCanvas(last, target);
    found = inside === null ? null : (places?.at(inside) ?? null);
    target.show(found);
  };
  // Near its upper or lower edge the page scrolls by itself, for as long as the pointer is there.
  const roll = () => {
    const box = target.frame.getBoundingClientRect();
    const edge = 48;
    const over = last.x >= box.left && last.x < box.right;
    const by = !over ? 0 : last.y < box.top + edge && last.y > box.top - edge ? -1 : last.y > box.bottom - edge && last.y < box.bottom + edge ? 1 : 0;
    if (by !== 0) {
      target.scroll(by * 12);
      look();
    }
    scrolling = editor.defaultView?.requestAnimationFrame(roll) ?? 0;
  };
  followPointer(event, element, target.frame, target.scale, {
    late,
    start: () => {
      begin?.();
      places = target.measure(moving);
      editor.body.append(tag);
      editor.documentElement.classList.add("design-dragging");
      scrolling = editor.defaultView?.requestAnimationFrame(roll) ?? 0;
      return true;
    },
    move: (point) => {
      last = point;
      tag.style.setProperty("transform", `translate(${Math.round(point.x + 14)}px, ${Math.round(point.y + 14)}px)`);
      look();
    },
    drop: () => {
      drop(found?.place ?? null);
    },
    end: () => {
      editor.defaultView?.cancelAnimationFrame(scrolling);
      editor.documentElement.classList.remove("design-dragging");
      tag.remove();
      target.show(null);
    },
  });
}

/** The canvas, for what is dragged from elsewhere. */
export class DropTargets {
  private target: DropTarget | null = null;

  get current(): DropTarget | null {
    return this.target;
  }

  set(target: DropTarget | null): void {
    this.target = target;
  }
}
