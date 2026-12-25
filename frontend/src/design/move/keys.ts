/** The keys of the canvas and of the structure list (docs/design/page-designer.md, section 7). */
import type { DesignActions } from "./actions";

/** What the key for commands is called on this computer. */
export const COMMAND_KEY = /Mac|iPhone|iPad/.test(globalThis.navigator.userAgent) ? "⌘" : "Ctrl";

/** What of a key press matters here; React's event and the browser's both fit. */
export interface KeyPress {
  key: string;
  shiftKey: boolean;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
}

/** Undo, redo: anywhere in the editor but in a field of its own. Whether the key was one. */
export function historyKey(press: KeyPress, actions: Pick<DesignActions, "undo" | "redo">): boolean {
  if (!(press.ctrlKey || press.metaKey) || press.altKey) {
    return false;
  }
  const key = press.key.toLowerCase();
  if (key === "z") {
    if (press.shiftKey) {
      actions.redo();
    } else {
      actions.undo();
    }
    return true;
  }
  if (key === "y" && !press.shiftKey) {
    actions.redo();
    return true;
  }
  return false;
}

/** Keys while parts are being moved: every key belongs to the move, so nothing else happens by accident. */
function movingKey(press: KeyPress, actions: DesignActions, rightToLeft: boolean): boolean {
  switch (press.key) {
    case "ArrowDown":
      actions.stepMoving("next");
      return true;
    case "ArrowUp":
      actions.stepMoving("previous");
      return true;
    case "ArrowRight":
      actions.stepMoving(rightToLeft ? "out" : "into");
      return true;
    case "ArrowLeft":
      actions.stepMoving(rightToLeft ? "into" : "out");
      return true;
    case "Home":
      actions.stepMoving("first");
      return true;
    case "End":
      actions.stepMoving("last");
      return true;
    case "Enter":
    case " ":
      actions.putDown();
      return true;
    case "Escape":
      actions.cancelMoving();
      return true;
    default:
      return false;
  }
}

/** Keys on the selected parts, the same on the canvas and in the structure list. Whether the key was one. */
export function partKey(press: KeyPress, actions: DesignActions, { rightToLeft, openMenu, edit, hide }: { rightToLeft: boolean; openMenu: () => void; edit: () => void; hide?: () => void }): boolean {
  const { store } = actions;
  if (store.get().moving !== null) {
    return movingKey(press, actions, rightToLeft);
  }
  if (press.altKey && !press.ctrlKey && !press.metaKey) {
    switch (press.key) {
      case "ArrowUp":
        actions.nudge("up");
        return true;
      case "ArrowDown":
        actions.nudge("down");
        return true;
      case "ArrowLeft":
        actions.nudge(rightToLeft ? "into" : "out");
        return true;
      case "ArrowRight":
        actions.nudge(rightToLeft ? "out" : "into");
        return true;
      default:
        return false;
    }
  }
  if (press.ctrlKey || press.metaKey) {
    if (press.key.toLowerCase() === "d" && !press.shiftKey) {
      actions.duplicate();
      return true;
    }
    return false;
  }
  switch (press.key) {
    case "Enter":
      edit();
      return true;
    case "Escape":
      actions.escape();
      return true;
    case "Delete":
    case "Backspace":
      actions.remove();
      return true;
    case "ContextMenu":
      openMenu();
      return true;
    case "F10":
      if (press.shiftKey) {
        openMenu();
      }
      return press.shiftKey;
    default:
  }
  if (actions.get().letters && !press.shiftKey) {
    switch (press.key.toLowerCase()) {
      case "m":
        actions.startMoving();
        return true;
      case "w":
        actions.focus("width");
        return true;
      case "h":
        hide?.();
        return hide !== undefined;
      default:
    }
  }
  return false;
}

/** Arrows on the canvas: along the page, into a part and out of it. */
export function canvasArrow(press: KeyPress, actions: DesignActions, rightToLeft: boolean): boolean {
  if (press.altKey || press.ctrlKey || press.metaKey || actions.store.get().moving !== null) {
    return false;
  }
  const go = (step: Parameters<typeof actions.store.neighbour>[0]) => {
    actions.choose(actions.store.neighbour(step));
    return true;
  };
  switch (press.key) {
    case "ArrowDown":
    case "ArrowUp": {
      const step = press.key === "ArrowDown" ? "next" : "previous";
      if (press.shiftKey) {
        actions.extend(step);
        return true;
      }
      return go(step);
    }
    case "ArrowRight":
      return go(rightToLeft ? "around" : "inside");
    case "ArrowLeft":
      return go(rightToLeft ? "inside" : "around");
    case "Home":
      return go("first");
    case "End":
      return go("last");
    default:
      return false;
  }
}

/** Whether the element has an undo of its own: a field that is typed in. */
export function isTypedIn(target: EventTarget): boolean {
  const element = target as Element;
  return element.tagName === "TEXTAREA" || (element.tagName === "INPUT" && !["range", "radio", "checkbox"].includes((element as HTMLInputElement).type));
}
