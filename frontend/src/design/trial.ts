/**
 * The designer without a site behind it: what stands in the place of all that needs one. A site's
 * designer has none of it. Whoever puts the designer on such a page gives the pieces
 * (`demo/main.tsx`), so that a site's own build carries neither them nor their words.
 */
import { createContext, useContext, type ComponentType } from "react";
import type { Saver } from "./save/saver";

export interface Trial {
  /** The page's own name in the window's title. */
  title: string;
  /** Where the cross in the bar leads, and what it says. */
  back: { href: string; label: string };
  /** Milliseconds from a change to its keeping. */
  saveAfter: number;
  /** Over the page: what a visitor can do here. */
  Line: ComponentType<{ small: boolean }>;
  /** In the place of Preview and Publish. */
  Ways: ComponentType;
  /** In the place of what is said of saving. */
  Status: ComponentType<{ saver: Saver }>;
  /** In the place of bringing in a file from this computer. */
  OwnFiles: ComponentType;
}

const Context = createContext<Trial | null>(null);
export const TrialProvider = Context.Provider;
/** `null` in a site's designer. */
export const useTrial = (): Trial | null => useContext(Context);
