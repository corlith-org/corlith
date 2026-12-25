/** The menu of the selected parts: by right-click, the Menu key, Shift+F10 or the part's button. */
import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import { isEditedInPlace } from "../canvas/CanvasPart";
import { useDesignStore } from "../store/hooks";
import { placeAfter } from "../store/places";
import { shortName } from "../store/words";
import { useActionsState, useDesignActions } from "./actions";
import { COMMAND_KEY } from "./keys";

export interface MenuEntry {
  name: string;
  label: string;
  keys?: string;
  danger?: boolean;
  /** Starts a new group. */
  apart?: boolean;
  /** Leaves focus where the action puts it. */
  keepsFocus?: boolean;
  run: () => void;
}

/** `more`: entries of other tools for the selected parts, before "Remove". */
export function PartMenu({ more }: { more: () => MenuEntry[] }) {
  const at = useActionsState((state) => state.menu);
  return at === null ? null : <OpenMenu key={`${at.x} ${at.y}`} at={at} more={more} />;
}

function OpenMenu({ at, more }: { at: { x: number; y: number }; more: () => MenuEntry[] }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const menu = useRef<HTMLDivElement>(null);
  const { doc, selected, head } = store.get();
  const letter = (key: string) => (actions.get().letters ? key : undefined);
  const node = head === null ? undefined : doc.nodes.get(head);

  useLayoutEffect(() => {
    const element = menu.current;
    if (element !== null) {
      // Beside the pointer, and all of it in the window.
      element.style.setProperty("left", `${Math.max(8, Math.min(at.x, window.innerWidth - element.offsetWidth - 8))}px`);
      element.style.setProperty("top", `${Math.max(8, Math.min(at.y, window.innerHeight - element.offsetHeight - 8))}px`);
      element.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    }
  }, [at]);
  useEffect(() => {
    const away = (event: Event) => {
      if (event.target instanceof Node && menu.current?.contains(event.target) === true) {
        return;
      }
      actions.closeMenu(false);
    };
    // A press in the frame does not reach this document; it takes the window's focus.
    window.addEventListener("blur", away);
    document.addEventListener("pointerdown", away, true);
    return () => {
      window.removeEventListener("blur", away);
      document.removeEventListener("pointerdown", away, true);
    };
  }, [actions]);

  if (node === undefined) {
    return null;
  }
  const one = selected.length === 1;
  const entries: MenuEntry[] = [];
  if (one && isEditedInPlace(node.part)) {
    entries.push({ name: "edit", label: t("admin-design-menu-edit"), keys: t("admin-design-key-enter"), keepsFocus: true, run: () => { store.edit(node.id); } });
  }
  if (store.mayDesign) {
    entries.push(
      { name: "move", label: t("admin-design-menu-move"), keys: letter("M"), apart: entries.length > 0, run: () => { actions.startMoving(); } },
      { name: "move_to", label: t("admin-design-menu-move-to"), keepsFocus: true, run: () => { actions.openMoveTo(); } },
      { name: "up", label: t("admin-design-menu-up"), keys: "Alt ↑", run: () => { actions.nudge("up"); } },
      { name: "down", label: t("admin-design-menu-down"), keys: "Alt ↓", run: () => { actions.nudge("down"); } },
      { name: "add_after", label: t("admin-design-menu-add-after"), apart: true, keepsFocus: true, run: () => { actions.addHere(placeAfter(store.doc, node.id)); } },
    );
    if (one && node.slots.length > 0) {
      entries.push({ name: "add_inside", label: t("admin-design-menu-add-inside"), keepsFocus: true, run: () => { actions.addHere({ parent: node.id, slot: 0, index: node.slots[0]?.length ?? 0 }); } });
    }
    entries.push({ name: "duplicate", label: t("admin-design-menu-duplicate"), keys: `${COMMAND_KEY} D`, run: () => { actions.duplicate(); } });
    if (one && !doc.follows) {
      entries.push({ name: "width", label: t("admin-design-menu-width"), keys: letter("W"), keepsFocus: true, run: () => { actions.focus("width"); } });
    }
  }
  entries.push(...more());
  const parent = node.parent;
  if (parent !== null) {
    entries.push({ name: "around", label: t("admin-design-menu-around", { name: shortName(t, doc, parent) }), keys: "Esc", apart: true, run: () => { actions.choose(parent); } });
  }
  if (store.mayDesign) {
    entries.push({ name: "remove", label: t("admin-design-menu-remove"), keys: t("admin-design-key-delete"), danger: true, apart: true, run: () => { actions.remove(); } });
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const now = items.indexOf(document.activeElement as HTMLElement);
    const go = (index: number) => {
      items[(index + items.length) % items.length]?.focus();
    };
    switch (event.key) {
      case "ArrowDown":
        go(now + 1);
        break;
      case "ArrowUp":
        go(now - 1);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(-1);
        break;
      case "Escape":
      case "Tab":
        actions.closeMenu();
        break;
      default: {
        // The first letter goes to the next entry that starts with it.
        if (event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey || event.key === " ") {
          return;
        }
        const letter = event.key.toLowerCase();
        const next = [...items.slice(now + 1), ...items.slice(0, now + 1)].find((item) => item.textContent.trim().toLowerCase().startsWith(letter));
        next?.focus();
      }
    }
    event.preventDefault();
    event.stopPropagation();
  };

  return (
    <div ref={menu} className="design-menu" role="menu" aria-label={one ? t("admin-design-menu-of", { name: shortName(t, doc, node.id) }) : t("admin-design-parts-count", { count: selected.length })} tabIndex={-1} onKeyDown={onKeyDown}>
      {entries.map((entry) => (
        <button
          key={entry.name}
          type="button"
          role="menuitem"
          tabIndex={-1}
          className={cx("design-menu__item", entry.danger === true && "design-menu__item--danger", entry.apart === true && "design-menu__item--apart")}
          onClick={() => {
            actions.closeMenu(entry.keepsFocus !== true);
            entry.run();
          }}
        >
          <span>{entry.label}</span>
          {entry.keys !== undefined && (
            <span className="design-menu__keys" aria-hidden="true">
              {entry.keys}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}
