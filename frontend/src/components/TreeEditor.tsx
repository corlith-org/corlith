import { useEffect, useRef, type ReactNode, type RefObject } from "react";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import { locateNode, moveNode, possibleMoves, type MoveAction, type TreeNodeLike } from "../lib/tree";
import { Button } from "./Button";

const MOVES: { action: MoveAction; label: string }[] = [
  { action: "up", label: messageId("admin-menus-tree-up") },
  { action: "down", label: messageId("admin-menus-tree-down") },
  { action: "indent", label: messageId("admin-menus-tree-indent") },
  { action: "outdent", label: messageId("admin-menus-tree-outdent") },
];

/** Enter in a text box of the editor must not submit the form it sits in. */
function keepFormUnsubmitted(event: KeyboardEvent): void {
  const { target } = event;
  if (event.key === "Enter" && target instanceof HTMLInputElement && target.type !== "checkbox") {
    event.preventDefault();
  }
}

/** Keep Enter in the text boxes inside `root` from submitting the surrounding form. */
export function useKeepFormUnsubmitted(root: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    const element = root.current;
    element?.addEventListener("keydown", keepFormUnsubmitted);
    return () => {
      element?.removeEventListener("keydown", keepFormUnsubmitted);
    };
  }, [root]);
}

export interface TreeEditorProps<T extends TreeNodeLike<T>> {
  nodes: T[];
  onChange: (nodes: T[]) => void;
  /** Deepest nesting allowed (the top level is 1). */
  maxDepth: number;
  /** What a node is called in labels ("Link", "Term"). */
  noun: string;
  /** A node's name, for labels and announcements. */
  name: (node: T) => string;
  /** What the row shows beside the name. */
  summary?: (node: T) => ReactNode;
  /** More buttons of a row (they should carry `data-node={node.id}` to keep focus). */
  actions?: (node: T) => ReactNode;
  /** Shown below a row (an inline editor). */
  details?: (node: T) => ReactNode;
  /** An error shown with a row. */
  error?: (node: T) => string | undefined;
  /** Says where a moved node went (the caller's live region shows it). */
  announce: (message: string) => void;
  /** Moves are offered (`false`: the tree is shown read-only). */
  movable?: boolean;
}

/**
 * Edit a tree with buttons only (no dragging): every node has move up, move down, indent and
 * outdent buttons, disabled when the move is impossible. Focus stays on the button pressed (or
 * moves to the node's first usable one), and `announce` says where the node went.
 */
export function TreeEditor<T extends TreeNodeLike<T>>({
  nodes,
  onChange,
  maxDepth,
  noun,
  name,
  summary,
  actions,
  details,
  error,
  announce,
  movable = true,
}: TreeEditorProps<T>) {
  const t = useT();
  const root = useRef<HTMLDivElement>(null);
  const refocus = useRef<{ id: string; action: string } | null>(null);

  // A moved node may be a new element (indent and outdent change its parent): put focus back
  // on the same button, or on the node's first usable button when that one is now disabled.
  useEffect(() => {
    const wanted = refocus.current;
    refocus.current = null;
    if (wanted === null || root.current === null) {
      return;
    }
    const buttons = [...root.current.querySelectorAll<HTMLButtonElement>("button[data-node]")].filter((button) => button.dataset.node === wanted.id);
    const target = buttons.find((button) => button.dataset.action === wanted.action && !button.disabled) ?? buttons.find((button) => !button.disabled);
    target?.focus();
  }, [nodes]);

  useKeepFormUnsubmitted(root);

  const move = (id: string, action: MoveAction) => {
    const next = moveNode(nodes, id, action, maxDepth);
    const at = locateNode(next, id);
    if (next === nodes || at === null) {
      return;
    }
    const parent = at.parentId === null ? null : locateNode(next, at.parentId);
    const siblings = parent === null ? next.length : parent.node.children.length;
    const place = { position: at.index + 1, count: siblings };
    const where =
      parent === null ? t("admin-menus-tree-where-top", place) : t("admin-menus-tree-where-below", { ...place, parent: name(parent.node) });
    announce(t("admin-menus-tree-moved", { name: name(at.node), direction: action === "up" || action === "down" ? action : action === "indent" ? "in" : "out", where }));
    refocus.current = { id, action };
    onChange(next);
  };

  const renderList = (list: readonly T[]): ReactNode => (
    <ul className="menu-tree">
      {list.map((node) => {
        const moves = possibleMoves(nodes, node.id, maxDepth);
        const label = name(node);
        const problem = error?.(node);
        return (
          <li key={node.id} className="menu-tree__item">
            <div className="menu-tree__row" role="group" aria-label={`${noun} ${label}`}>
              <div className="menu-tree__summary">
                <strong>{label}</strong> {summary?.(node)}
              </div>
              <div className="reorder">
                {movable &&
                  MOVES.map(({ action, label: verb }) => (
                    <Button
                      key={action}
                      variant="ghost"
                      data-node={node.id}
                      data-action={action}
                      aria-label={t("admin-menus-tree-move-label", { verb: t(verb), label })}
                      disabled={!moves[action]}
                      onClick={() => {
                        move(node.id, action);
                      }}
                    >
                      {t(verb)}
                    </Button>
                  ))}
                {actions?.(node)}
              </div>
              {problem !== undefined && problem !== "" && (
                <p className="field__error" role="alert">
                  {problem}
                </p>
              )}
            </div>
            {details?.(node)}
            {node.children.length > 0 && renderList(node.children)}
          </li>
        );
      })}
    </ul>
  );

  return <div ref={root}>{renderList(nodes)}</div>;
}
