/**
 * What moves by itself behind a part: a film, or pictures that take turns. It says nothing that is
 * not in the part, begins only with scripts and where less motion was not asked for, and always has
 * a button that stops it. Without all that there is a picture, which is what the server draws.
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { cx } from "../../../lib/cx";
import type { ShownFilm, ShownSlideshow } from "../../../types/design";
import { fileOf, type Drawing, type ImageNode } from "./drawing";
import { Picture } from "./Picture";
import { LESS_MOTION, queryOf, Switch, useMatches } from "./switch";

function Still({ node, drawing }: { node: ImageNode; drawing: Drawing }) {
  const view = fileOf(drawing.context, node.file);
  return view?.image === true ? <Picture node={{ ...node, alt: "", title: undefined }} view={view} className="part-behind__picture" late={node !== drawing.first} stretches /> : null;
}

export function Film({ film, drawing }: { film: ShownFilm; drawing: Drawing }): ReactNode {
  const root = useRef<HTMLSpanElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const less = useMatches(root, LESS_MOTION);
  // `not all` holds nowhere.
  const kept = useMatches(root, (film.not_on ?? []).map(queryOf).join(", ") || "not all");
  /** What was pressed; until then the browser's settings decide. */
  const [pressed, setPressed] = useState<boolean | null>(null);
  const [moves, setMoves] = useState(false);
  /** The browser cannot fetch or play it: the picture stays, or the part's colour. */
  const [broken, setBroken] = useState(false);
  const given = fileOf(drawing.context, film.file);
  const file = broken ? undefined : given;
  const can = file !== undefined && drawing.canvas === undefined && less !== null && kept === false;
  const goes = can && (pressed ?? !less);
  const { start = 0, end, picture } = film;
  const again = film.loop !== "no";

  useEffect(() => {
    const element = video.current;
    if (goes) {
      // Refused where the browser saves power: the button says so.
      element?.play().catch(() => undefined);
    } else {
      element?.pause();
    }
  }, [goes]);
  /** At the end of its piece. */
  const over = (element: HTMLVideoElement) => {
    if (again) {
      element.currentTime = start;
      element.play().catch(() => undefined);
    } else {
      element.pause();
    }
  };
  const press = () => {
    const element = video.current;
    setPressed(!moves);
    if (!moves && element !== null) {
      if (element.ended || (end !== undefined && element.currentTime >= end)) {
        element.currentTime = start;
      }
      element.play().catch(() => undefined);
    }
  };
  // Its first picture stands for one that was not given.
  const shown = file !== undefined && (goes || moves || pressed !== null || picture === undefined);
  return (
    <>
      <span ref={root} className="part-behind" aria-hidden="true">
        {picture && <Still node={picture} drawing={drawing} />}
        {shown && (
          <video
            ref={video}
            className="part-behind__picture"
            playsInline
            muted
            disablePictureInPicture
            preload={goes ? "auto" : "metadata"}
            loop={again && start === 0 && end === undefined}
            src={start === 0 ? file.url : `${file.url}#t=${start}`}
            onPlay={() => { setMoves(true); }}
            onPause={() => { setMoves(false); }}
            onError={() => { setBroken(true); }}
            onEnded={(event) => { over(event.currentTarget); }}
            onTimeUpdate={({ currentTarget }) => {
              if (end !== undefined && !currentTarget.paused && currentTarget.currentTime >= end) {
                over(currentTarget);
              }
            }}
          />
        )}
      </span>
      {can && <Switch moves={moves} onPress={press} />}
    </>
  );
}

export function Slideshow({ slideshow, drawing }: { slideshow: ShownSlideshow; drawing: Drawing }): ReactNode {
  const root = useRef<HTMLSpanElement>(null);
  const less = useMatches(root, LESS_MOTION);
  const [pressed, setPressed] = useState<boolean | null>(null);
  const nodes = slideshow.nodes.filter(({ file }) => fileOf(drawing.context, file)?.image === true);
  const count = nodes.length;
  /** `reached`: the last one that was shown. The one after it is fetched while that is looked at. */
  const [{ now, before, reached }, setTurn] = useState({ now: 0, before: -1, reached: 0 });
  const can = count > 1 && drawing.canvas === undefined && less !== null;
  const goes = can && (pressed ?? !less);
  const { every } = slideshow;

  useEffect(() => {
    const element = root.current;
    const view = element?.ownerDocument.defaultView;
    if (!goes || !element || !view) {
      return;
    }
    element.style.setProperty("--every", `${every}ms`);
    const timer = view.setInterval(() => {
      setTurn((turn) => {
        const next = (turn.now + 1) % count;
        return { now: next, before: turn.now, reached: Math.max(turn.reached, next) };
      });
    }, every);
    return () => {
      view.clearInterval(timer);
    };
  }, [goes, every, count]);
  const fetched = goes || reached > 0 ? Math.min(count, reached + 2) : 1;
  return (
    <>
      <span ref={root} className={cx("part-behind", "part-slides", slideshow.how === "slide" && "part-slides--slide", slideshow.zooms === "yes" && "part-slides--zooms", !goes && "part-slides--still")} aria-hidden="true">
        {nodes.slice(0, fetched).map((node, index) => (
          <span key={index} className={cx("part-slides__one", index === now && "part-slides__one--now", index === before && "part-slides__one--before")}>
            <Still node={node} drawing={index === 0 ? drawing : { ...drawing, first: node }} />
          </span>
        ))}
      </span>
      {can && <Switch moves={goes} onPress={() => { setPressed(!goes); }} />}
    </>
  );
}
