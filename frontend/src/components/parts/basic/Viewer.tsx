import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type TouchEvent } from "react";
import { useT } from "../../../hooks/useMessages";
import type { FileView } from "../../../types/contract";
import type { ImageNode } from "./drawing";
import { Icon } from "./Icon";
import { SharedSheet } from "./PartsSheet";
import { Picture } from "./Picture";

/** Something shown large: a picture, or anything else under a title. */
export type LargeItem = { caption?: ReactNode } & ({ node: ImageNode; view: FileView } | { title: string; content: ReactNode });

/** How far a finger goes before it is a swipe, in pixels. */
const SWIPE = 40;

const nameOf = (item: LargeItem | undefined): string => (item === undefined ? "" : "node" in item ? item.node.alt : item.title);

/**
 * Pictures over the page, one at a time. A native modal dialog: the browser keeps focus inside,
 * closes it with Escape and gives focus back. Arrow keys go to the next picture.
 */
export function Viewer({ items, at: start, onClose }: { items: readonly LargeItem[]; at: number; onClose: () => void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const [at, setAt] = useState(start);
  const from = useRef<{ x: number; y: number } | null>(null);
  const item = items[at];
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    // Closed before it goes, so that focus returns to where it was.
    return () => element?.close();
  }, []);
  const step = (by: number) => {
    setAt((now) => (now + by + items.length) % items.length);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    // The keys of a player inside are its own.
    if (items.length > 1 && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      const back = event.currentTarget.matches(":dir(rtl)") ? "ArrowRight" : "ArrowLeft";
      step(event.key === back ? -1 : 1);
    }
  };
  /** A finger drawn across goes to the next one, as in every album; a player keeps its own touches. */
  const onTouchStart = ({ touches, target }: TouchEvent) => {
    const [touch] = Array.from(touches);
    from.current = touches.length === 1 && touch !== undefined && !(target as Element).closest("video, audio") ? { x: touch.clientX, y: touch.clientY } : null;
  };
  const onTouchEnd = ({ changedTouches, currentTarget }: TouchEvent) => {
    const start = from.current;
    const [touch] = Array.from(changedTouches);
    from.current = null;
    if (start === null || touch === undefined || items.length < 2) {
      return;
    }
    const across = touch.clientX - start.x;
    if (Math.abs(across) > SWIPE && Math.abs(across) > 2 * Math.abs(touch.clientY - start.y)) {
      step((across < 0) !== currentTarget.matches(":dir(rtl)") ? 1 : -1);
    }
  };
  return (
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- arrow keys and swiping, beside the buttons that do the same
    <dialog ref={dialog} className="part-viewer" aria-label={nameOf(item) || t("parts-larger")} onClose={onClose} onKeyDown={onKeyDown} onTouchStart={onTouchStart} onTouchEnd={onTouchEnd}>
      <SharedSheet />
      <div className="part-viewer__bar">
        <p aria-live="polite">{items.length > 1 && t("parts-picture-of", { at: at + 1, total: items.length })}</p>
        {items.length > 1 && (
          <>
            <button type="button" className="part-tool" aria-label={t("common-previous")} onClick={() => { step(-1); }}>
              <Icon icon={{ name: "chevron-left" }} />
            </button>
            <button type="button" className="part-tool" aria-label={t("common-next")} onClick={() => { step(1); }}>
              <Icon icon={{ name: "chevron-right" }} />
            </button>
          </>
        )}
        <button type="button" className="part-tool" aria-label={t("common-close")} onClick={() => dialog.current?.close()}>
          <Icon icon={{ name: "cross" }} />
        </button>
      </div>
      {item !== undefined && (
        <figure className="part-viewer__item">
          {"node" in item ? <Picture key={at} node={{ ...item.node, rendition: undefined }} view={item.view} stretches /> : item.content}
          {item.caption !== undefined && <figcaption>{item.caption}</figcaption>}
        </figure>
      )}
    </dialog>
  );
}
