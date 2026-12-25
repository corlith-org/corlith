/**
 * The browser's own copy, cut, paste and drop, for the whole editor and the canvas in it (React's
 * events of the frame arrive here too). Fields and text being edited keep what is theirs.
 */
import type { DragEvent } from "react";
import type { NewPicture } from "../add/PictureDialog";
import type { DesignActions } from "../move/actions";
import { toCanvas, type DropTargets } from "../move/drag";
import { toEditor } from "../canvas/frame";
import { ClipboardDesk } from "./desk";

/** What of a clipboard event matters here; React's and the browser's own both fit. */
interface ClipboardPress {
  target: EventTarget | null;
  defaultPrevented: boolean;
  clipboardData: DataTransfer | null;
  preventDefault: () => void;
  stopPropagation: () => void;
}

/** Whether the press belongs to a field, an open dialog or chosen words of the editor's own. */
function isTheirs(event: { target: EventTarget | null }, copying: boolean): boolean {
  const element = event.target as Element;
  if (element.nodeType !== 1) {
    // The document itself.
    return false;
  }
  if (element.closest("input:not([type=range],[type=radio],[type=checkbox]),textarea,select,dialog,[contenteditable]") !== null) {
    return true;
  }
  const chosen = element.ownerDocument.getSelection();
  return copying && element.ownerDocument === document && chosen !== null && !chosen.isCollapsed;
}

const pictureIn = (data: DataTransfer) => [...data.files].find((file) => file.type.startsWith("image/")) ?? null;

export function clipboardEvents(desk: ClipboardDesk, actions: DesignActions, targets: DropTargets, onPicture: (picture: NewPicture) => void) {
  const { store } = actions;
  const put = (event: ClipboardPress): boolean => {
    if (event.defaultPrevented || store.get().editing !== null || isTheirs(event, true)) {
      return false;
    }
    const text = desk.copied();
    if (text === null) {
      return false;
    }
    event.preventDefault();
    event.clipboardData?.setData("text/plain", text);
    return true;
  };
  /** The place under the pointer, when it is over the page. */
  const placeOf = (event: DragEvent) => {
    const target = targets.current;
    if (target === null) {
      return null;
    }
    const inside = toCanvas(toEditor(event, event.target as Element, target.frame, target.scale()), target);
    return inside === null ? null : target.measure([]).at(inside);
  };
  const isOutside = (event: DragEvent) => [...event.dataTransfer.types].some((type) => type === "Files" || type.startsWith("text/"));
  return {
    onCopy: (event: ClipboardPress) => {
      if (put(event)) {
        desk.sayCopied();
      }
    },
    onCut: (event: ClipboardPress) => {
      if (store.get().selected.length > 0 && !store.mayDesign) {
        actions.refuse("content_only");
      } else if (store.get().selected.length > 0 && put(event)) {
        desk.finishCut();
      }
    },
    onPasteCapture: (event: ClipboardPress) => {
      // Parts copied here are parts, also while a text is edited; anything else is that text's.
      const text = event.clipboardData?.getData("text/plain") ?? "";
      if (store.get().editing !== null && ClipboardDesk.isOurs(text)) {
        event.preventDefault();
        event.stopPropagation();
        store.edit(null);
        desk.paste({ text, html: "" });
        actions.focus("canvas");
      }
    },
    onPaste: (event: ClipboardPress) => {
      if (event.defaultPrevented || store.get().editing !== null || isTheirs(event, false)) {
        return;
      }
      event.preventDefault();
      const { clipboardData: data } = event;
      if (data === null) {
        return;
      }
      const pasted = { text: data.getData("text/plain"), html: data.getData("text/html") };
      const file = pictureIn(data);
      if (file !== null && pasted.text === "" && store.mayDesign) {
        onPicture({ place: undefined, file });
      } else {
        desk.paste(pasted);
      }
    },
    onDragOver: (event: DragEvent) => {
      if (isTheirs(event, false) || !isOutside(event)) {
        return;
      }
      // Without this the browser would open a dropped file in the place of the editor.
      event.preventDefault();
      const drop = store.mayDesign ? placeOf(event) : null;
      event.dataTransfer.dropEffect = drop === null ? "none" : "copy";
      targets.current?.show(drop);
    },
    onDragLeave: () => {
      targets.current?.show(null);
    },
    onDrop: (event: DragEvent) => {
      targets.current?.show(null);
      if (event.defaultPrevented || isTheirs(event, false) || !isOutside(event)) {
        return;
      }
      event.preventDefault();
      const drop = store.mayDesign ? placeOf(event) : null;
      if (drop === null) {
        return;
      }
      const file = pictureIn(event.dataTransfer);
      if (file !== null) {
        onPicture({ place: drop.place, file });
      } else {
        desk.paste({ text: event.dataTransfer.getData("text/plain"), html: event.dataTransfer.getData("text/html") }, drop.place);
      }
    },
  };
}

/**
 * The same for events that no element of the editor gets: where nothing has the focus, and in
 * Firefox on the canvas, the browser sends them to the body. Returns what ends it.
 */
export function strayClipboard(doc: Document, handlers: Pick<ReturnType<typeof clipboardEvents>, "onCopy" | "onCut" | "onPaste">): () => void {
  const stray = (handle: (event: ClipboardEvent) => void) => (event: ClipboardEvent) => {
    if (event.target === doc.body || event.target === doc.documentElement || event.target === doc) {
      handle(event);
    }
  };
  const copy = stray((event) => { handlers.onCopy(event); });
  const cut = stray((event) => { handlers.onCut(event); });
  const paste = stray((event) => { handlers.onPaste(event); });
  doc.addEventListener("copy", copy);
  doc.addEventListener("cut", cut);
  doc.addEventListener("paste", paste);
  return () => {
    doc.removeEventListener("copy", copy);
    doc.removeEventListener("cut", cut);
    doc.removeEventListener("paste", paste);
  };
}
