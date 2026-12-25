import type { RenderField, RenderTree } from "../../../types/contract";
import type { ImageNode } from "../basic/drawing";

/** The first picture of `tree`, and the tree without it. */
export function pictureOf(tree: RenderTree): { picture: ImageNode | undefined; rest: RenderTree } {
  let picture: ImageNode | undefined;
  const without = (field: RenderField): RenderField => ({
    ...field,
    values: field.values.filter((node) => {
      if (picture !== undefined || node.kind !== "image") {
        return true;
      }
      picture = node;
      return false;
    }),
  });
  const items = tree.items
    .map((item) => (item.kind === "section" ? { ...item, items: item.items.map(without).filter(({ values }) => values.length > 0) } : without(item)))
    .filter((item) => (item.kind === "section" ? item.items.length > 0 : item.values.length > 0));
  return { picture, rest: { ...tree, items } };
}
