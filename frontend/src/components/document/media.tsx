import { Suspense, useEffect, useId, useRef, useState, type ComponentProps, type MouseEvent } from "react";
import { cx } from "../../lib/cx";
import { Away } from "../Away";
import { Button } from "../Button";
import { useHydrated } from "../display";
import { icons, useChunk, viewer } from "../parts/basic/chunk";
import type { Viewer as ViewerOnly } from "../parts/basic/Viewer";
import { useDocument, useWord } from "./context";
import { destination, list, records, sitePath, text, whole, type Untrusted } from "./values";

interface Shot {
  src: string;
  alt: string;
  caption: string;
  /** Where it leads, or nothing. */
  link: string;
}

const shots = (images: unknown, links?: unknown): Shot[] =>
  records(images).flatMap((image, index) => {
    const src = sitePath(image.src);
    return src === null ? [] : [{ src, alt: text(image.alt), caption: text(image.caption), link: text(list(links)[index]) }];
  });

export function ImageView({ node }: { node: Untrusted }) {
  const [shot] = shots([node]);
  return shot === undefined ? null : (
    <figure className="ui-image">
      <img src={shot.src} alt={shot.alt} loading="lazy" decoding="async" />
      {shot.caption !== "" && <figcaption>{shot.caption}</figcaption>}
    </figure>
  );
}

const LAYOUTS = ["grid", "justified", "masonry", "single"] as const;
const SHAPES = ["own", "square", "landscape", "wide"] as const;

function ViewerHere(props: ComponentProps<typeof ViewerOnly>) {
  const { Viewer } = useChunk(viewer);
  return <Viewer {...props} />;
}

/** Pictures side by side. Opened large in the Page Designer's viewer, fetched for the first one; without scripts the link shows the picture. */
export function GalleryView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const images = shots(node.images ?? node.pictures, node.links);
  const layout = LAYOUTS.find((known) => known === node.layout) ?? "grid";
  const shape = SHAPES.find((known) => known === node.shape);
  const columns = node.columns === undefined ? undefined : whole(node.columns, 1, 8);
  const over = node.caption_place === "over";
  // A page at a time needs scripts: without them every picture is there.
  const step = node.per_page === undefined ? images.length : whole(node.per_page, 1, 255);
  const [until, setUntil] = useState(step);
  const visible = hydrated ? images.slice(0, until) : images;
  const [open, setOpen] = useState<number | null>(null);
  const show = (event: MouseEvent, index: number, src: string) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    Promise.all([viewer.load(), icons.load()]).then(
      () => {
        setOpen(index);
      },
      // The large view cannot be reached: the picture itself, as without scripts.
      () => {
        window.location.assign(src);
      },
    );
  };
  return (
    <>
      <ul className={cx("ui-gallery", `ui-gallery--${layout}`, shape && `ui-gallery--${shape}`, columns !== undefined && `ui-gallery--columns-${String(columns)}`, over && "ui-gallery--over")}>
        {visible.map((shot, index) => {
          const picture = <img src={shot.src} alt={shot.alt} loading="lazy" decoding="async" />;
          const target = shot.link === "" ? null : destination(pluginId, shot.link);
          const name = shot.alt || shot.caption || String(index + 1);
          return (
            <li key={index}>
              <figure className="ui-image">
                {target !== null && target.host !== null ? (
                  <Away href={target.href} aria-label={name}>
                    {picture}
                  </Away>
                ) : target !== null ? (
                  <a href={target.href} aria-label={name}>
                    {picture}
                  </a>
                ) : node.viewer === true ? (
                  <a
                    href={shot.src}
                    aria-label={word("gallery-open", { picture: name })}
                    onClick={(event) => {
                      show(event, index, shot.src);
                    }}
                  >
                    {picture}
                  </a>
                ) : (
                  picture
                )}
                {shot.caption !== "" && node.caption_place !== "none" && <figcaption>{shot.caption}</figcaption>}
              </figure>
            </li>
          );
        })}
      </ul>
      {visible.length < images.length && (
        <p className="ui-action">
          <Button
            onClick={() => {
              setUntil(until + step);
            }}
          >
            {word("pictures-more", { shown: visible.length, total: images.length })}
          </Button>
        </p>
      )}
      {open !== null && (
        <div className="ui-parts ui-parts--apart">
          <Suspense fallback={null}>
            <ViewerHere
              items={images.map((shot) => ({ title: shot.alt, content: <img key={shot.src} src={shot.src} alt={shot.alt} />, caption: shot.caption || undefined }))}
              at={open}
              onClose={() => {
                setOpen(null);
              }}
            />
          </Suspense>
        </div>
      )}
    </>
  );
}

/**
 * Nothing is fetched before the reader asks: a player for a file of this site, a frame for a film
 * of a service an administrator allowed (`film`, which the host adds), else a link.
 */
export function VideoView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const [playing, setPlaying] = useState(false);
  const notice = useId();
  const player = useRef<HTMLVideoElement & HTMLIFrameElement>(null);
  useEffect(() => {
    if (playing) {
      player.current?.focus();
    }
  }, [playing]);
  const title = text(node.title);
  const poster = sitePath(node.poster);
  const target = destination(pluginId, node.src);
  const [film] = records([node.film]);
  const framed = sitePath(film?.src);
  if (target === null) {
    return <p>{title}</p>;
  }
  if (playing && framed !== null) {
    // Its own policy lets this page of the site frame the service, and only that.
    return <iframe ref={player} className="ui-video__player" src={framed} title={title} allow="autoplay; fullscreen; encrypted-media; picture-in-picture" allowFullScreen />;
  }
  if (playing) {
    const tracks = records(node.captions).flatMap((each) => {
      const src = sitePath(each.src);
      return src === null ? [] : [{ src, language: text(each.language), label: text(each.label) }];
    });
    return (
      // A plugin that has captions gives them; its title says what the video is.
      // eslint-disable-next-line jsx-a11y/media-has-caption
      <video ref={player} className="ui-video__player" src={target.href} controls autoPlay aria-label={title} poster={poster ?? undefined}>
        {tracks.map((track, index) => (
          <track key={index} kind="captions" src={track.src} srcLang={track.language} label={track.label} default={index === 0} />
        ))}
      </video>
    );
  }
  const here = target.host === null || framed !== null;
  const label = here ? word("video-play", { title }) : word("video-at", { title, host: target.host ?? "" });
  return (
    <figure className="ui-film">
      <a
        className="ui-video"
        href={target.href}
        aria-describedby={framed === null ? undefined : notice}
        rel={target.host === null ? undefined : "noopener noreferrer nofollow"}
        onClick={
          here
            ? (event) => {
                event.preventDefault();
                setPlaying(true);
              }
            : undefined
        }
      >
        <span className="ui-video__picture">
          {poster !== null && <img src={poster} alt="" loading="lazy" decoding="async" />}
          <svg className="ui-video__play" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
            <path d="M8 5l11 7-11 7z" />
          </svg>
        </span>
        <span className="ui-video__label">{label}</span>
      </a>
      {framed !== null && <figcaption id={notice}>{word("video-contacts", { service: text(film?.service) })}</figcaption>}
    </figure>
  );
}
