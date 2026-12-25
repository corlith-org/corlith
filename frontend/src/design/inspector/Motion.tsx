/** How a part arrives, and how it moves when it is pointed at. Nothing moves on the canvas but on request. */
import { useId } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { motionClass, USUAL_TIME } from "../../lib/motion";
import { messageId } from "../../lib/messages";
import type { Command, PartMotion, PartScroll } from "../../types/design";
import { elementOf } from "../canvas/geometry";
import { TABLE } from "../compile/compile";
import { AmountControl, SelectControl } from "../controls/basic";
import type { Amount } from "../controls/amounts";
import { without } from "../controls/types";
import { choiceName } from "../controls/words";
import { useDesignActions } from "../move/actions";
import type { PartNode } from "../store/document";
import { useDesign, useDesignStore } from "../store/hooks";
import { HOVER_SPEED, hoverOf, HOVERS, hoverValues } from "./movements";
import { Screens } from "./Screens";

const seconds = (most: number, step: number): Amount => ({ factor: 1000, sign: "s", step, least: 0, most: most / 1000, from: 0, to: Math.min(3, most / 1000) });
const LONGEST = seconds(TABLE.limits.motion_ms ?? 0, 0.1);
const TIMES = [
  ["time", messageId("admin-design-motion-time"), { ...LONGEST, least: 0.1 }],
  ["delay", messageId("admin-design-motion-delay"), LONGEST],
  ["each", messageId("admin-design-motion-each"), seconds(TABLE.limits.motion_each_ms ?? 0, 0.05)],
] as const;
const STARTS = [
  ["seen", messageId("admin-design-motion-seen")],
  ["load", messageId("admin-design-motion-load")],
] as const;
const SCROLLS = [
  ["follows", messageId("admin-design-scroll-follows")],
  ["leaves", messageId("admin-design-scroll-leaves")],
] as const;
const OWN = "own";

export function Motion({ node }: { node: PartNode }) {
  const t = useT();
  const id = useId();
  const store = useDesignStore();
  const actions = useDesignActions();
  const entry = useDesign((state) => state.doc.entries.get(node.id));
  const motion = entry?.motion;
  const styles = entry?.styles?.self;
  const hover = hoverOf(styles);
  const set = (next: PartMotion | null, gesture?: string) => { actions.run({ do: "set_part", id: node.id, values: { motion: next } }, { gesture }); };
  const done = () => { store.closeStep(); };
  const scroll = entry?.scroll;
  /** Without either movement there is nothing left to say of it. */
  const setScroll = (next: PartScroll) => { actions.run({ do: "set_part", id: node.id, values: { scroll: next.follows === undefined && next.leaves === undefined ? null : next } }); };

  const chooseHover = (name: string | null) => {
    const target = { part: node.id, area: "self" };
    const commands: Command[] = [{ do: "set_style", target: { ...target, state: "hover" }, values: hoverValues(name) }];
    const speed = styles?.base?.speed;
    if (name !== null && speed === undefined) {
      commands.push({ do: "set_style", target, values: { speed: HOVER_SPEED } });
    } else if (name === null && JSON.stringify(speed) === JSON.stringify(HOVER_SPEED)) {
      commands.push({ do: "set_style", target, values: { speed: null } });
    }
    actions.run({ do: "together", name: "set_style", commands });
    done();
  };
  /** Once, on the canvas, as visitors see it when the page is loaded. */
  const play = (shown: PartMotion) => {
    const element = actions.root === null ? null : elementOf(actions.root, node.id);
    const view = element?.ownerDocument.defaultView;
    if (!element || !view) {
      return;
    }
    if (view.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      actions.say(t("admin-design-motion-less"));
      return;
    }
    const names = motionClass({ ...without(shown, "not_on"), when: "load" }).split(" ");
    element.classList.remove(...names);
    // Read, so that the same movement begins again.
    element.getBoundingClientRect();
    element.classList.add(...names);
    const last = shown.each === undefined ? 0 : shown.each * Math.max(0, element.children.length - 1);
    view.setTimeout(() => { element.classList.remove(...names); }, (shown.time ?? USUAL_TIME) + (shown.delay ?? 0) + last + 100);
  };
  return (
    <>
      <div className="design-field" data-field="motion">
        <label htmlFor={`${id}-name`}>{t("admin-design-motion")}</label>
        <SelectControl
          id={`${id}-name`}
          label={t("admin-design-motion")}
          value={motion?.name}
          empty={t("admin-design-motion-none")}
          options={(TABLE.drawings.motions ?? []).map((name) => ({ value: name, label: choiceName(t, "motion", name) }))}
          onClear={() => { set(null); done(); }}
          onChange={(name) => { set({ when: "seen", ...motion, name }); }}
          onDone={done}
        />
      </div>
      {motion !== undefined && (
        <>
          <div className="design-field">
            <label htmlFor={`${id}-when`}>{t("admin-design-motion-when")}</label>
            <SelectControl id={`${id}-when`} label={t("admin-design-motion-when")} value={motion.when} options={STARTS.map(([value, name]) => ({ value, label: t(name) }))} onChange={(when) => { set({ ...motion, when: when as PartMotion["when"] }); }} onDone={done} />
          </div>
          {TIMES.filter(([key]) => key !== "each" || node.slots.length > 0).map(([key, name, amount]) => (
            <div key={key} className="design-field" data-field={`motion-${key}`}>
              <span className="design-field__label" aria-hidden="true">{t(name)}</span>
              <AmountControl label={t(name)} amount={amount} value={motion[key]} onChange={(value, gesture) => { set({ ...motion, [key]: value }, gesture); }} onDone={done} onClear={() => { set(without(motion, key)); done(); }} />
            </div>
          ))}
          <Screens legend={t("admin-design-motion-not-on")} value={motion.not_on ?? []} onChange={(names) => { set(names.length === 0 ? without(motion, "not_on") : { ...motion, not_on: names }); done(); }} />
          <Button className="design-small" onClick={() => { play(motion); }}>{t("admin-design-motion-play")}</Button>
        </>
      )}
      {SCROLLS.map(([key, name]) => (
        <div key={key} className="design-field" data-field={`scroll-${key}`}>
          <label htmlFor={`${id}-${key}`}>{t(name)}</label>
          <SelectControl
            id={`${id}-${key}`}
            label={t(name)}
            value={scroll?.[key]}
            empty={t("admin-design-motion-none")}
            options={(TABLE.drawings[key] ?? []).map((value) => ({ value, label: choiceName(t, key, value) }))}
            onClear={() => { setScroll(without(scroll ?? {}, key)); }}
            onChange={(value) => { setScroll({ ...scroll, [key]: value }); }}
            onDone={done}
          />
        </div>
      ))}
      {scroll !== undefined && (
        <>
          <div className="design-field" data-field="scroll-strength">
            <label htmlFor={`${id}-strength`}>{t("admin-design-scroll-strength")}</label>
            <SelectControl id={`${id}-strength`} label={t("admin-design-scroll-strength")} value={String(scroll.strength ?? 2)} options={["1", "2", "3"].map((value) => ({ value, label: choiceName(t, "strength", value) }))} onChange={(value) => { setScroll(value === "2" ? without(scroll, "strength") : { ...scroll, strength: Number(value) }); }} onDone={done} />
          </div>
          <Screens legend={t("admin-design-scroll-not-on")} value={scroll.not_on ?? []} onChange={(names) => { setScroll(names.length === 0 ? without(scroll, "not_on") : { ...scroll, not_on: names }); done(); }} />
          <p className="design-note">{t("admin-design-scroll-help")}</p>
        </>
      )}
      <label className="design-check">
        <input type="checkbox" checked={entry?.tilts === true} onChange={(event) => { actions.run({ do: "set_part", id: node.id, values: { tilts: event.target.checked ? true : null } }); done(); }} />
        <span>{t("admin-design-tilts")}</span>
      </label>
      <div className="design-field" data-field="hover-movement">
        <label htmlFor={`${id}-hover`}>{t("admin-design-hover-movement")}</label>
        <SelectControl
          id={`${id}-hover`}
          label={t("admin-design-hover-movement")}
          value={hover === undefined ? OWN : (hover ?? undefined)}
          empty={t("admin-design-motion-none")}
          options={[...Object.keys(HOVERS).map((name) => ({ value: name, label: choiceName(t, "hover", name) })), ...(hover === undefined ? [{ value: OWN, label: t("admin-design-hover-own") }] : [])]}
          onClear={() => { chooseHover(null); }}
          onChange={(name) => {
            if (name !== OWN) {
              chooseHover(name);
            }
          }}
          onDone={done}
        />
        <p className="design-note">{t("admin-design-hover-help")}</p>
      </div>
    </>
  );
}
