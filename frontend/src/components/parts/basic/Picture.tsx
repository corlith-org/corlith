import { useCallback, useState } from "react";
import { useHydrated } from "../../display";
import { cx } from "../../../lib/cx";
import { own } from "../../../lib/own";
import type { FileView } from "../../../types/contract";
import type { ImageNode, PictureOptions } from "./drawing";

/** The width of a page's content (`--content-width`), in rem and in pixels at the usual letter size. */
const CONTENT_REM = 72;

type Size = readonly [number, number];

/** Whether two sizes have the same proportions, but for rounding to whole pixels. */
function alike([width, height]: Size, [otherWidth, otherHeight]: Size): boolean {
  return Math.abs(width * otherHeight - otherWidth * height) <= Math.max(width, height, otherWidth, otherHeight);
}

/**
 * The files a browser may choose from (`srcset`): every rendition with the proportions of the one
 * asked for, and the original when none was asked for. `undefined` when there is no choice.
 */
export function choices(view: FileView, rendition: string | undefined, size: Size): string | undefined {
  const byWidth = new Map<number, string>();
  if (rendition === undefined) {
    byWidth.set(size[0], view.url);
  }
  for (const [name, other] of Object.entries(view.rendition_sizes ?? {})) {
    const url = own(view.renditions, name);
    if (url !== undefined && alike(size, other) && (name === rendition || !byWidth.has(other[0]))) {
      byWidth.set(other[0], url);
    }
  }
  return byWidth.size < 2 ? undefined : [...byWidth].sort(([a], [b]) => a - b).map(([width, url]) => `${url} ${width}w`).join(", ");
}

/** How wide the picture will be shown, as far as the page knows before it is laid out. */
export function room(width: number, { late = false, share = 1, stretches = false }: PictureOptions): string {
  if (!stretches) {
    // Never wider than itself.
    return share === 1 ? `min(${width}px, 100vw)` : `(min-width: 48rem) min(${width}px, ${Math.round(100 * share)}vw), min(${width}px, 100vw)`;
  }
  const guess = `(min-width: ${CONTENT_REM}rem) ${Math.round(CONTENT_REM * share)}rem, 100vw`;
  // A browser that knows `auto` measures a picture loaded late; the others take the guess.
  return late ? `auto, ${guess}` : guess;
}

/** The file `node` asks for, its size where that is known, and the files a browser may choose from instead. */
function source(node: ImageNode, view: FileView, options: PictureOptions) {
  const chosen = node.rendition === undefined ? undefined : own(view.renditions, node.rendition);
  const rendition = chosen === undefined ? undefined : node.rendition;
  const size: Size | undefined =
    rendition !== undefined ? own(view.rendition_sizes ?? {}, rendition) : view.width === null || view.height === null ? undefined : [view.width, view.height];
  const srcSet = size && choices(view, rendition, size);
  return { src: chosen ?? view.url, size, srcSet, sizes: srcSet && room(size[0], options) };
}

/**
 * A picture of the media library. Its width and height are always given where they are known, so
 * the page does not move when it arrives, and the browser is offered a file that fits its screen.
 */
export function Picture({ node, view, className, ...options }: PictureOptions & { node: ImageNode; view: FileView }) {
  const { small } = options;
  return small?.view.image === true ? <TwoPictures node={node} view={view} className={className} {...options} small={small} /> : <OnePicture node={node} view={view} className={className} {...options} />;
}

type OneProps = PictureOptions & { node: ImageNode; view: FileView };

/** `waits`: its place is kept, and no address is there to be fetched yet. */
function OnePicture({ node, view, className, waits = false, ...options }: OneProps & { waits?: boolean }) {
  const { src, size, srcSet, sizes } = source(node, view, options);
  return (
    // `loading` and `sizes` come before the addresses: some browsers start loading at `src`.
    <img
      className={cx("entity-image", className)}
      loading={options.late === true ? "lazy" : undefined}
      fetchPriority={options.urgent === true ? "high" : undefined}
      sizes={sizes}
      srcSet={waits ? undefined : srcSet}
      src={waits ? undefined : src}
      alt={node.alt}
      title={node.title}
      width={size?.[0]}
      height={size?.[1]}
    />
  );
}

/**
 * A picture and the one in its place on small screens. In the server's markup the browser sees
 * both before it fetches either. Where React makes the elements, the picture is made before it is
 * put beside the other, and WebKit has fetched it by then: so it gets its addresses only after.
 */
function TwoPictures({ small, ...props }: OneProps & { small: NonNullable<PictureOptions["small"]> }) {
  const fromServer = !useHydrated();
  const [placed, setPlaced] = useState(fromServer);
  const place = useCallback((element: Element | null) => {
    setPlaced((now) => now || element !== null);
  }, []);
  const other = source(small.node, small.view, props);
  return (
    <picture ref={place} className="part-picture">
      <source media={`(max-width: ${small.max}px)`} sizes={other.sizes} srcSet={other.srcSet ?? other.src} width={other.size?.[0]} height={other.size?.[1]} />
      <OnePicture {...props} waits={!placed} />
    </picture>
  );
}
