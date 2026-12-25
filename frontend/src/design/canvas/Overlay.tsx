/**
 * What the editor draws over the page: rings round what is selected, the handle, the width's
 * edge, the line of a place. It lies over the page and never in its flow, so pressing a part
 * moves nothing under the pointer. Drawn in the frame: no global `document` or `window`.
 */
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, type Ref } from "react";
import { useT } from "../../hooks/useMessages";
import { useActionsState, useDesignActions } from "../move/actions";
import { dragParts, wasDragged, type DropTarget } from "../move/drag";
import { WidthEdge } from "../move/WidthEdge";
import { useDesign, useDesignStore } from "../store/hooks";
import { placeAfter } from "../store/places";
import { fullName, shortName, whereText } from "../store/words";
import { boxOf, elementOf, placesForMove, type Box } from "./geometry";

export interface OverlayHandle {
  focus: () => void;
  /** Measure again and draw everything where it is now. */
  place: () => void;
  /** Draw the line of a place, or none. */
  line: (box: Box | null) => void;
  /** Draw the rectangle of a selection by dragging, or none. */
  area: (box: Box | null) => void;
}

function put(element: HTMLElement | null, box: Box | null, grow = 0): void {
  if (element === null) {
    return;
  }
  element.hidden = box === null;
  if (box !== null) {
    // Through the style object: a style attribute would be refused.
    element.style.setProperty("left", `${box.left - grow}px`);
    element.style.setProperty("top", `${box.top - grow}px`);
    element.style.setProperty("width", `${box.right - box.left + 2 * grow}px`);
    element.style.setProperty("height", `${box.bottom - box.top + 2 * grow}px`);
  }
}

export function Overlay({
  ref,
  root,
  scale,
  target,
  openMenu,
}: {
  ref: Ref<OverlayHandle>;
  /** The element that holds the page's parts. */
  root: HTMLElement;
  scale: number;
  target: DropTarget;
  /** Open the menu of the selected parts at the point of the frame where it belongs. */
  openMenu: (element: Element) => void;
}) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const selected = useDesign((state) => state.selected);
  const head = useDesign((state) => state.head);
  const editing = useDesign((state) => state.editing);
  const moving = useDesign((state) => state.moving);
  const version = useDesign((state) => state.version);
  const letters = useActionsState((state) => state.letters);
  const over = useRef<HTMLDivElement>(null);
  const holder = useRef<HTMLDivElement>(null);
  const tools = useRef<HTMLDivElement>(null);
  const line = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLDivElement>(null);
  /** The line of what is being dragged: it stays while the page changes its size under the pointer. */
  const dragged = useRef<Box | null>(null);

  const place = useCallback(() => {
    const layer = over.current;
    if (layer === null) {
      return;
    }
    const { selected: ids, head: first, moving: move, doc } = store.get();
    for (const id of ids) {
      const element = elementOf(root, id);
      put(layer.querySelector<HTMLElement>(`[data-ring="${id}"]`), element === null ? null : boxOf(element));
    }
    const element = first === null ? null : elementOf(root, first);
    const box = element === null ? null : boxOf(element);
    put(holder.current, box ?? { left: 0, top: 0, right: 1, bottom: 1 });
    if (tools.current !== null) {
      tools.current.hidden = box === null || move !== null;
      if (box !== null) {
        const height = tools.current.offsetHeight;
        // Above the part; inside its upper edge when there is no room above.
        const top = box.top - height >= 0 ? box.top - height : box.top;
        tools.current.style.setProperty("top", `${top}px`);
        tools.current.style.setProperty("left", `${Math.max(0, box.left)}px`);
      }
    }
    put(line.current, move === null ? dragged.current : placesForMove(root, doc, move.ids).lineOf(move.to));
    if (move !== null) {
      line.current?.scrollIntoView({ block: "nearest" });
    }
  }, [root, store]);

  useImperativeHandle(
    ref,
    () => ({
      focus: () => holder.current?.focus({ preventScroll: true }),
      place,
      line: (box) => {
        dragged.current = box;
        put(line.current, box);
      },
      area: (box) => {
        put(area.current, box);
      },
    }),
    [place],
  );

  useLayoutEffect(place, [place, selected, head, editing, moving, version, scale]);
  // Pictures and fonts arrive, a look changes, the page's words wrap differently.
  useEffect(() => {
    const view = root.ownerDocument.defaultView;
    if (view === null) {
      return;
    }
    const watch = new view.ResizeObserver(place);
    watch.observe(root);
    const element = head === null ? null : elementOf(root, head);
    if (element !== null) {
      watch.observe(element);
    }
    return () => {
      watch.disconnect();
    };
  }, [root, place, head, version]);
  useEffect(() => {
    // Controls keep their size however small the page is drawn.
    over.current?.style.setProperty("--canvas-unit", String(1 / scale));
  }, [scale]);

  const { doc } = store;
  const label =
    head === null
      ? t("admin-design-canvas-empty-selection", { count: doc.nodes.size })
      : selected.length > 1
        ? t("admin-design-said-count", { count: selected.length })
        : `${fullName(t, doc, head)}, ${whereText(t, doc, head)}`;
  const name = head === null ? "" : shortName(t, doc, head);
  return (
    <div className="canvas-over" ref={over} data-canvas-control="">
      {selected.map((id) => (
        <div key={id} data-ring={id} className={id === head ? "canvas-ring canvas-ring--head" : "canvas-ring"} data-moving={moving === null ? undefined : ""} hidden />
      ))}
      {/* The one stop of the canvas in the tab order; its keys are handled by `Canvas`, round all of the page. `application`: a screen reader hands the arrow keys on. */}
      <div
        ref={holder}
        className="canvas-focus"
        role="application"
        aria-label={label}
        aria-roledescription={t("admin-design-canvas")}
        aria-keyshortcuts={letters ? "Enter Delete M W Shift+F10" : "Enter Delete Shift+F10"}
        // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- an application takes focus and keys; this is the canvas's only stop.
        tabIndex={0}
      />
      {head !== null && editing === null && (
        <div ref={tools} className="canvas-tools">
          {store.mayDesign && (
            <button
              type="button"
              tabIndex={-1}
              className="canvas-tools__move"
              aria-label={t("admin-design-move-part", { name })}
              onPointerDown={(event) => {
                event.preventDefault();
                dragParts(event.nativeEvent, event.currentTarget, target, {
                  moving: selected,
                  label: selected.length > 1 ? t("admin-design-parts-count", { count: selected.length }) : name,
                  drop: (to) => {
                    if (to !== null) {
                      actions.move(selected, to);
                    }
                    actions.focus("canvas");
                  },
                });
              }}
              onClick={(event) => {
                if (!wasDragged(event.currentTarget.ownerDocument)) {
                  actions.openMoveTo();
                }
              }}
            >
              <span aria-hidden="true">⠿</span> {selected.length > 1 ? t("admin-design-parts-count", { count: selected.length }) : name}
            </button>
          )}
          {store.mayDesign && (
            <button
              type="button"
              tabIndex={-1}
              aria-label={t("admin-design-add-after", { name })}
              onClick={() => {
                actions.addHere(placeAfter(store.doc, head));
              }}
            >
              <span aria-hidden="true">+</span>
            </button>
          )}
          <button
            type="button"
            tabIndex={-1}
            aria-label={t("admin-design-menu-of", { name })}
            aria-haspopup="menu"
            onClick={(event) => {
              openMenu(event.currentTarget);
            }}
          >
            <span aria-hidden="true">⋯</span>
          </button>
        </div>
      )}
      {head !== null && selected.length === 1 && editing === null && moving === null && store.mayDesign && !doc.follows && <WidthEdge id={head} root={root} target={target} version={version} />}
      <div ref={line} className="canvas-line" hidden />
      <div ref={area} className="canvas-area" hidden />
    </div>
  );
}
