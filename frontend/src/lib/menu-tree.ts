import type { MenuLinkInput } from "../types/contract";
import { countNodes, locateNode, moveNode, possibleMoves, removeNode, subtreeHeight, updateNode, type MoveAction } from "./tree";

export type { MoveAction } from "./tree";

/** Where a link sits: its sibling list (named by the parent's id, `null` for the top level), index and depth (top level is 1). */
export interface Location {
  parentId: string | null;
  index: number;
  depth: number;
  link: MenuLinkInput;
}

export function locate(tree: readonly MenuLinkInput[], id: string): Location | null {
  const found = locateNode(tree, id);
  return found === null ? null : { parentId: found.parentId, index: found.index, depth: found.depth, link: found.node };
}

/** Levels in the subtree of `link`, counting `link` itself. */
export function height(link: MenuLinkInput): number {
  return subtreeHeight(link);
}

/** How many links the tree holds. */
export function countLinks(tree: readonly MenuLinkInput[]): number {
  return countNodes(tree);
}

/** Which moves are possible for the link, given the deepest nesting allowed. */
export function availableMoves(tree: readonly MenuLinkInput[], id: string, maxDepth: number): Record<MoveAction, boolean> {
  return possibleMoves(tree, id, maxDepth);
}

/** The tree after one move; unchanged when the move is impossible. */
export function applyMove(tree: MenuLinkInput[], id: string, action: MoveAction, maxDepth: number): MenuLinkInput[] {
  return moveNode(tree, id, action, maxDepth);
}

/** The tree with `change` applied to the link `id`. */
export function updateLink(tree: MenuLinkInput[], id: string, change: (link: MenuLinkInput) => MenuLinkInput): MenuLinkInput[] {
  return updateNode(tree, id, change);
}

/** The tree without the link `id` (and the links below it). */
export function removeLink(tree: MenuLinkInput[], id: string): MenuLinkInput[] {
  return removeNode(tree, id);
}

const GENERATED_ID = /^link-(\d+)$/;

/** An id (`link-<n>`, within `[a-z0-9_-]`) that no link of the tree has. */
export function nextLinkId(tree: readonly MenuLinkInput[]): string {
  let highest = 0;
  const visit = (links: readonly MenuLinkInput[]) => {
    for (const link of links) {
      const found = GENERATED_ID.exec(link.id);
      if (found?.[1] !== undefined) {
        highest = Math.max(highest, Number(found[1]));
      }
      visit(link.children);
    }
  };
  visit(tree);
  return `link-${String(highest + 1)}`;
}

/** Every `weight` set to the link's position among its siblings. */
export function withWeights(tree: readonly MenuLinkInput[]): MenuLinkInput[] {
  return tree.map((link, position) => ({ ...link, weight: position, children: withWeights(link.children) }));
}
