/** The core's own drawings on a part: the pattern of a divider's line, and the shapes over the edges of a box. */
import { useId } from "react";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { LinePattern, PartDesign, PartEdge, PartEdges } from "../../types/design";
import { AmountControl, SelectControl } from "../controls/basic";
import { without } from "../controls/types";
import { choiceName } from "../controls/words";
import { TABLE } from "../compile/compile";
import { useDesignActions } from "../move/actions";
import type { PartNode } from "../store/document";
import { useDesign, useDesignStore } from "../store/hooks";

const pixels = (least: number, most: number) => ({ factor: 1, sign: "px", step: 1, least, most, from: least, to: most });
const limit = (name: string) => TABLE.limits[name] ?? 1;
const HEIGHT = pixels(limit("pattern_height_min"), limit("pattern_height_max"));
const WEIGHT = pixels(1, limit("pattern_weight_max"));
const FIRST = { height: 16, weight: 2 };

const SIDES = [
  ["top", messageId("admin-design-edge-top")],
  ["bottom", messageId("admin-design-edge-bottom")],
] as const;
const FLAGS = [
  ["turned", messageId("admin-design-edge-turned")],
  ["inverted", messageId("admin-design-edge-inverted")],
  ["in_front", messageId("admin-design-edge-in-front")],
] as const;

/** What the part's kind may have of them; nothing for the others. */
export function Drawings({ node }: { node: PartNode }) {
  const store = useDesignStore();
  const actions = useDesignActions();
  const entry = useDesign((state) => state.doc.entries.get(node.id));
  const set = (values: { [Key in "pattern" | "edges"]?: PartDesign[Key] | null }, gesture?: string) => {
    actions.run({ do: "set_part", id: node.id, values }, { gesture });
  };
  const done = () => { store.closeStep(); };
  switch (node.part.kind) {
    case "separator":
      return <PatternField value={entry?.pattern} set={(pattern, gesture) => { set({ pattern }, gesture); }} done={done} />;
    case "box":
    case "group":
      return <EdgesField value={entry?.edges} set={(edges) => { set({ edges }); done(); }} />;
    default:
      return null;
  }
}

function PatternField({ value, set, done }: { value: LinePattern | undefined; set: (value: LinePattern | null, gesture?: string) => void; done: () => void }) {
  const t = useT();
  const id = useId();
  return (
    <div className="design-fields">
      <div className="design-field" data-field="pattern">
        <label htmlFor={id}>{t("admin-design-pattern")}</label>
        <SelectControl
          id={id}
          label={t("admin-design-pattern")}
          value={value?.name}
          empty={t("admin-design-pattern-none")}
          options={(TABLE.drawings.patterns ?? []).map((name) => ({ value: name, label: choiceName(t, "pattern", name) }))}
          onClear={() => { set(null); }}
          onChange={(name) => { set({ ...FIRST, ...value, name: name as LinePattern["name"] }); }}
          onDone={done}
        />
      </div>
      {value !== undefined &&
        ([["height", HEIGHT, t("admin-design-pattern-height")], ["weight", WEIGHT, t("admin-design-pattern-weight")]] as const).map(([key, amount, label]) => (
          <div key={key} className="design-field" data-field={`pattern-${key}`}>
            <span className="design-field__label" aria-hidden="true">{label}</span>
            <AmountControl label={label} amount={amount} value={value[key]} onChange={(next, gesture) => { set({ ...value, [key]: next }, gesture); }} onDone={done} />
          </div>
        ))}
    </div>
  );
}

function EdgesField({ value, set }: { value: PartEdges | undefined; set: (value: PartEdges | null) => void }) {
  const t = useT();
  const change = (side: "top" | "bottom", edge: PartEdge | undefined) => {
    const next: PartEdges = edge === undefined ? without(value ?? {}, side) : { ...value, [side]: edge };
    set(Object.keys(next).length === 0 ? null : next);
  };
  return (
    <div className="design-fields">
      {SIDES.map(([side, name]) => {
        const edge = value?.[side];
        const label = t(name);
        return (
          <div key={side} className="design-field" data-field={`edge-${side}`} role="group" aria-label={label}>
            <span className="design-field__label" aria-hidden="true">{label}</span>
            <SelectControl
              label={label}
              value={edge?.shape}
              empty={t("admin-design-edge-none")}
              options={(TABLE.drawings.edges ?? []).map((shape) => ({ value: shape, label: choiceName(t, "edge", shape) }))}
              onClear={() => { change(side, undefined); }}
              onChange={(shape) => { change(side, { ...edge, shape: shape as PartEdge["shape"] }); }}
              onDone={() => undefined}
            />
            {edge !== undefined &&
              FLAGS.map(([flag, words]) => (
                <label key={flag} className="design-check">
                  <input type="checkbox" checked={edge[flag] === true} onChange={(event) => { change(side, event.target.checked ? { ...edge, [flag]: true } : without(edge, flag)); }} />
                  <span>{t(words)}</span>
                </label>
              ))}
          </div>
        );
      })}
    </div>
  );
}
