/** Video and sound. */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useMessages, useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { Icon, LargeLink, LinkTo, type Of, type PartProps } from ".";
import { fileOf, type Drawing } from "./drawing";
import { Picture } from "./Picture";

/** Where a video of another site is watched. Nothing is asked of that site before the link is followed. */
const OUTSIDE = {
  youtube: { name: "YouTube", page: (code: string) => `https://www.youtube.com/watch?v=${encodeURIComponent(code)}` },
  vimeo: { name: "Vimeo", page: (code: string) => `https://vimeo.com/${encodeURIComponent(code)}` },
  dailymotion: { name: "Dailymotion", page: (code: string) => `https://www.dailymotion.com/video/${encodeURIComponent(code)}` },
};

/**
 * A video of this site in its place. With `corner`, while it plays and its place is out of the
 * window, it stands in a corner of it: in the browser's top layer, where nothing on the page covers
 * or cuts it. Its place keeps its height, so nothing moves.
 */
function Placed({ part, drawing, root }: Omit<PartProps<Of<"video">>, "behind">) {
  const t = useT();
  const place = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [moves, setMoves] = useState(false);
  const follows = part.corner === true && drawing.canvas === undefined;
  const wanted = follows && moves;
  const [out, setOut] = useState(false);
  const away = wanted && out;
  useEffect(() => {
    const element = place.current;
    const view = element?.ownerDocument.defaultView;
    if (!wanted || !element || !view || !("IntersectionObserver" in view)) {
      return;
    }
    const watch = new view.IntersectionObserver((entries) => {
      setOut(entries.at(-1)?.isIntersecting === false);
    });
    watch.observe(element);
    return () => {
      watch.disconnect();
      setOut(false);
    };
  }, [wanted]);
  useEffect(() => {
    const spot = place.current;
    const element = box.current;
    if (!away || !spot || !element || typeof element.showPopover !== "function") {
      return;
    }
    spot.style.height = `${spot.getBoundingClientRect().height}px`;
    element.popover = "manual";
    element.showPopover();
    return () => {
      element.popover = null;
      spot.style.height = "";
    };
  }, [away]);
  if (!follows) {
    return (
      <div {...root}>
        <Player part={part} drawing={drawing} />
      </div>
    );
  }
  return (
    <div {...root} ref={place}>
      <div ref={box} className="part-video__box" role={away ? "group" : undefined} aria-label={away ? part.title : undefined}>
        <Player part={part} drawing={drawing} onMoves={setMoves} />
        {away && (
          // Paused, it goes back to its place: a video no one sees should not be heard.
          <button type="button" className="part-tool part-video__close" aria-label={t("parts-close-video")} onClick={() => box.current?.querySelector("video")?.pause()}>
            <Icon icon={{ name: "cross" }} />
          </button>
        )}
      </div>
    </div>
  );
}

function Player({ part, drawing, playing = false, onMoves }: { part: Of<"video">; drawing: Drawing; playing?: boolean; onMoves?: (moves: boolean) => void }) {
  const t = useT();
  const { lang } = useMessages();
  const video = useRef<HTMLVideoElement>(null);
  const [moves, setMoves] = useState(false);
  const itself = part.plays_itself === true && !playing && drawing.canvas === undefined;
  useEffect(() => {
    // Not the `autoplay` attribute: that would also start for someone who asked for less motion.
    const element = video.current;
    const less = element?.ownerDocument.defaultView?.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (element !== null && (playing || (itself && less === false))) {
      element.play().catch(() => undefined);
    }
  }, [itself, playing]);
  const file = "file" in part.source ? fileOf(drawing.context, part.source.file) : undefined;
  if (file === undefined) {
    return null;
  }
  const from = part.start ?? 0;
  const span = part.start === undefined && part.end === undefined ? "" : `#t=${from}${part.end === undefined ? "" : `,${part.end}`}`;
  const captions = fileOf(drawing.context, part.captions)?.url;
  return (
    <>
      {/* eslint-disable-next-line jsx-a11y/media-has-caption -- captions where the owner gave a file of them */}
      <video
        ref={video}
        className={cx("part-video__player", part.look?.areas?.picture)}
        controls
        playsInline
        preload="metadata"
        aria-label={part.title}
        poster={fileOf(drawing.context, part.picture)?.url}
        loop={part.loop}
        muted={part.muted === true || itself}
        width={file.width ?? undefined}
        height={file.height ?? undefined}
        onPlay={() => { setMoves(true); onMoves?.(true); }}
        onPause={() => { setMoves(false); onMoves?.(false); }}
      >
        <source src={`${file.url}${span}`} type={file.mime} />
        {captions === undefined ? null : <track kind="captions" src={captions} srcLang={lang} label={lang} default />}
        <a href={file.url}>{t("parts-download", { name: file.filename })}</a>
      </video>
      {itself && moves && (
        <button type="button" className="part-tool part-video__pause" aria-label={t("parts-pause")} onClick={() => video.current?.pause()}>
          <Icon icon={{ name: "pause" }} />
        </button>
      )}
    </>
  );
}

function Video({ part, drawing, root }: PartProps<Of<"video">>) {
  const t = useT();
  const { source } = part;
  const outside = "outside" in source ? OUTSIDE[source.outside] : undefined;
  if (outside === undefined && part.opens_large !== true) {
    return <Placed part={part} drawing={drawing} root={root} />;
  }
  const view = fileOf(drawing.context, part.picture);
  const front = (
    <>
      {view?.image === true && part.picture !== undefined && (
        <Picture node={{ kind: "image", file: part.picture, alt: "" }} view={view} className={part.look?.areas?.picture} share={drawing.share} late stretches />
      )}
      <span className="part-video__words">
        <Icon icon={{ name: "play" }} className="part-video__play" />
        <span>
          <strong>{part.title}</strong> <span>{outside === undefined ? t("parts-play") : t("parts-watch", { name: outside.name })}</span>
        </span>
      </span>
    </>
  );
  const file = "file" in source ? fileOf(drawing.context, source.file) : undefined;
  let link: ReactNode = null;
  if (outside !== undefined && "outside" in source) {
    link = (
      <LinkTo link={{ href: outside.page(source.code), new_tab: true }} className="part-video__front">
        {front}
      </LinkTo>
    );
  } else if (file !== undefined) {
    link = (
      <LargeLink items={[{ title: part.title, content: <Player part={part} drawing={drawing} playing /> }]} href={file.url} className="part-video__front">
        {front}
      </LargeLink>
    );
  }
  return link === null ? null : <div {...root}>{link}</div>;
}

function Audio({ part, drawing, root }: PartProps<Of<"audio">>) {
  const t = useT();
  const file = fileOf(drawing.context, part.file);
  return file === undefined ? null : (
    <figure {...root}>
      <figcaption>{part.title}</figcaption>
      {/* eslint-disable-next-line jsx-a11y/media-has-caption -- a sound file has no words to show */}
      <audio controls preload="none" src={file.url} aria-label={part.title}>
        <a href={file.url}>{t("parts-download", { name: file.filename })}</a>
      </audio>
    </figure>
  );
}

export const parts = { video: Video, audio: Audio };
