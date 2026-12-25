import { useId, useRef } from "react";
import { useHydrated } from "../display";
import { useDocument, useWord } from "./context";
import { Picture } from "./Picture";
import { destination, list, number, records, sitePath, text, whole, type Untrusted } from "./values";

/**
 * A PDF of this site, to save. It is never opened here: a browser's own viewer would run what the
 * file holds.
 */
export function PdfView({ node }: { node: Untrusted }) {
  const word = useWord();
  const src = sitePath(node.src);
  const title = text(node.title);
  return src === null ? (
    <p>{title}</p>
  ) : (
    <p className="ui-pdf">
      <strong>{title}</strong>
      <a href={src} download="" className="btn btn--secondary">
        {word("pdf-save")}
        <span className="visually-hidden">: {title}</span>
      </a>
    </p>
  );
}

const clock = (seconds: number): string => {
  const two = (value: number) => String(value).padStart(2, "0");
  const hours = Math.floor(seconds / 3600);
  return `${hours > 0 ? `${String(hours)}:` : ""}${two(Math.floor(seconds / 60) % 60)}:${two(seconds % 60)}`;
};

const SPEEDS = [0.75, 1, 1.25, 1.5, 2];

/** The browser's player; a chapter is a link into the file, so it works without scripts too. */
export function AudioView({ node }: { node: Untrusted }) {
  const word = useWord();
  const hydrated = useHydrated();
  const id = useId();
  const player = useRef<HTMLAudioElement>(null);
  const src = sitePath(node.src);
  const title = text(node.title);
  const chapters = records(node.chapters);
  const transcript = text(node.transcript);
  if (src === null) {
    return <p>{title}</p>;
  }
  return (
    <div className="ui-audio">
      <Picture picture={node.artwork} />
      <div className="ui-audio__body">
        <p className="ui-audio__title">{title}</p>
        {/* What is said is below it as text. */}
        {/* eslint-disable-next-line jsx-a11y/media-has-caption */}
        <audio ref={player} src={src} controls preload="none" aria-label={title} />
        {hydrated && (
          <p className="ui-audio__speed">
            <label htmlFor={id}>{word("audio-speed")}</label>{" "}
            <select
              id={id}
              className="input"
              defaultValue="1"
              onChange={(event) => {
                if (player.current !== null) {
                  player.current.playbackRate = Number(event.target.value);
                }
              }}
            >
              {SPEEDS.map((speed) => (
                <option key={speed} value={speed}>
                  {speed}×
                </option>
              ))}
            </select>
          </p>
        )}
        {chapters.length > 0 && (
          <>
            <p id={`${id}-chapters`} className="ui-audio__title">
              {word("audio-chapters")}
            </p>
            <ol className="ui-list" aria-labelledby={`${id}-chapters`}>
              {chapters.map((chapter, index) => {
                const start = whole(chapter.seconds, 0, 1_000_000);
                return (
                  <li key={index}>
                    <a
                      href={`${src}#t=${String(start)}`}
                      onClick={(event) => {
                        const audio = player.current;
                        if (audio !== null && !event.metaKey && !event.ctrlKey && !event.shiftKey) {
                          event.preventDefault();
                          audio.currentTime = start;
                          // Refused by the browser: the reader presses play.
                          void audio.play().catch(() => undefined);
                        }
                      }}
                    >
                      {text(chapter.title)}
                    </a>{" "}
                    <span className="ui-muted">{clock(start)}</span>
                  </li>
                );
              })}
            </ol>
          </>
        )}
        {transcript !== "" && (
          <details className="ui-panel">
            <summary>{word("transcript")}</summary>
            <p className="ui-panel__body prewrap">{transcript}</p>
          </details>
        )}
      </div>
    </div>
  );
}

const WIDTH = 640;
const HEIGHT = 400;
const EDGE = 32;

/** Where a place on earth is drawn (Mercator, as street maps are). */
function flat(latitude: number, longitude: number): [number, number] {
  const angle = (Math.min(85, Math.max(-85, latitude)) * Math.PI) / 180;
  return [(longitude * Math.PI) / 180, -Math.log(Math.tan(Math.PI / 4 + angle / 2))];
}

/** The places in relation to each other, without the land under them, and always as a list. */
export function MapView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const title = text(node.title);
  const markers = records(node.markers).map((marker) => ({
    title: text(marker.title),
    about: text(marker.text),
    target: marker.href === undefined ? null : destination(pluginId, marker.href),
    at: flat(number(marker.latitude) ?? 0, number(marker.longitude) ?? 0),
  }));
  const shapes = records(node.shapes).map((shape) => ({
    title: text(shape.title),
    closed: shape.closed === true,
    outline: list(shape.outline).map((pair) => flat(number(list(pair)[0]) ?? 0, number(list(pair)[1]) ?? 0)),
  }));
  const all = [...markers.map((marker) => marker.at), ...shapes.flatMap((shape) => shape.outline)];
  const xs = all.map(([x]) => x);
  const ys = all.map(([, y]) => y);
  const [left, top] = [Math.min(...xs), Math.min(...ys)];
  const [wide, high] = [Math.max(...xs) - left, Math.max(...ys) - top];
  const scale = Math.min((WIDTH - 2 * EDGE) / Math.max(wide, 1e-6), (HEIGHT - 2 * EDGE) / Math.max(high, 1e-6));
  const on = ([x, y]: [number, number]): [number, number] => [WIDTH / 2 + (x - left - wide / 2) * scale, HEIGHT / 2 + (y - top - high / 2) * scale];
  const points = (outline: [number, number][]) =>
    outline
      .map(on)
      .map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`)
      .join(" ");
  return (
    <figure className="ui-map">
      <figcaption>{title}</figcaption>
      {all.length > 1 && (
        <svg viewBox={`0 0 ${String(WIDTH)} ${String(HEIGHT)}`} role="img" aria-label={word("map-of", { title })}>
          {shapes.map((shape, index) =>
            shape.closed ? <polygon key={index} className="ui-map__area" points={points(shape.outline)} /> : <polyline key={index} className="ui-map__line" points={points(shape.outline)} />,
          )}
          {markers.map((marker, index) => {
            const [x, y] = on(marker.at);
            return (
              <g key={index} className="ui-map__pin">
                <circle cx={x} cy={y} r={13} />
                <text x={x} y={y + 5} textAnchor="middle">
                  {index + 1}
                </text>
              </g>
            );
          })}
        </svg>
      )}
      {markers.length > 0 && (
        <ol className="ui-list">
          {markers.map((marker, index) => (
            <li key={index}>
              {marker.target === null ? <strong>{marker.title}</strong> : <a href={marker.target.href}>{marker.title}</a>}
              {marker.about !== "" && <p className="prewrap">{marker.about}</p>}
            </li>
          ))}
        </ol>
      )}
      {shapes.length > 0 && (
        <ul className="ui-list">
          {shapes.map((shape, index) => (
            <li key={index}>{shape.title}</li>
          ))}
        </ul>
      )}
    </figure>
  );
}
