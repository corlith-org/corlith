/** What everything that moves by itself shares: the reader's wish for less motion, and the button that stops it. Below it, what parts that open share. */
import { useEffect, useState, type RefObject } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import type { IconChoice, WindowRange } from "../../../types/design";
import { Icon } from "./Icon";
import type { Drawing } from "./drawing";

export const LESS_MOTION = "(prefers-reduced-motion: reduce)";

export function queryOf({ min, max }: WindowRange): string {
  return [...(min === undefined ? [] : [`(min-width: ${min}px)`]), ...(max === undefined ? [] : [`(max-width: ${max}px)`])].join(" and ") || "all";
}

/** Whether `query` holds in the window `anchor` is in; `null` until that is known, as on the server. */
export function useMatches(anchor: RefObject<Element | null>, query: string): boolean | null {
  const [matches, setMatches] = useState<boolean | null>(null);
  useEffect(() => {
    const list = anchor.current?.ownerDocument.defaultView?.matchMedia(query);
    if (list === undefined) {
      return;
    }
    const read = () => {
      setMatches(list.matches);
    };
    read();
    list.addEventListener("change", read);
    return () => {
      list.removeEventListener("change", read);
    };
  }, [anchor, query]);
  return matches;
}

/** Stops it and starts it again. */
export function Switch({ moves, onPress, className = "part-moving__switch" }: { moves: boolean; onPress: () => void; className?: string }) {
  const t = useT();
  return (
    <button type="button" className={cx("part-tool", className)} aria-label={t(moves ? "parts-pause" : "parts-play")} onClick={onPress}>
      <Icon icon={{ name: moves ? "pause" : "play" }} />
    </button>
  );
}

// What parts that open or turn have in common -------------------------------------------------

/** On the designer's canvas: the list of parts that a press shows. */
export const opens = ({ canvas }: Drawing, at: number) => (canvas === undefined ? undefined : { "data-opens": at });

/** What an entry of tabs, panels or a box with two sides is called. */
export function Title({ item }: { item: { title: string; icon?: IconChoice } }) {
  return (
    <>
      {item.icon && <Icon icon={item.icon} />}
      <span>{item.title}</span>
    </>
  );
}
