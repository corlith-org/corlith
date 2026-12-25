/** Dragging over an area of the editor's own window, held to the handle that was pressed. */
import type { KeyboardEvent, PointerEvent } from "react";

/** `move` gets where the pointer is over `area`, from 0 to 1 each way, from the press on; `done` is called at the end. */
export function dragWithin(event: PointerEvent<HTMLElement>, area: HTMLElement, move: (x: number, y: number, gesture: string) => void, done: () => void): void {
  if (event.button !== 0) {
    return;
  }
  const held = event.currentTarget;
  const box = area.getBoundingClientRect();
  const gesture = `area ${event.timeStamp}`;
  const part = (value: number) => Math.min(1, Math.max(0, value));
  const at = (x: number, y: number) => {
    move(part((x - box.left) / box.width), part((y - box.top) / box.height), gesture);
  };
  held.setPointerCapture(event.pointerId);
  const onMove = (now: globalThis.PointerEvent) => {
    at(now.clientX, now.clientY);
  };
  const end = () => {
    held.removeEventListener("pointermove", onMove);
    held.removeEventListener("pointerup", end);
    held.removeEventListener("pointercancel", end);
    done();
  };
  held.addEventListener("pointermove", onMove);
  held.addEventListener("pointerup", end);
  held.addEventListener("pointercancel", end);
  at(event.clientX, event.clientY);
}

/** How far an arrow key goes: one, or ten with Shift. `null` for other keys. */
export function arrow(event: KeyboardEvent): { x: number; y: number } | null {
  const step = event.shiftKey ? 10 : 1;
  switch (event.key) {
    case "ArrowRight":
      return { x: step, y: 0 };
    case "ArrowLeft":
      return { x: -step, y: 0 };
    case "ArrowUp":
      return { x: 0, y: step };
    case "ArrowDown":
      return { x: 0, y: -step };
    default:
      return null;
  }
}
