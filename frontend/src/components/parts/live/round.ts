/** What a page is in, for the parts that show it: its menus, the way to it, and the site's logo. */
import { createContext, use } from "react";
import { useShared } from "../../../hooks/useShared";
import type { Layout, ThemeLogo } from "../../../types/contract";

export interface Round {
  layout: Pick<Layout, "menus" | "breadcrumbs"> | undefined;
  logo: ThemeLogo | null;
}

/** On the designer's canvas, whose page is the editor: what a visitor of the page is sent. */
export const RoundContext = createContext<Round | null>(null);

export function useRound(): Round {
  const shared = useShared() as ReturnType<typeof useShared> & { layout?: Round["layout"] };
  return use(RoundContext) ?? { layout: shared.layout, logo: shared.theme?.logo ?? null };
}
