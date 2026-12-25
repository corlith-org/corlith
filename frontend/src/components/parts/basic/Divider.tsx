import { useId, type ReactNode } from "react";
import { cx } from "../../../lib/cx";
import type { LinePattern } from "../../../types/design";
import { Icon, type Of, type RootAttributes } from ".";

/** One piece of each pattern, in a box as high as the pattern: how wide it is, and its path. The strokes, `w` wide, stay inside. */
const PIECES: Record<Exclude<LinePattern["name"], "dots">, (h: number, w: number) => [width: number, path: string]> = {
  wave: (h, w) => {
    const [top, middle] = [w / 2, h / 2];
    // A curve reaches half as far as its control points; the next piece begins as this one ends.
    return [2 * h, `M0 ${middle}Q${h / 2} ${2 * top - middle} ${h} ${middle}T${2 * h} ${middle}`];
  },
  zigzag: (h, w) => [h, `M${-h / 2} ${w}L0 ${h - w}L${h / 2} ${w}L${h} ${h - w}L${1.5 * h} ${w}`],
  scallops: (h, w) => [2 * h, `M0 ${w / 2}A${h} ${h - w} 0 0 0 ${2 * h} ${w / 2}`],
};

function Pattern({ pattern: { name, height, weight } }: { pattern: LinePattern }) {
  const id = useId();
  const radius = Math.min(weight, height / 2);
  const [width, path] = name === "dots" ? [4 * radius, ""] : PIECES[name](height, Math.min(weight, height / 2));
  return (
    <svg className="part-divider__pattern" height={height} focusable="false">
      <pattern id={id} width={width} height={height} patternUnits="userSpaceOnUse">
        {name === "dots" ? <circle cx={width / 2} cy={height / 2} r={radius} fill="currentColor" /> : <path d={path} fill="none" stroke="currentColor" strokeWidth={Math.min(weight, height / 2)} strokeLinejoin="round" />}
      </pattern>
      <rect width="100%" height="100%" fill={`url(#${id})`} />
    </svg>
  );
}

/** A drawn line across the page, or two with words and an icon between them. A plain one is a line of `Dressed.tsx`. */
export function Divider({ part, root }: { part: Of<"separator">; root: Partial<RootAttributes> }) {
  const areas = part.look?.areas;
  const pattern = part.look?.pattern;
  const worded = part.text !== undefined || part.icon !== undefined;
  const line: ReactNode = (
    <span className={cx("part-divider__line", pattern && "part-divider__line--drawn", areas?.line)} aria-hidden="true">
      {pattern && <Pattern pattern={pattern} />}
    </span>
  );
  // With words it is no `separator`, whose contents are not read.
  return (
    <div {...root} className={cx("part-divider", root.className)} role={worded ? undefined : "separator"}>
      {line}
      {worded && (
        <>
          <span className={cx("part-divider__words", areas?.words)}>
            {part.icon && <Icon icon={part.icon} />}
            {part.text}
          </span>
          {line}
        </>
      )}
    </div>
  );
}
