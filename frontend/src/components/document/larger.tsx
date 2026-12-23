import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { cx } from "../../lib/cx";
import { Button } from "../Button";
import { useHydrated } from "../display";
import { useDocument, useWord } from "./context";
import { destination, list, number, records, sitePath, text, whole, isRecord, type Untrusted } from "./values";

const PLACES = ["top_left", "top", "top_right", "left", "centre", "right", "bottom_left", "bottom", "bottom_right"] as const;
const place = (value: unknown, otherwise: string): string => PLACES.find((known) => known === value) ?? otherwise;

const still = (): boolean => typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

function Picture({ picture, eager = false }: { picture: unknown; eager?: boolean }) {
  const src = isRecord(picture) ? sitePath(picture.src) : null;
  return src === null || !isRecord(picture) ? null : <img src={src} alt={text(picture.alt)} loading={eager ? undefined : "lazy"} decoding="async" />;
}

/**
 * Slides. Without scripts they follow each other; with them one is shown at a time. They move by
 * themselves only if the plugin asks, never for whoever wants less movement, and not while the
 * reader points at them, has the keyboard in them or has paused them.
 */
export function SlidesView({ node, draw }: { node: Untrusted; draw: (nodes: unknown) => ReactNode }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const [at, setAt] = useState(0);
  const [paused, setPaused] = useState(false);
  const [busy, setBusy] = useState(false);
  // The first slide is simply there; only a change is animated.
  const [moved, setMoved] = useState(false);
  const slides = records(node.slides).slice(0, 200);
  const total = slides.length;
  const seconds = number(node.autoplay_seconds);
  const moves = hydrated && seconds !== undefined && total > 1 && !still();
  const running = moves && !paused && !busy;
  useEffect(() => {
    if (!running) {
      return undefined;
    }
    const timer = setInterval(
      () => {
        setAt((from) => (from + 1) % total);
        setMoved(true);
      },
      whole(seconds, 5, 60) * 1000,
    );
    return () => {
      clearInterval(timer);
    };
  }, [running, seconds, total, at]);
  const go = (to: number) => {
    setAt((to + total) % total);
    setPaused(true);
    setMoved(true);
  };
  const transition = moved && (node.transition === "fade" || node.transition === "slide") ? node.transition : "none";
  return (
    // Only heard, to stand still while the reader is in it.
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <section
      className={cx("ui-slides", node.full_width === true && "ui-slides--full")}
      aria-roledescription={word("slides")}
      aria-label={text(node.label)}
      onMouseEnter={() => {
        setBusy(true);
      }}
      onMouseLeave={() => {
        setBusy(false);
      }}
      onFocus={() => {
        setBusy(true);
      }}
      onBlur={() => {
        setBusy(false);
      }}
    >
      {/* Before the slides, so that it comes first for the keyboard. */}
      {hydrated && total > 1 && (
        <div className="ui-slides__controls">
          {moves && (
            <Button
              onClick={() => {
                setPaused(!paused);
              }}
            >
              {word(paused ? "slides-play" : "slides-pause")}
            </Button>
          )}
          <Button
            onClick={() => {
              go(at - 1);
            }}
          >
            {word("slides-previous")}
          </Button>
          <Button
            onClick={() => {
              go(at + 1);
            }}
          >
            {word("slides-next")}
          </Button>
        </div>
      )}
      <div className={`ui-slides__stage ui-slides__stage--${transition}`} aria-live={running ? "off" : "polite"}>
        {slides.map((slide, index) => {
          const target = slide.href === undefined ? null : destination(pluginId, slide.href);
          const picture = <Picture picture={slide.picture} eager={index === 0} />;
          const name = word("slides-place", { number: index + 1, total });
          return (
            <div key={index} role="group" aria-roledescription={word("slide")} aria-label={name} className="ui-slide" hidden={hydrated && index !== at}>
              {target === null ? (
                picture
              ) : (
                <a className="ui-slide__link" href={target.href} aria-label={(isRecord(slide.picture) && text(slide.picture.alt)) || name}>
                  {picture}
                </a>
              )}
              {records(slide.layers).map((layer, number) => {
                const wide = place(layer.place, "centre");
                return (
                  <div key={number} className={`ui-layer ui-layer--${wide} ui-layer--narrow-${place(layer.narrow, wide)}`}>
                    {draw(layer.children)}
                  </div>
                );
              })}
            </div>
          );
        })}
      </div>
      {hydrated && total > 1 && (
        <ul className={cx("ui-slides__choose", node.thumbnails === true && "ui-slides__choose--pictures")}>
          {slides.map((slide, index) => (
            <li key={index}>
              <button
                type="button"
                aria-label={word("slides-choose", { number: index + 1 })}
                aria-current={index === at ? "true" : undefined}
                onClick={() => {
                  go(index);
                }}
              >
                {node.thumbnails === true && isRecord(slide.picture) ? (
                  <Picture picture={{ ...slide.picture, alt: "" }} />
                ) : (
                  <span aria-hidden="true">{index + 1}</span>
                )}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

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

/** Two pictures: side by side without scripts, one over the other with a slider with them. */
export function CompareView({ node }: { node: Untrusted }) {
  const word = useWord();
  const hydrated = useHydrated();
  const id = useId();
  const over = useRef<HTMLDivElement>(null);
  const [share, setShare] = useState(50);
  useEffect(() => {
    // Set by script: the page's policy allows no styles written in the markup.
    over.current?.style.setProperty("clip-path", `inset(0 ${String(100 - share)}% 0 0)`);
  }, [share, hydrated]);
  const caption = (picture: unknown, name: string) => (isRecord(picture) && text(picture.caption)) || word(name);
  if (!hydrated) {
    return (
      <div className="ui-compare ui-compare--apart" role="group" aria-label={text(node.label)}>
        {(["before", "after"] as const).map((name) => (
          <figure key={name} className="ui-image">
            <Picture picture={node[name]} />
            <figcaption>{caption(node[name], `compare-${name}`)}</figcaption>
          </figure>
        ))}
      </div>
    );
  }
  return (
    <div className="ui-compare" role="group" aria-label={text(node.label)}>
      <div className="ui-compare__stage">
        <Picture picture={node.after} />
        <div ref={over} className="ui-compare__over">
          <Picture picture={node.before} />
        </div>
      </div>
      <label htmlFor={id}>{text(node.label)}</label>
      <input
        id={id}
        type="range"
        min={0}
        max={100}
        value={share}
        aria-valuetext={word("compare-share", { share })}
        onChange={(event) => {
          setShare(Number(event.target.value));
        }}
      />
      <p className="ui-compare__names" aria-hidden="true">
        <span>{caption(node.before, "compare-before")}</span>
        <span>{caption(node.after, "compare-after")}</span>
      </p>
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

const CORNERS = ["top_left", "top_right", "bottom_left", "bottom_right"] as const;

/** In its place without scripts; with them in a corner of the window, below any dialog. */
export function FloatingView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const hydrated = useHydrated();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const box = ref.current;
    // Older browsers keep it in its place.
    if (hydrated && box !== null && typeof box.showPopover === "function" && !box.matches(":popover-open")) {
      box.showPopover();
    }
  }, [hydrated]);
  const corner = CORNERS.find((known) => known === node.corner) ?? "bottom_right";
  return (
    <div ref={ref} className={cx("ui-floating", hydrated && `ui-floating--${corner}`)} popover={hydrated ? "manual" : undefined}>
      {children}
    </div>
  );
}
