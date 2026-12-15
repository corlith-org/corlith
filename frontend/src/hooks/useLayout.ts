import { usePage } from "@inertiajs/react";
import type { Layout } from "../types/contract";

/** The public-page layout data of the current page; `undefined` where the server sends none (the `Error` page). */
export function useLayout(): Layout | undefined {
  const props: Record<string, unknown> = usePage().props;
  const layout = props.layout;
  return typeof layout === "object" && layout !== null ? (layout as Layout) : undefined;
}
