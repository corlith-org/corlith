/**
 * The edge of the selected part that changes its width: a separator with a value. By pointer it is
 * dragged; by keys (`W`, or the menu) the arrows change it, Shift for larger steps, Enter or Escape
 * goes back. The inspector's field takes a number. Drawn in the frame: no global `document` or `window`.
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../../hooks/useMessages";
import { boxOf, elementOf } from "../canvas/geometry";
import { useDesign, useDesignStore } from "../store/hooks";
import { shortName } from "../store/words";
import { useDesignActions } from "./actions";
import { followPointer, toCanvas, type DropTarget } from "./drag";
import { LEAST_WIDTH, MOST_WIDTH, shareSet, widthCommand } from "./width";

export function WidthEdge({ id, root, target, version }: { id: string; root: HTMLElement; target: DropTarget; version: number }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const device = useDesign((state) => state.device);
  const edge = useRef<HTMLDivElement>(null);
  const [measured, setMeasured] = useState(100);
  const share = shareSet(store.doc, id, device) ?? measured;

  useLayoutEffect(() => {
    const place = () => {
      const element = elementOf(root, id);
      const handle = edge.current;
      if (element === null || handle === null) {
        return;
      }
      const box = boxOf(element);
      handle.style.setProperty("left", `${isRightToLeft(root) ? box.left : box.right}px`);
      handle.style.setProperty("top", `${(box.top + box.bottom) / 2}px`);
      const holder = element.parentElement === null ? null : inner(element.parentElement);
      if (holder !== null && holder.width > 0) {
        setMeasured(Math.max(LEAST_WIDTH, Math.min(MOST_WIDTH, Math.round(((box.right - box.left) / holder.width) * 100))));
      }
    };
    place();
    const view = root.ownerDocument.defaultView;
    const element = elementOf(root, id);
    if (view === null || element === null) {
      return;
    }
    const watch = new view.ResizeObserver(place);
    watch.observe(element);
    watch.observe(root);
    return () => {
      watch.disconnect();
    };
  }, [id, root, version]);
  useEffect(() => actions.onFocus("width", () => edge.current?.focus({ preventScroll: true })), [actions]);

  const name = shortName(t, store.doc, id);
  const set = (next: number, gesture?: string) => {
    actions.run(widthCommand(id, device, next), { name: "width", gesture });
  };
  return (
    // A separator that can be moved is a control (ARIA 1.2), with keys and a value.
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <div
      ref={edge}
      className="canvas-width"
      role="separator"
      aria-orientation="vertical"
      aria-label={t("admin-design-width-of", { name })}
      aria-valuemin={LEAST_WIDTH}
      aria-valuemax={MOST_WIDTH}
      aria-valuenow={share}
      aria-valuetext={t("admin-design-percent", { value: share })}
      tabIndex={-1}
      onPointerDown={(event) => {
        event.preventDefault();
        event.currentTarget.focus({ preventScroll: true });
        const element = elementOf(root, id);
        const holder = element?.parentElement === null || element === null ? null : inner(element.parentElement);
        if (element === null || holder === null || holder.width <= 0) {
          return;
        }
        const own = boxOf(element);
        const reversed = isRightToLeft(root);
        let changed = false;
        const gesture = `width ${event.timeStamp}`;
        followPointer(event.nativeEvent, event.currentTarget, target.frame, target.scale, {
          start: () => {
            store.closeStep();
            return true;
          },
          move: (point) => {
            const at = toCanvas(point, target);
            if (at !== null) {
              set(((reversed ? own.right - at.x : at.x - own.left) / holder.width) * 100, gesture);
              changed = true;
            }
          },
          drop: () => undefined,
          end: (dropped) => {
            store.closeStep();
            if (!dropped && changed) {
              store.undo();
            }
          },
        });
      }}
      onKeyDown={(event) => {
        const step = event.shiftKey ? 10 : 1;
        const wider = isRightToLeft(root) ? "ArrowLeft" : "ArrowRight";
        const narrower = isRightToLeft(root) ? "ArrowRight" : "ArrowLeft";
        const next =
          event.key === wider || event.key === "ArrowUp"
            ? share + step
            : event.key === narrower || event.key === "ArrowDown"
              ? share - step
              : event.key === "Home"
                ? LEAST_WIDTH
                : event.key === "End"
                  ? MOST_WIDTH
                  : null;
        if (next !== null) {
          event.preventDefault();
          event.stopPropagation();
          set(next);
        } else if (event.key === "Enter" || event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          actions.focus("canvas");
        }
      }}
    />
  );
}

const isRightToLeft = (root: HTMLElement) => root.ownerDocument.defaultView?.getComputedStyle(root).direction === "rtl";

/** The room `element` gives what is in it. */
function inner(element: Element): { width: number } {
  const style = element.ownerDocument.defaultView?.getComputedStyle(element);
  const box = element.getBoundingClientRect();
  const sides = [style?.paddingLeft, style?.paddingRight, style?.borderLeftWidth, style?.borderRightWidth].reduce((sum, value) => sum + (Number.parseFloat(value ?? "0") || 0), 0);
  return { width: box.width - sides };
}
