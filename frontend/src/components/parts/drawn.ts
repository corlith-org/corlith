import type { DesignedKind } from "../../types/design";

/**
 * The kinds a visitor is shown whole. The designer offers no others; `live/live.test.tsx` holds this
 * list to what is drawn. Whoever draws another kind adds it here.
 */
export const DRAWN: readonly DesignedKind[] = [
  ...(["paragraph", "heading", "list", "quote", "code", "separator", "image", "file", "embed", "table", "columns", "group"] as const),
  ...(["box", "spacer", "button", "icon", "icon_list", "notice", "video", "audio", "shape_text", "gallery", "compare", "map"] as const),
  ...(["tabs", "accordion", "slides", "flip", "side_panel", "hint", "counter", "progress", "rating", "countdown", "chart", "changing_text"] as const),
  ...(["listing", "menu", "terms", "search", "trail", "site", "item"] as const),
];
