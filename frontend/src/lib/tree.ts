/**
 * Bounded trees edited with buttons (menus, term sets): where a node is, which moves are
 * possible within a depth limit, and the tree after a move. Generic over any node with an
 * `id` and `children`.
 */

export interface TreeNodeLike<T> {
  id: string;
  children: T[];
}

/** Where a node sits: its sibling list (named by the parent's id, `null` for the top level), index and depth (top level is 1). */
export interface Location<T> {
  parentId: string | null;
  index: number;
  depth: number;
  node: T;
}

export type MoveAction = "up" | "down" | "indent" | "outdent";

export function locateNode<T extends TreeNodeLike<T>>(tree: readonly T[], id: string, parentId: string | null = null, depth = 1): Location<T> | null {
  for (const [index, node] of tree.entries()) {
    if (node.id === id) {
      return { parentId, index, depth, node };
    }
    const inside = locateNode(node.children, id, node.id, depth + 1);
    if (inside !== null) {
      return inside;
    }
  }
  return null;
}

/** Levels in the subtree of `node`, counting `node` itself. */
export function subtreeHeight<T extends TreeNodeLike<T>>(node: T): number {
  return 1 + node.children.reduce((deepest, child) => Math.max(deepest, subtreeHeight(child)), 0);
}

/** How many nodes the tree holds. */
export function countNodes<T extends TreeNodeLike<T>>(tree: readonly T[]): number {
  return tree.reduce((total, node) => total + 1 + countNodes(node.children), 0);
}

function updateList<T extends TreeNodeLike<T>>(tree: T[], parentId: string | null, change: (list: T[]) => T[]): T[] {
  if (parentId === null) {
    return change(tree);
  }
  return tree.map((node) => (node.id === parentId ? { ...node, children: change(node.children) } : { ...node, children: updateList(node.children, parentId, change) }));
}

/** Which moves are possible for the node, given the deepest nesting allowed. */
export function possibleMoves<T extends TreeNodeLike<T>>(tree: readonly T[], id: string, maxDepth: number): Record<MoveAction, boolean> {
  const at = locateNode(tree, id);
  if (at === null) {
    return { up: false, down: false, indent: false, outdent: false };
  }
  const siblings = at.parentId === null ? tree : (locateNode(tree, at.parentId)?.node.children ?? []);
  return {
    up: at.index > 0,
    down: at.index < siblings.length - 1,
    indent: at.index > 0 && at.depth + subtreeHeight(at.node) <= maxDepth,
    outdent: at.parentId !== null,
  };
}

/** The tree after one move; unchanged when the move is impossible. */
export function moveNode<T extends TreeNodeLike<T>>(tree: T[], id: string, action: MoveAction, maxDepth: number): T[] {
  const at = locateNode(tree, id);
  if (at === null || !possibleMoves(tree, id, maxDepth)[action]) {
    return tree;
  }
  const { parentId, index, node } = at;
  switch (action) {
    case "up":
    case "down": {
      const other = action === "up" ? index - 1 : index + 1;
      return updateList(tree, parentId, (list) => {
        const next = [...list];
        const moved = next[other];
        if (moved !== undefined) {
          next[other] = node;
          next[index] = moved;
        }
        return next;
      });
    }
    case "indent":
      return updateList(tree, parentId, (list) => {
        const previous = list[index - 1];
        if (previous === undefined) {
          return list;
        }
        return [...list.slice(0, index - 1), { ...previous, children: [...previous.children, node] }, ...list.slice(index + 1)];
      });
    case "outdent": {
      if (parentId === null) {
        return tree;
      }
      const parent = locateNode(tree, parentId);
      if (parent === null) {
        return tree;
      }
      const without = updateList(tree, parentId, (list) => list.filter((child) => child.id !== id));
      return updateList(without, parent.parentId, (list) => {
        const after = list.findIndex((sibling) => sibling.id === parentId);
        return [...list.slice(0, after + 1), node, ...list.slice(after + 1)];
      });
    }
  }
}

/** The tree with `change` applied to the node `id`. */
export function updateNode<T extends TreeNodeLike<T>>(tree: T[], id: string, change: (node: T) => T): T[] {
  return tree.map((node) => (node.id === id ? change(node) : { ...node, children: updateNode(node.children, id, change) }));
}

/** The tree without the node `id` (and the nodes below it). */
export function removeNode<T extends TreeNodeLike<T>>(tree: T[], id: string): T[] {
  return tree.filter((node) => node.id !== id).map((node) => ({ ...node, children: removeNode(node.children, id) }));
}

/** Every node with its parent's id and its position among its siblings, in tree order. */
export function placements<T extends TreeNodeLike<T>>(tree: readonly T[], parentId: string | null = null): { id: string; parent: string | null; weight: number }[] {
  return tree.flatMap((node, position) => [{ id: node.id, parent: parentId, weight: position }, ...placements(node.children, node.id)]);
}
