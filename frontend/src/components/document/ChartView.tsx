import { useMessages } from "../../hooks/useMessages";
import { useWord } from "./context";
import { list, number, records, text, type Untrusted } from "./values";
import { writeNumber } from "../../lib/written";

/** Series beyond these are only in the table: more hues could not be told apart. */
const MAX_SERIES = 8;
const WIDTH = 640;

interface Series {
  name: string;
  values: number[];
}

/** Round steps for an axis from the lowest to the highest value. */
export function ticks(low: number, high: number): number[] {
  const from = Math.min(0, low);
  const to = Math.max(0, high);
  const span = to - from || 1;
  const rough = span / 4;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = ([1, 2, 5, 10].find((size) => size * power >= rough) ?? 10) * power;
  const first = Math.floor(from / step);
  const last = Math.max(first + 1, Math.ceil(to / step));
  return Array.from({ length: last - first + 1 }, (_, at) => Number(((first + at) * step).toPrecision(12)));
}

const seriesClass = (index: number) => `ui-series ui-series--${String(index + 1)}`;

/** A bar with a rounded end and a square foot, for a value above or below the baseline. */
function bar(x: number, foot: number, end: number, width: number): string {
  const up = end <= foot;
  const radius = Math.min(4, width / 2, Math.abs(foot - end));
  const turn = up ? radius : -radius;
  return `M${String(x)} ${String(foot)}V${String(end + turn)}Q${String(x)} ${String(end)} ${String(x + radius)} ${String(end)}H${String(x + width - radius)}Q${String(x + width)} ${String(end)} ${String(x + width)} ${String(end + turn)}V${String(foot)}Z`;
}

function Plot({ size, kind, labels, series, format }: { size: "wide" | "narrow"; kind: "bar" | "line"; labels: string[]; series: Series[]; format: (value: number) => string }) {
  const span = size === "wide" ? WIDTH : WIDTH / 2;
  const all = series.flatMap((each) => each.values);
  const axis = ticks(Math.min(...all), Math.max(...all));
  const low = axis[0] ?? 0;
  const high = axis.at(-1) ?? 1;
  const height = 280;
  const top = 12;
  const bottom = height - 32;
  const left = 16 + 8 * Math.max(...axis.map((value) => format(value).length));
  const y = (value: number) => bottom - ((value - low) / (high - low || 1)) * (bottom - top);
  const band = (span - left - 8) / Math.max(labels.length, 1);
  const middle = (index: number) => left + band * (index + 0.5);
  // As many labels as fit side by side; every one is in the table.
  const longest = Math.min(16, Math.max(...labels.map((label) => label.length), 1));
  const every = Math.max(1, Math.ceil((longest * 7.5 + 12) / band));
  const width = Math.max(1, Math.min(24, (band * 0.76) / series.length - 2));
  return (
    <svg className={`ui-chart__plot ui-chart__plot--${size}`} viewBox={`0 0 ${String(span)} ${String(height)}`} aria-hidden="true" focusable="false">
      {axis.map((value) => (
        <g key={value}>
          <line className={value === 0 ? "ui-chart__base" : "ui-chart__grid"} x1={left} x2={span - 8} y1={y(value)} y2={y(value)} />
          <text className="ui-chart__text" x={left - 8} y={y(value) + 4} textAnchor="end">
            {format(value)}
          </text>
        </g>
      ))}
      {labels.map((label, index) =>
        index % every === 0 ? (
          <text key={index} className="ui-chart__text" x={middle(index)} y={height - 10} textAnchor="middle">
            {label.length > 16 ? `${label.slice(0, 15)}…` : label}
          </text>
        ) : null,
      )}
      {series.map((each, at) =>
        kind === "bar" ? (
          <g key={at} className={seriesClass(at)}>
            {each.values.map((value, index) => (
              <path key={index} d={bar(middle(index) - (series.length * (width + 2) - 2) / 2 + at * (width + 2), y(0), y(value), width)}>
                <title>{`${each.name} · ${labels[index] ?? ""}: ${format(value)}`}</title>
              </path>
            ))}
          </g>
        ) : (
          <g key={at} className={seriesClass(at)}>
            <polyline className="ui-chart__line" points={each.values.map((value, index) => `${String(middle(index))},${String(y(value))}`).join(" ")} />
            {each.values.map((value, index) => (
              <circle key={index} cx={middle(index)} cy={y(value)} r={labels.length > 40 ? 2 : 4}>
                <title>{`${each.name} · ${labels[index] ?? ""}: ${format(value)}`}</title>
              </circle>
            ))}
          </g>
        ),
      )}
    </svg>
  );
}

/** Parts of a whole as one bar; every part is named with its share below it. */
function Share({ labels, values, format }: { labels: string[]; values: number[]; format: (value: number) => string }) {
  const { lang } = useMessages();
  const whole = values.reduce((sum, value) => sum + value, 0) || 1;
  const percent = (value: number) => writeNumber(value / whole, lang, { style: "percent", maximumFractionDigits: 1 });
  return (
    <>
      <svg className="ui-chart__plot" viewBox={`0 0 ${String(WIDTH)} 28`} aria-hidden="true" focusable="false">
        {values.map((value, index) => {
          const before = values.slice(0, index).reduce((sum, each) => sum + each, 0);
          return (
            <rect
              key={index}
              className={seriesClass(Math.min(index, MAX_SERIES))}
              x={(before / whole) * WIDTH}
              y={2}
              width={Math.max(0, (value / whole) * WIDTH - 2)}
              height={24}
            >
              <title>{`${labels[index] ?? ""}: ${format(value)} (${percent(value)})`}</title>
            </rect>
          );
        })}
      </svg>
      <ul className="ui-legend ui-legend--share">
        {labels.map((label, index) => (
          <li key={index}>
            <span className={`${seriesClass(Math.min(index, MAX_SERIES))} ui-legend__key`} aria-hidden="true" />
            {label} <strong>{percent(values[index] ?? 0)}</strong>
          </li>
        ))}
      </ul>
    </>
  );
}

export function ChartView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { lang } = useMessages();
  const labels = list(node.labels).map(text);
  const series: Series[] = records(node.series).map((each) => ({
    name: text(each.name),
    values: labels.map((_, index) => number(list(each.values)[index]) ?? 0),
  }));
  const first = series[0];
  if (first === undefined || labels.length === 0) {
    return null;
  }
  const format = (value: number) => writeNumber(value, lang, { maximumFractionDigits: 2 });
  const title = text(node.title);
  const drawn = series.slice(0, MAX_SERIES);
  return (
    <figure className="ui-chart">
      <figcaption className="ui-chart__title">{title}</figcaption>
      {node.kind === "share" ? (
        <Share labels={labels} values={first.values.map((value) => Math.max(0, value))} format={format} />
      ) : (
        <>
          {drawn.length > 1 && (
            <ul className="ui-legend">
              {drawn.map((each, index) => (
                <li key={index}>
                  <span className={`${seriesClass(index)} ui-legend__key`} aria-hidden="true" />
                  {each.name}
                </li>
              ))}
            </ul>
          )}
          {/* Drawn for both widths, so that its words keep their size; the styles show one. */}
          <Plot size="wide" kind={node.kind === "line" ? "line" : "bar"} labels={labels} series={drawn} format={format} />
          <Plot size="narrow" kind={node.kind === "line" ? "line" : "bar"} labels={labels} series={drawn} format={format} />
        </>
      )}
      <details className="ui-chart__data">
        <summary>{word("chart-data")}</summary>
        <div className="table-wrap">
          <table className="table">
            <caption className="visually-hidden">{title}</caption>
            <thead>
              <tr>
                <th scope="col">{word("chart-label")}</th>
                {series.map((each, index) => (
                  <th key={index} scope="col">
                    {each.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {labels.map((label, index) => (
                <tr key={index}>
                  <th scope="row">{label}</th>
                  {series.map((each, at) => (
                    <td key={at}>{format(each.values[index] ?? 0)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </figure>
  );
}
