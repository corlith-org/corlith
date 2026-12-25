/**
 * Ready movements of a part that is pointed at: nothing but its look for that state, which can be
 * changed value by value afterwards. How a part arrives is `PartMotion`.
 */
import type { AreaStyles, Look } from "../../types/design";

type Hover = Pick<Look, "transform" | "shadow" | "filter" | "opacity">;
const KEYS = ["transform", "shadow", "filter", "opacity"] as const;

const px = (value: number) => ({ length: value * 1000, unit: "px" as const });
const move = (x: number, y: number) => ({ move: { x: px(x), y: px(y) } });
const scale = (value: number) => ({ scale: { x: value, y: value } });

export const HOVERS: Readonly<Record<string, Hover>> = {
  lift: { transform: [move(0, -4)], shadow: [{ size: "l" }] },
  sink: { transform: [move(0, 3)] },
  grow: { transform: [scale(1040)] },
  shrink: { transform: [scale(970)] },
  lean_left: { transform: [{ turn: -2000 }] },
  lean_right: { transform: [{ turn: 2000 }] },
  nudge_left: { transform: [move(-6, 0)] },
  nudge_right: { transform: [move(6, 0)] },
  tilt: { transform: [{ depth: px(800) }, { turn_x: 8000 }] },
  shadow: { shadow: [{ size: "l" }] },
  brighten: { filter: [{ brightness: 1120 }] },
  fade: { opacity: 750 },
};

/** How long they take, unless the part says otherwise. */
export const HOVER_SPEED: NonNullable<Look["speed"]> = { time: 200 };

/** The one `styles` has; `null` for none, `undefined` for a look of its own. */
export function hoverOf(styles: AreaStyles | undefined): string | null | undefined {
  const now = Object.fromEntries(KEYS.flatMap((key) => (styles?.hover?.[key] === undefined ? [] : [[key, styles.hover[key]]])));
  const text = JSON.stringify(now);
  return text === "{}" ? null : Object.keys(HOVERS).find((name) => JSON.stringify(Object.fromEntries(KEYS.flatMap((key) => (HOVERS[name]?.[key] === undefined ? [] : [[key, HOVERS[name][key]]])))) === text);
}

/** The values that give a part the movement `name`, or none, and take away the one before. */
export function hoverValues(name: string | null): { [Key in keyof Hover]-?: NonNullable<Hover[Key]> | null } {
  const chosen = name === null ? undefined : HOVERS[name];
  return { transform: chosen?.transform ?? null, shadow: chosen?.shadow ?? null, filter: chosen?.filter ?? null, opacity: chosen?.opacity ?? null };
}
