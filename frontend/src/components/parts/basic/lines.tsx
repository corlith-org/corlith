/** Words on a line. */
import { useId } from "react";
import { LinkTo, type Of, type PartProps } from ".";

/** The lines words can follow, in a drawing 320 wide: its height, the line's length, and the line both ways. */
const LINES: Record<Of<"shape_text">["line"], [height: number, length: number, onward: string, back: string]> = {
  straight: [50, 312, "M4 34H316", "M316 16H4"],
  wave: [100, 360, "M12 55Q49 17 86 55T160 55T234 55T308 55", "M308 45Q271 83 234 45T160 45T86 45T12 45"],
  arc: [150, 401, "M8 140A160 160 0 0 1 312 140", "M312 118A160 160 0 0 0 8 118"],
  circle: [320, 754, "M40 160A120 120 0 1 1 160 280A120 120 0 0 1 40 160", "M40 160A120 120 0 1 0 160 40A120 120 0 0 0 40 160"],
  oval: [220, 640, "M30 110A130 70 0 1 1 160 180A130 70 0 0 1 30 110", "M30 110A130 70 0 1 0 160 40A130 70 0 0 0 30 110"],
  spiral: [
    320,
    1319,
    "M160 160a20 20 0 0 1 40 0a40 40 0 0 1-80 0a60 60 0 0 1 120 0a80 80 0 0 1-160 0a100 100 0 0 1 200 0a120 120 0 0 1-240 0",
    "M40 160a120 120 0 0 0 240 0a100 100 0 0 0-200 0a80 80 0 0 0 160 0a60 60 0 0 0-120 0a40 40 0 0 0 80 0a20 20 0 0 0-40 0",
  ],
};
/** About as wide as a letter is at the stylesheet's size, in the drawing's units. */
const LETTER = 13;

function ShapeText({ part, root }: PartProps<Of<"shape_text">>) {
  const id = useId();
  const [height, length, onward, back] = LINES[part.line];
  const start = (part.start ?? 0) / 1000;
  // Words too long for the line are drawn smaller: none is cut off.
  const fits = (length * (1 - start / 100)) / (part.text.length * LETTER);
  const drawn = (
    <svg viewBox={`0 0 320 ${height}`} role="img" aria-label={part.text} focusable="false">
      <path id={id} d={part.reversed === true ? back : onward} fill="none" />
      <text fontSize={fits < 1 ? `${fits.toFixed(2)}em` : undefined}>
        <textPath href={`#${id}`} startOffset={`${start}%`}>
          {part.text}
        </textPath>
      </text>
    </svg>
  );
  return <div {...root}>{part.link === undefined ? drawn : <LinkTo link={part.link}>{drawn}</LinkTo>}</div>;
}

export const parts = { shape_text: ShapeText };
