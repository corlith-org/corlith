/**
 * The core's own movements of a part that arrives (`PartMotion`), as fixed classes: markup may have
 * no `style`, and a design's sheet no custom property. `styles/motion.css` has a rule for each.
 */
import type { Draws, ShownMotion, ShownScroll, WindowRange } from "../types/design";
import { cx } from "./cx";

/** Milliseconds, when a design does not say. */
export const USUAL_TIME = 600;

/** `value` in steps of `step`, as a class for the tens and one for the ones; nothing for 0. */
function digits(name: string, value: number, step: number): string {
  const steps = Math.round(Math.max(0, value) / step);
  return cx(steps >= 10 && `motion-${name}-${Math.floor(steps / 10)}0`, steps % 10 > 0 && `motion-${name}-${steps % 10}`);
}

/** The screens the stylesheet itself knows: those of a site that has not changed its sizes. */
const KNOWN = ["-767", "768-1024", "1025-"];
const rangeName = ({ min, max }: WindowRange) => `${min ?? ""}-${max ?? ""}`;

/**
 * The classes of a part that moves. On loading, the stylesheet alone moves it, so that nothing is
 * seen twice; a part to be seen, or not to move on a screen of the site's own making, is moved by
 * the script as it arrives (`components/parts/active/arrive.ts`), and stands there without it.
 */
export function motionClass({ name, when, time, delay, each, not_on: notOn = [] }: ShownMotion): string {
  const names = notOn.map(rangeName);
  const alone = when === "load" && names.every((range) => KNOWN.includes(range));
  return cx(
    "motion",
    `motion-${name.replaceAll("_", "-")}`,
    alone ? "motion--load" : "motion--scripted",
    digits("time", time ?? USUAL_TIME, 100),
    digits("delay", delay ?? 0, 100),
    each !== undefined && each > 0 && `motion--each ${digits("each", Math.max(each, 50), 50)}`,
    ...names.map((range) => `motion-not-${range}`),
  );
}

/** The classes of a part that moves as the reader scrolls; the stylesheet does it alone, the script (as above) only keeps it still on a screen of the site's own making. */
export function scrollClass({ follows, leaves, strength = 2, not_on: notOn = [] }: ShownScroll): string {
  const names = notOn.map(rangeName);
  return cx(
    "scrolls",
    follows !== undefined && `scrolls--${follows.replaceAll("_", "-")}`,
    leaves !== undefined && `scrolls--leaves-${leaves}`,
    strength !== 2 && `scrolls--by-${strength}`,
    !names.every((range) => KNOWN.includes(range)) && "scrolls--scripted",
    ...names.map((range) => `scrolls-not-${range}`),
  );
}

/** Milliseconds an icon takes to be drawn, when a design does not say. */
const DRAWING_TIME = 1500;

/** The classes of an icon whose lines are drawn. Seen, the script starts it; without one the drawing is finished. */
export function drawClass({ when, time = DRAWING_TIME, again, filled }: Draws): string {
  return cx("draws", `draws--${when}`, when !== "scroll" && digits("time", time, 100), when === "seen" && again === true && "draws--again", filled !== undefined && `draws--filled-${filled}`);
}
