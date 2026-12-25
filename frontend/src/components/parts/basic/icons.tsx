/**
 * The core's small set of icons: our own drawings on a grid of 24, as lines in the colour of the
 * words beside them. Those the parts' own buttons and most pages have are here, the others in
 * `more-icons.ts`. Other sets come from packages.
 */
import { cx } from "../../../lib/cx";
import type { IconChoice } from "../../../types/design";
import { moreIcons, useChunk } from "./chunk";

export const USUAL: Readonly<Record<string, string>> = {
  "arrow-down": "M12 4v16M5 13l7 7 7-7",
  "arrow-left": "M20 12H4M11 5l-7 7 7 7",
  "arrow-right": "M4 12h16M13 5l7 7-7 7",
  "arrow-up": "M12 20V4M5 11l7-7 7 7",
  check: "M4 13l5 5L20 6",
  "chevron-down": "M5 9l7 7 7-7",
  "chevron-left": "M15 5l-7 7 7 7",
  "chevron-right": "M9 5l7 7-7 7",
  "chevron-up": "M5 15l7-7 7 7",
  cross: "M5 5l14 14M19 5L5 19",
  menu: "M4 6h16M4 12h16M4 18h16",
  minus: "M5 12h14",
  pause: "M8 5v14M16 5v14",
  pin: "M12 21c-5-5-7-8-7-11a7 7 0 0 1 14 0c0 3-2 6-7 11zM12 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
  play: "M7 4l13 8-13 8z",
  plus: "M12 5v14M5 12h14",
  search: "M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM15 15l6 6",
  star: "M12 3l3 6 6 1-5 4 2 7-6-4-6 4 2-7-5-4 6-1z",
};
/** Those that point along the line of reading: turned round on right-to-left pages. */
const TURNS = /^(arrow|chevron)-(left|right)$|^external$/;

interface Drawn {
  icon: IconChoice;
  drawn?: boolean;
}

/** `drawn`: its lines appear one along another, so the stylesheet counts each path as 1 long. */
export function Drawing({ icon, drawn = false }: Drawn) {
  if (icon.set !== undefined) {
    return null;
  }
  return Object.hasOwn(USUAL, icon.name) ? <Lines path={USUAL[icon.name]} name={icon.name} drawn={drawn} /> : <Another icon={icon} drawn={drawn} />;
}

function Another({ icon, drawn = false }: Drawn) {
  const { MORE } = useChunk(moreIcons);
  return <Lines path={Object.hasOwn(MORE, icon.name) ? MORE[icon.name] : undefined} name={icon.name} drawn={drawn} />;
}

function Lines({ path, name, drawn }: { path: string | undefined; name: string; drawn: boolean }) {
  return path === undefined ? null : (
    <svg viewBox="0 0 24 24" className={cx(TURNS.test(name) && "part-drawing__turns") || undefined} focusable="false">
      <path d={path} pathLength={drawn ? 1 : undefined} />
    </svg>
  );
}
