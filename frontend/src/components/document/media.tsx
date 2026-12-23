import { useEffect, useRef, useState } from "react";
import { Button } from "../Button";
import { Dialog } from "../Dialog";
import { useHydrated } from "../display";
import { useDocument, useWord } from "./context";
import { destination, records, sitePath, text, whole, type Untrusted } from "./values";

interface Shot {
  src: string;
  alt: string;
  caption: string;
}

const shots = (images: unknown): Shot[] =>
  records(images).flatMap((image) => {
    const src = sitePath(image.src);
    return src === null ? [] : [{ src, alt: text(image.alt), caption: text(image.caption) }];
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

/** Pictures side by side. Opened large in a dialog; without scripts the link shows the picture. */
export function GalleryView({ node }: { node: Untrusted }) {
  const word = useWord();
  const hydrated = useHydrated();
  const images = shots(node.images ?? node.pictures);
  const layout = LAYOUTS.find((known) => known === node.layout) ?? "grid";
  // A page at a time needs scripts: without them every picture is there.
  const step = node.per_page === undefined ? images.length : whole(node.per_page, 1, 255);
  const [until, setUntil] = useState(step);
  const visible = hydrated ? images.slice(0, until) : images;
  const [open, setOpen] = useState<number | null>(null);
  const current = open === null ? undefined : images[open];
  const move = (by: number) => {
    setOpen((from) => (from === null ? null : (from + by + images.length) % images.length));
  };
  return (
    <>
      <ul className={`ui-gallery ui-gallery--${layout}`}>
        {visible.map((shot, index) => {
          const picture = <img src={shot.src} alt={shot.alt} loading="lazy" decoding="async" />;
          return (
            <li key={index}>
              <figure className="ui-image">
                {node.viewer === true ? (
                  <a
                    href={shot.src}
                    aria-label={word("gallery-open", { picture: shot.alt || shot.caption || String(index + 1) })}
                    onClick={(event) => {
                      if (!event.metaKey && !event.ctrlKey && !event.shiftKey) {
                        event.preventDefault();
                        setOpen(index);
                      }
                    }}
                  >
                    {picture}
                  </a>
                ) : (
                  picture
                )}
                {shot.caption !== "" && <figcaption>{shot.caption}</figcaption>}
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
      {node.viewer === true && (
        <Dialog
          open={current !== undefined}
          title={word("gallery-place", { number: (open ?? 0) + 1, total: images.length })}
          className="ui-viewer"
          onClose={() => {
            setOpen(null);
          }}
          footer={
            <>
              {images.length > 1 && (
                <>
                  <Button
                    onClick={() => {
                      move(-1);
                    }}
                  >
                    {word("gallery-previous")}
                  </Button>
                  <Button
                    onClick={() => {
                      move(1);
                    }}
                  >
                    {word("gallery-next")}
                  </Button>
                </>
              )}
              <Button
                variant="primary"
                onClick={() => {
                  setOpen(null);
                }}
              >
                {word("close")}
              </Button>
            </>
          }
        >
          {current !== undefined && (
            <figure className="ui-image" aria-live="polite">
              <img src={current.src} alt={current.alt} />
              {current.caption !== "" && <figcaption>{current.caption}</figcaption>}
            </figure>
          )}
        </Dialog>
      )}
    </>
  );
}

/** Nothing is fetched before the reader asks: a player for a file of this site, else a link. */
export function VideoView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const [playing, setPlaying] = useState(false);
  const player = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    if (playing) {
      player.current?.focus();
    }
  }, [playing]);
  const title = text(node.title);
  const poster = sitePath(node.poster);
  const target = destination(pluginId, node.src);
  if (target === null) {
    return <p>{title}</p>;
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
  const label = target.host === null ? word("video-play", { title }) : word("video-at", { title, host: target.host });
  return (
    <a
      className="ui-video"
      href={target.href}
      rel={target.host === null ? undefined : "noopener noreferrer nofollow"}
      onClick={
        target.host === null
          ? (event) => {
              event.preventDefault();
              setPlaying(true);
            }
          : undefined
      }
    >
      {poster !== null && <img src={poster} alt="" loading="lazy" decoding="async" />}
      <span className="ui-video__label">
        <span aria-hidden="true">▶</span> {label}
      </span>
    </a>
  );
}
