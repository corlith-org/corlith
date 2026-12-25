/**
 * The page being designed, in a frame React fills (docs/design/page-designer.md, section 6.1):
 * selecting, editing text in place, dragging and keys. The public page's components draw in it
 * through `draw`.
 */
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FocusEvent, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../hooks/useMessages";
import { select as selectText } from "../../lib/composition";
import { cx } from "../../lib/cx";
import type { DesignEditProps, Device } from "../../types/design";
import { useDesignActions } from "../move/actions";
import { dragParts, followPointer, toCanvas, wasDragged, type DropTarget, type DropTargets } from "../move/drag";
import { canvasArrow, partKey } from "../move/keys";
import type { DesignDocument } from "../store/document";
import { useDesign, useDesignStore } from "../store/hooks";
import { shortName } from "../store/words";
import { EmptySlot, isEditedInPlace, SlotParts, type TextRules } from "./CanvasPart";
import { CONTROLS_SHEET } from "./controls-sheet";
import type { DrawPart } from "./draw";
import { syncStyles } from "../../lib/theme";
import { FRAME_DOCUMENT, linkSheets, LiveSheet } from "./frame";
import { elementOf, partsIn, Places, placesForMove, type Point } from "./geometry";
import { useLiveSheets } from "./live";
import { LiveLooks } from "./looks";
import { Overlay, type OverlayHandle } from "./Overlay";
import { Shell } from "./Shell";

/** The wide page is drawn at least this wide, and smaller when the window has less room. */
const WIDE = 1200;
/** The kinds a composition without a design may hold too. */
const PLAIN_KINDS = new Set<string>(["paragraph", "heading", "list", "quote", "code", "separator", "image", "file", "embed", "table", "columns", "group"]);
/** A phone's usual width: the limit of the device is the widest it can be. */
const PHONE = 390;

/** Whether the public page draws `doc` as a designed page: with the design off, only for parts it has alone. */
export function isDrawnAsDesigned(doc: DesignDocument): boolean {
  return !doc.off || [...doc.nodes.values()].some(({ part }) => !PLAIN_KINDS.has(part.kind));
}

/** How wide the page is drawn for `device`, in its own pixels. */
export function widthOf(device: string | undefined, devices: readonly Device[], room: number): number {
  const found = devices.find((one) => one.name === device);
  if (found === undefined) {
    return Math.max(WIDE, room);
  }
  if (found.min !== undefined) {
    return found.min;
  }
  const narrower = Math.max(0, ...devices.flatMap(({ max }) => (max !== undefined && max < (found.max ?? 0) ? [max] : [])));
  const most = found.max ?? WIDE;
  return most < 768 ? Math.min(most, Math.max(PHONE, narrower + 1)) : most;
}

/** Corlith's own stylesheet: the one this page itself was sent with. */
function appSheet(): string {
  return document.querySelector<HTMLLinkElement>('link[rel="stylesheet"]:not([data-theme-style])')?.href ?? "";
}

export interface CanvasProps {
  canvas: DesignEditProps["canvas"];
  /** The composition field that is designed. */
  field: string;
  title: string;
  /** The language of the page, and whether it is written from right to left. */
  language: string;
  rightToLeft?: boolean;
  devices: readonly Device[];
  text: TextRules;
  draw: DrawPart;
  /** Where the panels find the canvas to drag onto. */
  targets: DropTargets;
  /** The frame has its document: other tools may add sheets of their own. */
  onFrame?: (doc: Document) => void;
  /** H: hide the selected parts while editing. */
  onHide?: () => void;
}

export function Canvas({ canvas, field, title, language, rightToLeft = false, devices, text, draw, targets, onFrame, onHide }: CanvasProps) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const device = useDesign((state) => state.device);
  const top = useDesign((state) => state.doc.top);
  const page = useDesign((state) => (state.doc.off ? undefined : state.doc.page));
  /** As `isDesigned` of the public page has it: with the design off, only parts it has alone. */
  const drawnAsDesigned = useDesign((state) => isDrawnAsDesigned(state.doc));
  const pane = useRef<HTMLDivElement>(null);
  const [frame, setFrame] = useState<HTMLIFrameElement | null>(null);
  const [overlay, setOverlay] = useState<OverlayHandle | null>(null);
  const [body, setBody] = useState<HTMLElement | null>(null);
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const [room, setRoom] = useState({ width: WIDE, height: 600 });
  const width = widthOf(device, devices, room.width);
  const scale = Math.min(1, room.width / width);

  // The frame's size, from the room there is.
  useLayoutEffect(() => {
    const element = pane.current;
    if (element === null) {
      return;
    }
    const measure = () => {
      if (element.clientWidth > 0) {
        setRoom({ width: element.clientWidth, height: element.clientHeight });
      }
    };
    measure();
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const watch = new ResizeObserver(measure);
    watch.observe(element);
    return () => {
      watch.disconnect();
    };
  }, []);
  useLayoutEffect(() => {
    // Sizes go through the style object: a style attribute would be refused.
    const style = frame?.style;
    style?.setProperty("width", `${width}px`);
    style?.setProperty("height", `${room.height / scale}px`);
    style?.setProperty("transform", scale === 1 ? "none" : `scale(${scale})`);
    style?.setProperty("left", `${Math.max(0, (room.width - width * scale) / 2)}px`);
  }, [frame, width, scale, room]);
  // A panel that opens below takes half of the room: what it is about stays in sight.
  const roomBefore = useRef(room.height);
  useEffect(() => {
    const shrunk = room.height < roomBefore.current;
    roomBefore.current = room.height;
    const { head } = store.get();
    if (shrunk && head !== null && root !== null) {
      elementOf(root, head)?.scrollIntoView({ block: "nearest" });
    }
  }, [room.height, store, root]);

  const fill = (doc: Document) => {
    doc.documentElement.lang = language;
    doc.documentElement.dir = rightToLeft ? "rtl" : "ltr";
    linkSheets(doc, canvas.app === "" ? appSheet() : canvas.app, canvas.sheets);
    const looks = new LiveLooks(new LiveSheet(doc), devices);
    new LiveSheet(doc).set("controls", CONTROLS_SHEET);
    looks.update(store.doc);
    // Before React draws: a new part has its look when it is first shown.
    looksRef.current?.();
    let drawn = store.doc;
    looksRef.current = store.subscribe(() => {
      if (store.doc !== drawn) {
        drawn = store.doc;
        looks.update(drawn);
      }
    });
    onFrame?.(doc);
    setBody(doc.body);
  };
  const liveSheets = useLiveSheets();
  useEffect(() => {
    if (body !== null && liveSheets.length > 0) {
      syncStyles(body.ownerDocument, [...canvas.sheets, ...liveSheets.filter((sheet) => !canvas.sheets.includes(sheet))]);
    }
  }, [body, canvas.sheets, liveSheets]);
  const looksRef = useRef<(() => void) | null>(null);
  useEffect(
    () => () => {
      looksRef.current?.();
      looksRef.current = null;
    },
    [],
  );

  const target = useMemo<DropTarget | null>(
    () =>
      root === null || frame === null
        ? null
        : {
            frame,
            // As it is drawn now, not as it was when this was made.
            scale: () => frame.getBoundingClientRect().width / frame.offsetWidth,
            measure: (moving) => (moving.length === 0 ? new Places(root, store.doc, [], 1, 1) : placesForMove(root, store.doc, moving)),
            show: (drop) => overlay?.line(drop?.line ?? null),
            scroll: (by) => {
              root.ownerDocument.defaultView?.scrollBy(0, by);
            },
          },
    [root, store, frame, overlay],
  );
  useEffect(() => {
    targets.set(target);
    actions.setRoot(root);
    return () => {
      targets.set(null);
      actions.setRoot(null);
    };
  }, [target, targets, actions, root]);

  const focus = useCallback(() => {
    overlay?.focus();
  }, [overlay]);
  useEffect(() => (overlay === null ? undefined : actions.onFocus("canvas", focus)), [actions, focus, overlay]);

  // What was chosen by keys, by the structure list or by undo is brought into view.
  useEffect(() => {
    let head = store.get().head;
    return store.subscribe(() => {
      const next = store.get().head;
      if (next !== head) {
        head = next;
        if (next !== null && root !== null) {
          actions.reveal(next);
          // After React has drawn it.
          root.ownerDocument.defaultView?.requestAnimationFrame(() => {
            elementOf(root, next)?.scrollIntoView({ block: "nearest", inline: "nearest" });
          });
        }
      }
    });
  }, [store, root, actions]);

  /** Open the menu at a point of the frame's window. */
  const menuAt = (x: number, y: number) => {
    const box = frame?.getBoundingClientRect();
    if (box !== undefined) {
      actions.openMenu({ x: box.left + x * scale, y: box.top + y * scale }, focus);
    }
  };
  const menuOf = (element: Element) => {
    const box = element.getBoundingClientRect();
    menuAt(box.left, box.bottom);
  };
  const editText = () => {
    const { head, doc } = store.get();
    const node = head === null ? undefined : doc.nodes.get(head);
    if (node === undefined) {
      actions.choose(store.neighbour("first"));
    } else if (isEditedInPlace(node.part)) {
      store.edit(node.id);
    } else {
      // Its content is in the panel beside.
      actions.focus("right");
    }
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.defaultPrevented) {
      // The text being edited had a use for it (Enter ends a button's text, and must not begin it again).
      return;
    }
    if (store.get().editing !== null) {
      if (event.key === "Escape" || (event.key === "Tab" && !event.shiftKey)) {
        event.preventDefault();
        event.stopPropagation();
        store.edit(null);
        focus();
      }
      return;
    }
    if (event.key === "Tab") {
      // One stop: whatever could take focus inside the page is passed over.
      event.preventDefault();
      actions.focusNext("canvas", event.shiftKey);
      return;
    }
    const openMenu = () => {
      const { head } = store.get();
      const element = head === null || root === null ? null : elementOf(root, head);
      if (element !== null) {
        const box = element.getBoundingClientRect();
        menuAt(Math.max(0, box.left), Math.max(0, box.top));
      }
    };
    if (canvasArrow(event, actions, rightToLeft) || partKey(event, actions, { rightToLeft, openMenu, edit: editText, hide: onHide })) {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  // The panel at the side lies beside its button, not in it (`data-inside`).
  const partOfElement = (element: Element) => {
    const part = element.closest("[data-part], [data-inside]");
    return part?.getAttribute("data-part") ?? part?.getAttribute("data-inside") ?? null;
  };
  const partOfEvent = (event: { target: EventTarget }) => partOfElement(event.target as Element);
  const isControl = (event: { target: EventTarget }) => (event.target as Element).closest("[data-canvas-control]") !== null;

  const onClickCapture = (event: MouseEvent) => {
    if (isControl(event)) {
      return;
    }
    const id = partOfEvent(event);
    const { editing } = store.get();
    if (editing !== null && id === editing) {
      // The words of a link are edited; it leads nowhere meanwhile.
      if ((event.target as Element).closest("a[href]") !== null) {
        event.preventDefault();
      }
      return;
    }
    // Links and forms do nothing here; a click selects.
    event.preventDefault();
    event.stopPropagation();
    if (body !== null && wasDragged(body.ownerDocument)) {
      return;
    }
    if (id === null) {
      store.select([]);
    } else if (event.shiftKey || event.ctrlKey || event.metaKey) {
      actions.toggle(id);
    } else {
      actions.choose(id);
    }
    // A tab's title, an arrow, a button that turns: it shows what it would show visitors.
    const opener = (event.target as Element).closest("[data-opens]");
    if (id !== null && opener !== null && partOfElement(opener) === id) {
      actions.open(id, Number(opener.getAttribute("data-opens")));
    }
    focus();
  };
  const onDoubleClick = (event: MouseEvent) => {
    const id = isControl(event) ? null : partOfEvent(event);
    const node = id === null ? undefined : store.doc.nodes.get(id);
    if (node !== undefined && isEditedInPlace(node.part) && store.get().editing !== node.id) {
      store.edit(node.id);
      // Of several texts, a list's or a table's, the one that was pressed takes the caret.
      const pressed = (event.target as Element).closest("li, td, th");
      pressed?.ownerDocument.defaultView?.requestAnimationFrame(() => {
        const text = pressed.querySelector<HTMLElement>(".composer__text");
        if (text !== null) {
          text.focus();
          selectText(text, text.textContent.length);
        }
      });
    }
  };
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    const { editing } = store.get();
    const id = partOfEvent(event);
    // Fingers scroll; they drag by the handle.
    if (isControl(event) || event.button !== 0 || event.pointerType === "touch" || target === null || root === null || (editing !== null && id === editing)) {
      return;
    }
    const holds = id !== null && (store.doc.nodes.get(id)?.slots.length ?? 0) > 0;
    if (id !== null && !holds && store.mayDesign) {
      const { selected } = store.get();
      const moving = selected.includes(id) ? selected : [id];
      dragParts(event.nativeEvent, event.currentTarget, target, {
        moving,
        label: moving.length > 1 ? t("admin-design-parts-count", { count: moving.length }) : shortName(t, store.doc, id),
        late: true,
        begin: () => {
          store.select(moving, id);
        },
        drop: (to) => {
          if (to !== null) {
            actions.move(moving, to);
          }
          focus();
        },
      });
      return;
    }
    // From the page itself, or the ground of a box: a rectangle that selects.
    let from: Point | null = null;
    const first = { x: event.clientX, y: event.clientY };
    let chosen: string[] = [];
    followPointer(event.nativeEvent, event.currentTarget, target.frame, target.scale, {
      late: true,
      start: () => {
        const view = root.ownerDocument.defaultView;
        from = { x: first.x + (view?.scrollX ?? 0), y: first.y + (view?.scrollY ?? 0) };
        return true;
      },
      move: (point) => {
        const at = toCanvas(point, target);
        if (at !== null && from !== null) {
          const box = { left: Math.min(from.x, at.x), top: Math.min(from.y, at.y), right: Math.max(from.x, at.x), bottom: Math.max(from.y, at.y) };
          overlay?.area(box);
          chosen = partsIn(root, store.doc, box);
        }
      },
      drop: () => {
        actions.chooseAll(chosen);
        focus();
      },
      end: () => overlay?.area(null),
    });
  };

  const onFocusCapture = (event: FocusEvent) => {
    // Tab from a panel may land on a link of the page: the canvas itself takes it.
    if (store.get().editing === null && !isControl(event)) {
      focus();
    }
  };

  return (
    <div className="design-canvas" ref={pane}>
      <iframe
        ref={setFrame}
        className="design-canvas__frame"
        title={t("admin-design-canvas")}
        srcDoc={FRAME_DOCUMENT}
        onLoad={(event) => {
          const doc = event.currentTarget.contentDocument;
          if (doc !== null) {
            fill(doc);
          }
        }}
      />
      {body !== null &&
        createPortal(
          // The keys and the pointer of the whole page are handled here; the stop for both is in the overlay.
          <div
            role="presentation"
            className="canvas-page"
            onKeyDown={onKeyDown}
            onClickCapture={onClickCapture}
            onAuxClick={(event) => {
              // The middle button would open a link in a new tab.
              event.preventDefault();
            }}
            onDoubleClick={onDoubleClick}
            onPointerDown={onPointerDown}
            onFocusCapture={onFocusCapture}
            onSubmit={(event) => {
              event.preventDefault();
            }}
            onDragStart={(event) => {
              event.preventDefault();
            }}
            onContextMenu={(event) => {
              const id = partOfEvent(event);
              if (store.get().editing !== null && id === store.get().editing) {
                return;
              }
              event.preventDefault();
              if (id !== null && !store.get().selected.includes(id)) {
                actions.choose(id);
              }
              menuAt(event.clientX, event.clientY);
            }}
          >
            <Shell canvas={canvas} title={title} field={field} page={page}>
              <div className={cx("composition", drawnAsDesigned && "composition--designed")} ref={setRoot}>
                {top.length === 0 ? <EmptySlot place={{ parent: null, slot: 0, index: 0 }} /> : <SlotParts ids={top} draw={draw} rules={text} />}
              </div>
            </Shell>
            {root !== null && target !== null && <Overlay ref={setOverlay} root={root} scale={scale} target={target} openMenu={menuOf} />}
          </div>,
          body,
        )}
    </div>
  );
}
