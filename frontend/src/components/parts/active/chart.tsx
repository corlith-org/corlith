/** Charts: a drawing beside the list of what it shows, which is all a reader needs. */
import { useMessages } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import type { Colour } from "../../../types/design";
import { written, type Of, type PartProps } from "../basic";

function paint(colour: Colour): string {
  const plain = "hex" in colour ? colour.hex : "site" in colour ? `var(--corlith-colour-${colour.site.replaceAll("_", "-")})` : `var(--corlith-${colour.token.replaceAll("_", "-")},currentColor)`;
  const opacity = "opacity" in colour ? colour.opacity : undefined;
  return opacity === undefined ? plain : `color-mix(in srgb,${plain} ${opacity / 10}%,transparent)`;
}

const TONES = 6;

/** Each value's share of all of them, and what comes before it, in hundredths of the whole. */
function slices(rows: Of<"chart">["rows"]): { share: number; from: number }[] {
  const total = rows.reduce((sum, { value }) => sum + value, 0);
  let before = 0;
  return rows.map(({ value }) => {
    const slice = { share: total === 0 ? 0 : (value / total) * 100, from: before };
    before += slice.share;
    return slice;
  });
}

function Chart({ part, root, behind }: PartProps<Of<"chart">>) {
  const { lang } = useMessages();
  const { rows, form } = part;
  const look = (index: number) => {
    const { colour } = rows[index] ?? {};
    // A colour of the design's own is an attribute of the drawing, which the policy allows.
    return colour === undefined ? { className: `part-chart__tone-${index % TONES}` } : { className: "part-chart__tone", color: paint(colour) };
  };
  const most = Math.max(1, ...rows.map(({ value }) => value));
  const parts = slices(rows);
  const bars = form === "bars";
  return (
    <figure {...root} className={cx(root.className, `part-chart--${form}`)}>
      {behind}
      <figcaption className="part-chart__title">{part.title}</figcaption>
      {!bars && (
        <svg viewBox="0 0 100 100" className="part-chart__drawing" aria-hidden="true" focusable="false">
          {parts.map(({ share, from }, index) =>
            share === 0 ? null : (
              <circle key={index} cx="50" cy="50" r={form === "pie" ? 25 : 38} strokeWidth={form === "pie" ? 50 : 22} pathLength="100" strokeDasharray={`${share.toFixed(2)} 100`} strokeDashoffset={(-from).toFixed(2)} {...look(index)} />
            ),
          )}
          {/* Where one ends and the next begins, whatever their colours. */}
          {rows.length > 1 &&
            parts.map(({ from }, index) => {
              const angle = (from / 100) * 2 * Math.PI;
              return <path key={index} className="part-chart__line" d={`M50 50L${(50 + 50 * Math.cos(angle)).toFixed(2)} ${(50 + 50 * Math.sin(angle)).toFixed(2)}`} />;
            })}
        </svg>
      )}
      <ul className="part-chart__rows">
        {rows.map(({ label, value }, index) => (
          <li key={index} className={part.look?.areas?.label}>
            {!bars && (
              <svg viewBox="0 0 10 10" className="part-chart__key" aria-hidden="true" focusable="false">
                <rect width="10" height="10" {...look(index)} />
              </svg>
            )}
            <span className="part-chart__name">{label}</span> <span className="part-chart__value">{written(value, lang)}</span>
            {bars && (
              <svg className="part-chart__bar" aria-hidden="true" focusable="false">
                <rect width={`${((value / most) * 100).toFixed(1)}%`} height="100%" {...look(index)} />
              </svg>
            )}
          </li>
        ))}
      </ul>
    </figure>
  );
}

export const parts = { chart: Chart };
