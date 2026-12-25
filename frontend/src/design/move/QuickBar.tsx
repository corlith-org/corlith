/**
 * On a small screen: what is done to the selected part, each a button under the page. There are no
 * keys there, fingers scroll the page rather than drag its parts, and one panel is open at a time.
 */
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { isEditedInPlace } from "../canvas/CanvasPart";
import { useDesign, useDesignStore } from "../store/hooks";
import { useDesignActions } from "./actions";
import { ActionIcon } from "./icons";

export type SmallPanel = "left" | "right";

export function QuickBar({ open, onOpen }: { open: SmallPanel | null; onOpen: (panel: SmallPanel | null) => void }) {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const head = useDesign((state) => state.head);
  const editing = useDesign((state) => state.editing);
  const doc = useDesign((state) => state.doc);
  const part = head === null ? undefined : doc.nodes.get(head)?.part;
  const written = part !== undefined && isEditedInPlace(part);
  const panel = (name: SmallPanel, icon: "panel" | "settings", label: string) => (
    <button type="button" aria-expanded={open === name} onClick={() => { onOpen(open === name ? null : name); }}>
      <ActionIcon name={icon} />
      {label}
    </button>
  );
  return (
    <div className="design-quick" role="group" aria-label={t("admin-design-quick")}>
      {panel("left", "panel", t(store.mayDesign ? "admin-design-quick-add" : "admin-design-structure"))}
      <button type="button" disabled={!written} aria-pressed={editing !== null} onClick={() => { store.edit(editing === null ? head : null); }}>
        <ActionIcon name={editing === null ? "write" : "done"} />
        {t(editing === null ? "admin-design-quick-write" : "admin-design-quick-done")}
      </button>
      {store.mayDesign &&
        ([["up", messageId("admin-design-menu-up")], ["down", messageId("admin-design-menu-down")]] as const).map(([way, label]) => (
          <button key={way} type="button" disabled={head === null || editing !== null} aria-label={t(label)} onClick={() => { actions.nudge(way); }}>
            <ActionIcon name={way === "up" ? "higher" : "lower"} />
            {t(way === "up" ? "admin-design-quick-up" : "admin-design-quick-down")}
          </button>
        ))}
      {panel("right", "settings", t("admin-design-quick-settings"))}
    </div>
  );
}
