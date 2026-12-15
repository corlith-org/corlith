import { useRef, useState } from "react";
import { moveItem, removeItem } from "../lib/array";

export interface ListKeys {
  /** One stable React key per item. */
  keys: string[];
  /** Append a key and return it. */
  add: () => string;
  remove: (index: number) => void;
  move: (from: number, to: number) => void;
}

/**
 * Stable keys for an editable list whose items have no identity of their own, so that
 * reordering moves DOM nodes (keeping focus and local input state) instead of re-using them.
 */
export function useListKeys(length: number): ListKeys {
  const counter = useRef(length);
  const [keys, setKeys] = useState(() => Array.from({ length }, (_, i) => `item-${i}`));
  const next = (): string => `item-${counter.current++}`;
  // If the list changed length behind our back (e.g. replaced by server input), pad or trim.
  const effective =
    keys.length === length
      ? keys
      : Array.from({ length }, (_, i) => keys[i] ?? `extra-${i}`);
  return {
    keys: effective,
    add: () => {
      const key = next();
      setKeys([...effective, key]);
      return key;
    },
    remove: (index) => {
      setKeys(removeItem(effective, index));
    },
    move: (from, to) => {
      setKeys(moveItem(effective, from, to));
    },
  };
}
