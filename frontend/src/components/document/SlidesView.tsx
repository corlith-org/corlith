import type { ReactNode } from "react";
import { cx } from "../../lib/cx";
import { Carousel } from "../parts/active/Carousel";
import { useDocument, useWord } from "./context";
import { Picture } from "./Picture";
import { destination, isRecord, number, records, text, whole, type Untrusted } from "./values";

const PLACES = ["top_left", "top", "top_right", "left", "centre", "right", "bottom_left", "bottom", "bottom_right"] as const;
const place = (value: unknown, otherwise: string): string => PLACES.find((known) => known === value) ?? otherwise;

/** The slides of a package, in the Page Designer's row of slides. Where no scripts run they are scrolled. */
export function SlidesView({ node, draw }: { node: Untrusted; draw: (nodes: unknown) => ReactNode }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const slides = records(node.slides).slice(0, 200);
  const total = slides.length;
  const seconds = number(node.autoplay_seconds);
  const pictures = node.thumbnails === true;
  const placeOf = (index: number) => word("slides-place", { number: index + 1, total });
  const slide = (index: number) => {
    const { picture, href, layers } = slides[index] ?? {};
    const target = href === undefined ? null : destination(pluginId, href);
    const shown = <Picture picture={picture} eager={index === 0} />;
    return (
      <div className="ui-slide">
        {target === null ? (
          shown
        ) : (
          <a className="ui-slide__link" href={target.href} aria-label={(isRecord(picture) && text(picture.alt)) || placeOf(index)}>
            {shown}
          </a>
        )}
        {records(layers).map((layer, at) => {
          const wide = place(layer.place, "centre");
          return (
            <div key={at} className={`ui-layer ui-layer--${wide} ui-layer--narrow-${place(layer.narrow, wide)}`}>
              {draw(layer.children)}
            </div>
          );
        })}
      </div>
    );
  };
  return total === 0 ? null : (
    <Carousel
      root={{ className: cx("ui-parts part-carousel ui-slides", node.transition === "fade" && "ui-slides--fade", node.full_width === true && "ui-slides--full", node.words_below === true && "ui-slides--below") }}
      label={text(node.label)}
      total={total}
      nameOf={placeOf}
      slide={slide}
      across={whole(node.across ?? 1, 1, 6)}
      loops={node.stops !== true}
      every={seconds === undefined ? undefined : (index) => whole(slides[index]?.seconds ?? seconds, 2, 60) * 1000}
      arrows
      dots
      dot={pictures ? (index) => (isRecord(slides[index]?.picture) ? <Picture picture={{ ...slides[index].picture, alt: "" }} /> : index + 1) : undefined}
      smooth={node.transition === "slide"}
    />
  );
}
