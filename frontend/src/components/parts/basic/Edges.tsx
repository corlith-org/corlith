import { cx } from "../../../lib/cx";
import type { PartEdge, ShownLook } from "../../../types/design";

const [WIDE, HIGH] = [1200, 100];
const TEETH = Array.from({ length: 12 }, (_, index) => WIDE - index * 100);

/** What each shape fills at an upper edge, `y` giving the place of a height: from the edge (0) down to 100. */
const SHAPES: Record<PartEdge["shape"], (y: (height: number) => number) => string> = {
  slope: (y) => `M0 ${y(0)}H${WIDE}L0 ${y(HIGH)}Z`,
  curve: (y) => `M0 ${y(0)}H${WIDE}Q600 ${y(2 * HIGH)} 0 ${y(0)}Z`,
  wave: (y) => `M0 ${y(0)}H${WIDE}V${y(50)}Q1050 ${y(150)} 900 ${y(50)}T600 ${y(50)}T300 ${y(50)}T0 ${y(50)}Z`,
  triangle: (y) => `M0 ${y(0)}H${WIDE}L600 ${y(HIGH)}Z`,
  zigzag: (y) => `M0 ${y(0)}H${WIDE}${TEETH.map((x) => `L${x - 50} ${y(HIGH)}L${x - 100} ${y(0)}`).join("")}Z`,
  steps: (y) => `M0 ${y(0)}H${WIDE}V${y(25)}H900V${y(50)}H600V${y(75)}H300V${y(HIGH)}H0Z`,
};

/** Without `inverted` the shape; with it the rest of its strip, turned so that it is at the edge again. */
function pathOf({ shape, inverted }: PartEdge): string {
  return inverted === true ? `M0 0H${WIDE}V${HIGH}H0Z${SHAPES[shape]((height) => HIGH - height)}` : SHAPES[shape]((height) => height);
}

/** The shapes over a part's upper and lower edge, in the colour of what is beside it. */
export function Edges({ look }: { look: ShownLook }) {
  return (["top", "bottom"] as const).map((side) => {
    const edge = look.edges?.[side];
    if (edge === undefined) {
      return null;
    }
    const across = edge.turned === true ? `-1 0 0 ` : "1 0 0 ";
    return (
      <svg
        key={side}
        className={cx("part-edge", `part-edge--${side}`, edge.in_front === true && "part-edge--front", look.areas?.[`edge_${side}`])}
        viewBox={`0 0 ${WIDE} ${HIGH}`}
        preserveAspectRatio="none"
        aria-hidden="true"
        focusable="false"
      >
        <path d={pathOf(edge)} fill="currentColor" fillRule="evenodd" transform={`matrix(${across}${side === "top" ? 1 : -1} ${edge.turned === true ? WIDE : 0} ${side === "top" ? 0 : HIGH})`} />
      </svg>
    );
  });
}
