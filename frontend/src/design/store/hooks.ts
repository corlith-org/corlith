import { createContext, useCallback, useContext, useSyncExternalStore } from "react";
import type { PartDesign } from "../../types/design";
import type { PartNode } from "./document";
import type { DesignStore, EditorState } from "./store";

const StoreContext = createContext<DesignStore | null>(null);

/** Gives the panels and the canvas their store. */
export const DesignStoreProvider = StoreContext.Provider;

export function useDesignStore(): DesignStore {
  const store = useContext(StoreContext);
  if (store === null) {
    throw new Error("no page is being designed here");
  }
  return store;
}

/** One value of the state; the component draws again when it is another. `choose` must not make new objects. */
export function useDesign<T>(choose: (state: EditorState) => T): T {
  const store = useDesignStore();
  return useSyncExternalStore(store.subscribe, () => choose(store.get()));
}

/** Part `id`; draws again only when the part itself, its order of parts or its look changes. */
export function usePart(id: string): PartNode | undefined {
  const store = useDesignStore();
  const subscribe = useCallback((listener: () => void) => store.subscribePart(id, listener), [store, id]);
  return useSyncExternalStore(subscribe, () => store.get().doc.nodes.get(id));
}

/** `design.parts.<id>`. */
export function usePartDesign(id: string): PartDesign | undefined {
  const store = useDesignStore();
  const subscribe = useCallback((listener: () => void) => store.subscribePart(id, listener), [store, id]);
  return useSyncExternalStore(subscribe, () => store.get().doc.entries.get(id));
}

export function useIsEditing(id: string): boolean {
  const store = useDesignStore();
  const subscribe = useCallback((listener: () => void) => store.subscribePart(id, listener), [store, id]);
  return useSyncExternalStore(subscribe, () => store.get().editing === id);
}
