/** "Move to…": the structure of the page, a part of it, and before, after or inside it. */
import { useMemo, useState } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import type { Place } from "../../types/design";
import { placeProblem, type Reason } from "../store/commands";
import { heightOf, holdersOf, inOrderOfPage, outermost, siblingsAt } from "../store/document";
import { useDesignStore } from "../store/hooks";
import { fullName, reasonText, slotName } from "../store/words";
import { useActionsState, useDesignActions } from "./actions";

type Where = "before" | "after" | "inside";

export function MoveDialog() {
  const open = useActionsState((state) => state.movingTo);
  return open ? <OpenDialog /> : null;
}

function OpenDialog() {
  const t = useT();
  const store = useDesignStore();
  const actions = useDesignActions();
  const { doc, selected } = store.get();
  const moving = useMemo(() => outermost(doc, selected), [doc, selected]);
  const height = Math.max(1, ...moving.map((id) => heightOf(doc, id)));
  const others = useMemo(() => {
    const own = new Set(moving);
    return inOrderOfPage(doc).filter((id) => !own.has(id) && !holdersOf(doc, id).some((holder) => own.has(holder)));
  }, [doc, moving]);
  const [by, setBy] = useState<string | null>(others[0] ?? null);
  const [where, setWhere] = useState<Where>("after");
  const [slot, setSlot] = useState(0);
  const node = by === null ? undefined : doc.nodes.get(by);

  const placeFor = (way: Where): Place | null => {
    if (node === undefined) {
      return null;
    }
    const [parent, list] = way === "inside" ? [node.id, slot] : [node.parent, node.slot];
    const staying = (siblingsAt(doc, parent, list) ?? []).filter((id) => !moving.includes(id));
    return { parent, slot: list, index: way === "inside" ? staying.length : staying.indexOf(node.id) + (way === "after" ? 1 : 0) };
  };
  const problemOf = (way: Where): Reason | null => {
    const place = placeFor(way);
    return place === null ? "missing" : way === "inside" && node?.slots.length === 0 ? "holds_nothing" : placeProblem(doc, place, height, 0, moving);
  };
  const problem = problemOf(where);
  const names: Record<Where, string> = { before: t("admin-design-before"), after: t("admin-design-after"), inside: t("admin-design-inside") };
  const close = () => {
    actions.closeMoveTo();
  };
  const move = () => {
    const place = placeFor(where);
    if (place !== null && problem === null) {
      close();
      actions.move(moving, place);
    }
  };
  return (
    <Dialog
      open
      className="design-move"
      title={t("admin-design-move-to-title", { name: moving.length === 1 && moving[0] !== undefined ? fullName(t, doc, moving[0]) : t("admin-design-parts-count", { count: moving.length }) })}
      onClose={close}
      footer={
        <>
          <Button onClick={close}>{t("common-cancel")}</Button>
          <Button variant="primary" disabled={problem !== null} aria-describedby="design-move-why" onClick={move}>
            {t("admin-design-move-here")}
          </Button>
        </>
      }
    >
      <fieldset className="design-move__parts">
        <legend>{t("admin-design-move-by")}</legend>
        <div className="design-move__list">
          {others.map((id) => (
            <label key={id} className={cx("design-move__part", `design-depth-${Math.min(holdersOf(doc, id).length, 8)}`)}>
              <input
                type="radio"
                name="design-move-part"
                checked={id === by}
                onChange={() => {
                  setBy(id);
                  setSlot(0);
                }}
              />
              <span>{fullName(t, doc, id)}</span>
            </label>
          ))}
        </div>
      </fieldset>
      <fieldset className="design-move__where">
        <legend>{t("admin-design-move-where")}</legend>
        {(["before", "after", "inside"] as const).map((way) => (
          <label key={way}>
            <input
              type="radio"
              name="design-move-where"
              checked={way === where}
              onChange={() => {
                setWhere(way);
              }}
            />
            <span>{names[way]}</span>
          </label>
        ))}
        {where === "inside" && node !== undefined && node.slots.length > 1 && (
          <select
            className="input"
            aria-label={t("admin-design-move-which")}
            value={slot}
            onChange={(event) => {
              setSlot(Number(event.target.value));
            }}
          >
            {node.slots.map((_, index) => (
              <option key={index} value={index}>
                {slotName(t, doc, node.id, index)}
              </option>
            ))}
          </select>
        )}
      </fieldset>
      <p id="design-move-why" className="design-move__why" role="status">
        {problem === null ? "" : reasonText(t, problem)}
      </p>
    </Dialog>
  );
}
