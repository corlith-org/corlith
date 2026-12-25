/**
 * The page as a tree (the usual ARIA pattern): arrows go through it, Space selects several, Alt
 * with the arrows moves, dragging a row moves it. F2 gives a part a name, H puts it out of the way
 * while editing, and the field above finds parts by their name and words.
 */
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { Button } from "../../components/Button";
import { TextInput } from "../../components/inputs";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import type { Place } from "../../types/design";
import { placeProblem } from "../store/commands";
import { heightOf, holdersOf, inOrderOfPage, outermost, siblingsAt, type DesignDocument } from "../store/document";
import { useDesign, useDesignStore, usePart, usePartDesign } from "../store/hooks";
import { fullName, insideName, KIND_NAMES, shortName, wordsOf } from "../store/words";
import { useDesignActions } from "../move/actions";
import { followPointer, wasDragged, type DropTargets } from "../move/drag";
import { KindIcon } from "../move/icons";
import { partKey } from "../move/keys";
import { useHidden, useHiddenParts } from "./hidden";
import { EyeIcon, MarkIcon, marksOf, MARK_NAMES, OpenIcon, sayHidden } from "./marks";

interface Row {
  id: string;
  level: number;
  number: number;
  count: number;
  /** The column or item it is in, shown where one begins. */
  heading: string | null;
  open: boolean | null;
}

const ROW_HEIGHT = 32;

/** The rows shown: every part but those in closed ones; of `only`, when parts are looked for, those alone. */
function rowsOf(doc: DesignDocument, closed: ReadonlySet<string>, only: ReadonlySet<string> | null, name: (parent: string, slot: number) => string | null): Row[] {
  const rows: Row[] = [];
  const visit = (all: readonly string[], level: number, heading: string | null) => {
    const ids = only === null ? all : all.filter((id) => only.has(id));
    ids.forEach((id, index) => {
      const slots = doc.nodes.get(id)?.slots ?? [];
      const holds = slots.some((inside) => inside.some((one) => only === null || only.has(one)));
      const open = holds ? !closed.has(id) : null;
      rows.push({ id, level, number: index + 1, count: ids.length, heading: index === 0 ? heading : null, open });
      if (open === true) {
        slots.forEach((inside, slot) => {
          visit(inside, level + 1, slots.length > 1 ? name(id, slot) : null);
        });
      }
    });
  };
  visit(doc.top, 1, null);
  return rows;
}

const RowText = memo(function RowText({ id, heading }: { id: string; heading: string | null }) {
  const t = useT();
  const store = useDesignStore();
  const node = usePart(id);
  const entry = usePartDesign(id);
  if (node === undefined) {
    return null;
  }
  return (
    <>
      <KindIcon kind={node.part.kind} />
      <span className="design-tree__name">{fullName(t, store.doc, id)}</span>
      {marksOf(entry).map((mark) => (
        <span key={mark} className="design-tree__sign" title={t(MARK_NAMES[mark])}>
          <MarkIcon mark={mark} />
          <span className="visually-hidden">{t(MARK_NAMES[mark])}</span>
        </span>
      ))}
      {heading !== null && <span className="design-tree__slot">{heading}</span>}
    </>
  );
});

/** The name of a part, in the place of its row. Enter and leaving it keep the name, Escape does not. */
function NameField({ id, onDone }: { id: string; onDone: (name: string | null, focus: boolean) => void }) {
  const t = useT();
  const store = useDesignStore();
  const kind = store.doc.nodes.get(id)?.part.kind;
  const [name, setName] = useState(store.doc.entries.get(id)?.name ?? "");
  const field = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, []);
  const finish = (kept: string | null, focus: boolean) => {
    if (!done.current) {
      done.current = true;
      onDone(kept, focus);
    }
  };
  return (
    <input
      ref={field}
      className="input design-tree__rename"
      aria-label={t("admin-design-name-of", { name: shortName(t, store.doc, id) })}
      placeholder={kind === undefined ? undefined : t(KIND_NAMES[kind])}
      maxLength={128}
      value={name}
      onChange={(event) => { setName(event.target.value); }}
      onBlur={() => { finish(name, false); }}
      onKeyDown={(event) => {
        // Nothing typed here is a key of the list.
        event.stopPropagation();
        if (event.key === "Enter" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          finish(name, true);
        } else if (event.key === "Escape") {
          event.preventDefault();
          finish(null, true);
        }
      }}
    />
  );
}

/** The parts that `query` finds by name, kind or words, with all that hold them. */
function found(doc: DesignDocument, query: string, name: (id: string) => string): { ids: Set<string>; first: string | null; count: number } {
  const wanted = query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const ids = new Set<string>();
  let first: string | null = null;
  let count = 0;
  for (const id of inOrderOfPage(doc)) {
    const node = doc.nodes.get(id);
    const words = node === undefined ? "" : `${name(id)} ${wordsOf(node.part)}`.toLocaleLowerCase();
    if (wanted.every((word) => words.includes(word))) {
      first ??= id;
      count += 1;
      [id, ...holdersOf(doc, id)].forEach((one) => ids.add(one));
    }
  }
  return { ids, first, count };
}

export interface StructureListProps {
  rightToLeft: boolean;
  targets: DropTargets;
  /** The part whose name is being written. */
  renaming: string | null;
  onRename: (id: string | null) => void;
}

export function StructureList({ rightToLeft, targets, renaming, onRename }: StructureListProps) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const nodes = useDesign((state) => state.doc.nodes);
  const selected = useDesign((state) => state.selected);
  const head = useDesign((state) => state.head);
  const moving = useDesign((state) => state.moving);
  const hiddenParts = useHiddenParts();
  const hidden = useHidden();
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
  const [query, setQuery] = useState("");
  const find = query.trim();
  /** The row the keys go on from, when it is not the head of the selection (Space took it out). */
  const [cursor, setCursor] = useState<{ head: string | null; id: string } | null>(null);
  const tree = useRef<HTMLDivElement>(null);
  const mark = useRef<HTMLDivElement>(null);
  const matches = useMemo(() => (find === "" || nodes !== store.doc.nodes ? null : found(store.doc, find, (id) => `${shortName(t, store.doc, id)} ${t(KIND_NAMES[nodes.get(id)?.part.kind ?? "box"])}`)),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `t` is new each time and says the same.
    [find, nodes, store]);
  /** The holders of the selected part are open, whatever was closed; when parts are looked for, all are. */
  const rows = useMemo(() => {
    const { doc } = store;
    const shown = new Set(matches === null ? closed : []);
    if (head !== null) {
      holdersOf(doc, head).forEach((id) => shown.delete(id));
    }
    return nodes === doc.nodes ? rowsOf(doc, shown, matches?.ids ?? null, (parent, slot) => insideName(t, doc, parent, slot)) : [];
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `t` is new each time and says the same.
  }, [nodes, closed, head, store, matches]);
  const on = cursor !== null && cursor.head === head && nodes.has(cursor.id) ? cursor.id : head;
  const at = Math.max(0, rows.findIndex((row) => row.id === on));
  const current = rows[at];

  // Only the rows in sight are drawn, with some above and below.
  const [sight, setSight] = useState({ top: 0, height: 600 });
  const first = Math.max(0, Math.floor(sight.top / ROW_HEIGHT) - 10);
  const last = Math.min(rows.length, Math.ceil((sight.top + sight.height) / ROW_HEIGHT) + 10);

  useLayoutEffect(() => {
    const element = tree.current;
    if (element !== null && element.clientHeight > 0) {
      setSight({ top: element.scrollTop, height: element.clientHeight });
    }
  }, []);
  useLayoutEffect(() => {
    tree.current?.querySelector<HTMLElement>(".design-tree__rows")?.style.setProperty("height", `${rows.length * ROW_HEIGHT}px`);
    for (const element of tree.current?.querySelectorAll<HTMLElement>("[data-row]") ?? []) {
      element.style.setProperty("top", `${Number(element.dataset.row) * ROW_HEIGHT}px`);
    }
  });
  const reveal = (index: number) => {
    const element = tree.current;
    if (element !== null) {
      const top = index * ROW_HEIGHT;
      if (top < element.scrollTop) {
        element.scrollTop = top;
      } else if (top + ROW_HEIGHT > element.scrollTop + element.clientHeight) {
        element.scrollTop = top + ROW_HEIGHT - element.clientHeight;
      }
    }
  };
  useEffect(() => {
    reveal(at);
  }, [at]);
  useEffect(() => actions.onFocus("left", () => tree.current?.focus({ preventScroll: true })), [actions]);

  const go = (row: Row | undefined, extend: boolean) => {
    if (row === undefined) {
      return;
    }
    if (extend) {
      actions.toggle(row.id);
    } else {
      actions.choose(row.id);
    }
    setCursor({ head: store.get().head, id: row.id });
  };
  const toggleOpen = (id: string, open: boolean) => {
    const next = new Set(closed);
    if (open) {
      next.delete(id);
    } else {
      next.add(id);
      // What is closed cannot stay selected inside.
      if (head !== null && holdersOf(store.doc, head).includes(id)) {
        actions.choose(id);
      }
    }
    setClosed(next);
  };
  const holding = () => [...nodes.values()].filter((node) => node.slots.some((inside) => inside.length > 0)).map(({ id }) => id);
  const openAll = (open: boolean) => {
    if (!open && head !== null) {
      // What is closed cannot stay selected inside.
      const outer = holdersOf(store.doc, head).at(-1);
      if (outer !== undefined) {
        store.select([outer]);
      }
    }
    setClosed(new Set(open ? [] : holding()));
    actions.say(t(open ? "admin-design-said-all-open" : "admin-design-said-all-closed"));
  };
  const rename = (name: string | null, focus: boolean) => {
    if (renaming !== null && name !== null) {
      const now = store.doc.entries.get(renaming)?.name ?? "";
      const next = name.replace(/\p{Cc}/gu, " ").trim();
      if (next !== now && actions.run({ do: "set_part", id: renaming, values: { name: next === "" ? null : next } }, { name: "rename", joins: false })) {
        actions.say(t("admin-design-said-renamed", { name: shortName(t, store.doc, renaming) }));
      }
    }
    onRename(null);
    if (focus) {
      tree.current?.focus({ preventScroll: true });
    }
  };
  const toggleHidden = (ids: readonly string[]) => {
    sayHidden(t, actions, hiddenParts.toggle(ids), ids);
  };
  const menuAt = () => {
    const row = tree.current?.querySelector(`[data-row="${at}"]`)?.getBoundingClientRect();
    if (row !== undefined) {
      actions.openMenu({ x: row.left + 24, y: row.bottom }, () => tree.current?.focus({ preventScroll: true }));
    }
  };

  const startRename = (id: string) => {
    if (!store.mayDesign || store.doc.follows) {
      actions.refuse(store.mayDesign ? "follows" : "content_only");
      return;
    }
    if (!selected.includes(id)) {
      actions.choose(id);
    }
    onRename(id);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const plain = !event.altKey && !event.ctrlKey && !event.metaKey && store.get().moving === null;
    let done = true;
    const [into, out] = rightToLeft ? ["ArrowLeft", "ArrowRight"] : ["ArrowRight", "ArrowLeft"];
    if (plain && event.key === "ArrowDown") {
      go(rows[at + 1], event.shiftKey);
    } else if (plain && event.key === "ArrowUp") {
      go(rows[at - 1], event.shiftKey);
    } else if (plain && event.key === "Home") {
      go(rows[0], false);
    } else if (plain && event.key === "End") {
      go(rows.at(-1), false);
    } else if (plain && event.key === into) {
      if (current?.open === false) {
        toggleOpen(current.id, true);
      } else if (current?.open === true) {
        go(rows[at + 1], false);
      }
    } else if (plain && event.key === out) {
      if (current?.open === true) {
        toggleOpen(current.id, false);
      } else if (current !== undefined) {
        const parent = store.doc.nodes.get(current.id)?.parent;
        go(rows.find((row) => row.id === parent), false);
      }
    } else if (plain && event.key === " ") {
      if (current !== undefined) {
        actions.toggle(current.id);
        setCursor({ head: store.get().head, id: current.id });
      }
    } else if (plain && event.key === "F2" && current !== undefined) {
      startRename(current.id);
    } else {
      done = partKey(event, actions, {
        hide: () => {
          toggleHidden(store.get().selected);
        },
        rightToLeft,
        openMenu: menuAt,
        edit: () => {
          actions.focus("canvas");
          if (current !== undefined) {
            store.edit(current.id);
          }
        },
      });
    }
    if (done) {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  /** Where a row let go at `y` goes: beside a row, or into one that can hold it. */
  const placeAtRow = (y: number, ids: readonly string[]): { place: Place; top: number; into: boolean } | null => {
    const box = tree.current?.getBoundingClientRect();
    if (box === undefined || tree.current === null) {
      return null;
    }
    const inTree = y - box.top + tree.current.scrollTop;
    const index = Math.max(0, Math.min(rows.length - 1, Math.floor(inTree / ROW_HEIGHT)));
    const row = rows[index];
    const { doc } = store;
    const node = row === undefined ? undefined : doc.nodes.get(row.id);
    if (row === undefined || node === undefined) {
      return null;
    }
    const share = inTree / ROW_HEIGHT - index;
    const height = Math.max(1, ...ids.map((id) => heightOf(doc, id)));
    const staying = (parent: string | null, slot: number) => (siblingsAt(doc, parent, slot) ?? []).filter((id) => !ids.includes(id));
    if (node.slots.length > 0 && share > 0.3 && (share < 0.7 || row.open === true)) {
      const place = { parent: node.id, slot: 0, index: row.open === true ? 0 : staying(node.id, 0).length };
      return placeProblem(doc, place, height, 0, ids) === null ? { place, top: index * ROW_HEIGHT, into: true } : null;
    }
    const after = share >= 0.5;
    const list = staying(node.parent, node.slot);
    const beside = list.indexOf(node.id);
    if (beside < 0) {
      return null;
    }
    const place = { parent: node.parent, slot: node.slot, index: beside + (after ? 1 : 0) };
    return placeProblem(doc, place, height, 0, ids) === null ? { place, top: (index + (after ? 1 : 0)) * ROW_HEIGHT, into: false } : null;
  };
  const onRowPointerDown = (event: PointerEvent<HTMLElement>, id: string) => {
    const target = targets.current;
    if (target === null || !store.mayDesign || event.pointerType === "touch") {
      return;
    }
    const ids = outermost(store.doc, selected.includes(id) ? selected : [id]);
    let found: ReturnType<typeof placeAtRow> = null;
    const draw = () => {
      const element = mark.current;
      if (element !== null) {
        element.hidden = found === null;
        element.classList.toggle("design-tree__mark--into", found?.into === true);
        element.style.setProperty("top", `${found?.top ?? 0}px`);
      }
    };
    followPointer(event.nativeEvent, event.currentTarget, target.frame, target.scale, {
      start: () => true,
      move: (point) => {
        const box = tree.current?.getBoundingClientRect();
        if (box !== undefined && tree.current !== null) {
          tree.current.scrollTop += point.y < box.top + 24 ? -8 : point.y > box.bottom - 24 ? 8 : 0;
        }
        found = placeAtRow(point.y, ids);
        draw();
      },
      drop: () => {
        if (found !== null) {
          actions.move(ids, found.place);
        }
        tree.current?.focus({ preventScroll: true });
      },
      end: () => {
        found = null;
        draw();
      },
    });
  };

  if (nodes.size === 0) {
    return <p className="design-panel__note">{t("admin-design-structure-empty")}</p>;
  }
  return (
    <>
    <div className="design-tree-bar">
      <TextInput
        type="search"
        aria-label={t("admin-design-structure-find")}
        placeholder={t("admin-design-add-find")}
        value={query}
        onValueChange={setQuery}
        onKeyDown={(event) => {
          if (event.key === "Escape" && query !== "") {
            event.preventDefault();
            setQuery("");
          } else if (event.key === "ArrowDown" || (event.key === "Enter" && !event.nativeEvent.isComposing)) {
            event.preventDefault();
            if (matches !== null && matches.first !== null) {
              actions.choose(matches.first);
            }
            tree.current?.focus({ preventScroll: true });
          }
        }}
      />
      <Button variant="ghost" className="design-bar__icon" disabled={find !== ""} aria-label={t("admin-design-open-all")} title={t("admin-design-open-all")} onClick={() => { openAll(true); }}>
        <OpenIcon open />
      </Button>
      <Button variant="ghost" className="design-bar__icon" disabled={find !== ""} aria-label={t("admin-design-close-all")} title={t("admin-design-close-all")} onClick={() => { openAll(false); }}>
        <OpenIcon open={false} />
      </Button>
    </div>
    {matches !== null && <p className="design-tree-found" role="status">{t("admin-design-structure-found", { count: matches.count })}</p>}
    <div
      ref={tree}
      hidden={rows.length === 0}
      className="design-tree"
      role="tree"
      aria-multiselectable="true"
      aria-label={t("admin-design-structure")}
      aria-activedescendant={current === undefined || at < first || at >= last ? undefined : `design-row-${current.id}`}
      tabIndex={0}
      data-moving={moving === null ? undefined : ""}
      onKeyDown={onKeyDown}
      onScroll={(event) => {
        setSight({ top: event.currentTarget.scrollTop, height: event.currentTarget.clientHeight });
      }}
    >
      <div className="design-tree__rows" role="presentation">
        {rows.slice(first, last).map((row, index) => (
          // The tree has the focus and the keys (`aria-activedescendant`).
          // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/interactive-supports-focus
          <div
            key={row.id}
            id={`design-row-${row.id}`}
            data-row={first + index}
            role="treeitem"
            aria-level={row.level}
            aria-posinset={row.number}
            aria-setsize={row.count}
            aria-expanded={row.open ?? undefined}
            aria-selected={selected.includes(row.id)}
            className={cx("design-tree__row", `design-depth-${Math.min(row.level - 1, 8)}`, row.id === current?.id && "design-tree__row--current", hidden.has(row.id) && "design-tree__row--hidden")}
            onPointerDown={(event) => {
              if (renaming !== row.id && (event.target as Element).closest("button") === null) {
                onRowPointerDown(event, row.id);
              }
            }}
            onClick={(event) => {
              if (wasDragged(event.currentTarget.ownerDocument) || renaming === row.id) {
                return;
              }
              if ((event.target as Element).closest(".design-tree__fold") !== null && row.open !== null) {
                toggleOpen(row.id, !row.open);
                return;
              }
              go(row, event.shiftKey || event.ctrlKey || event.metaKey);
            }}
            onDoubleClick={() => {
              if (renaming !== row.id) {
                startRename(row.id);
              }
            }}
            onContextMenu={(event) => {
              event.preventDefault();
              if (!selected.includes(row.id)) {
                actions.choose(row.id);
              }
              actions.openMenu({ x: event.clientX, y: event.clientY }, () => tree.current?.focus({ preventScroll: true }));
            }}
          >
            <span className="design-tree__fold" aria-hidden="true">
              {row.open === null ? "" : row.open ? "▾" : "▸"}
            </span>
            {renaming === row.id ? <NameField id={row.id} onDone={rename} /> : <RowText id={row.id} heading={row.heading} />}
            {hidden.has(row.id) && <span className="visually-hidden">{t("admin-design-hidden-here")}</span>}
            {/* For the pointer: by keys it is H, or the menu. */}
            <button
              type="button"
              tabIndex={-1}
              aria-hidden="true"
              className="design-tree__eye"
              title={t(hidden.has(row.id) ? "admin-design-show-here" : "admin-design-hide-here")}
              onClick={(event) => {
                event.stopPropagation();
                toggleHidden([row.id]);
              }}
              onDoubleClick={(event) => { event.stopPropagation(); }}
            >
              <EyeIcon open={!hidden.has(row.id)} />
            </button>
          </div>
        ))}
        <div ref={mark} className="design-tree__mark" hidden />
      </div>
    </div>
    </>
  );
}
