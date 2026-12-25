/**
 * Parts with parts inside that open or slide: tabs and slides (panels are in `accordion.tsx`; a
 * box with two sides, a panel at the side and a hint in `asides.tsx`). The server draws them as the browser does, so nothing on the page
 * moves when scripts come. Where none run, `scripting: none` in the stylesheet shows all there is.
 *
 * On the designer's canvas a press is the editor's: `data-opens` tells it which list of parts to
 * show (`OnCanvas.opened`), and nothing turns, opens or plays by itself.
 */
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { onScreen } from "../../../lib/screens";
import { useHydrated } from "../../display";
import { Carousel } from "./Carousel";
import { type Of, type PartProps } from "../basic";
import { opens, queryOf, Title, useMatches } from "../basic/switch";

const isMirrored = (element: Element) => element.ownerDocument.defaultView?.getComputedStyle(element).direction === "rtl";

// Tabs ---------------------------------------------------------------------------------------

function Tabs({ part, drawing, root, behind }: PartProps<Of<"tabs">>) {
  const id = useId();
  const live = useHydrated();
  const frame = useRef<HTMLDivElement>(null);
  const [pressed, setPressed] = useState(0);
  const { canvas } = drawing;
  const { items, folds_on: folds, look } = part;
  // `not all` holds nowhere.
  const folded = useMatches(frame, folds === undefined ? "not all" : queryOf(folds)) === true;
  const wanted = Math.min(canvas === undefined ? pressed : (canvas.opened ?? 0), items.length - 1);
  // Folded, all may be closed; beside one another one is always open.
  const now = folded ? wanted : Math.max(0, wanted);

  useEffect(() => {
    // An address that leads to something in a panel opens it.
    const element = frame.current;
    const view = element?.ownerDocument.defaultView;
    if (!element || !view) {
      return;
    }
    const reveal = () => {
      const name = view.location.hash.slice(1);
      const target = name === "" ? null : element.ownerDocument.getElementById(name);
      const at = target === null ? -1 : Array.from(element.querySelectorAll(":scope > .part-tabs__item")).findIndex((item) => item.contains(target));
      if (at >= 0) {
        setPressed(at);
        view.requestAnimationFrame(() => target?.scrollIntoView());
      }
    };
    reveal();
    view.addEventListener("hashchange", reveal);
    return () => {
      view.removeEventListener("hashchange", reveal);
    };
  }, []);

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    const upright = part.at_side === true || part.ring === true;
    const forth = upright && event.key === "ArrowDown";
    const back = upright && event.key === "ArrowUp";
    const across = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    const step = forth ? 1 : back ? -1 : isMirrored(event.currentTarget) ? -across : across;
    const next = step !== 0 ? (now + step + items.length) % items.length : event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : null;
    if (next !== null) {
      event.preventDefault();
      setPressed(next);
      event.currentTarget.querySelectorAll<HTMLElement>("[role=tab]")[next]?.focus();
    } else if (event.key === " ") {
      // They are links until scripts come, and a link does not answer to it.
      event.preventDefault();
      (event.target as HTMLElement).click();
    }
  };
  return (
    <div {...root} ref={frame} className={cx(root.className, part.at_side && "part-tabs--side", part.ring && "part-tabs--ring", live && "part-tabs--live", folds !== undefined && onScreen("part-tabs", folds.on))}>
      {behind}
      <div role="tablist" tabIndex={-1} aria-label={part.label} aria-orientation={part.at_side === true ? "vertical" : undefined} className={cx("part-tabs__titles", look?.areas?.titles)} onKeyDown={onKeyDown}>
        {items.map((item, index) => (
          <a
            key={index}
            id={`${id}title${index}`}
            href={`#${id}panel${index}`}
            role="tab"
            aria-selected={index === now}
            aria-controls={`${id}panel${index}`}
            tabIndex={index === now ? 0 : -1}
            className={cx("part-tabs__title", look?.areas?.title)}
            {...opens(drawing, index)}
            onClick={(event) => {
              event.preventDefault();
              setPressed(index);
            }}
          >
            <Title item={item} />
          </a>
        ))}
      </div>
      {items.map((item, index) => {
        const open = index === now;
        const title = cx("part-tabs__title part-tabs__fold", look?.areas?.title);
        return (
          <div key={index} className={cx("part-tabs__item", open && "part-tabs__item--open")}>
            {live ? (
              <button
                type="button"
                className={title}
                aria-expanded={open}
                aria-controls={`${id}panel${index}`}
                {...opens(drawing, open ? -1 : index)}
                onClick={() => {
                  setPressed(open ? -1 : index);
                }}
              >
                <Title item={item} />
              </button>
            ) : (
              <p className={title}>
                <Title item={item} />
              </p>
            )}
            <div id={`${id}panel${index}`} role={folded ? "group" : "tabpanel"} aria-labelledby={`${id}title${index}`} tabIndex={folded ? undefined : 0} className={cx("part-tabs__panel", look?.areas?.panel)}>
              {drawing.parts(item.parts)}
            </div>
          </div>
        );
      })}
    </div>
  );
}

// Slides -------------------------------------------------------------------------------------

function Slides({ part, drawing, root, behind }: PartProps<Of<"slides">>) {
  const t = useT();
  const { items, look } = part;
  return (
    <Carousel
      root={root}
      behind={behind}
      label={part.label}
      total={items.length}
      nameOf={(index) => t("parts-slide-at", { at: index + 1, total: items.length, title: items[index]?.title ?? "" })}
      slide={(index) => drawing.parts(items[index]?.parts ?? [])}
      across={part.across}
      acrossOn={part.across_on}
      loops={part.loop === true}
      every={part.plays_every}
      arrows={part.arrows === true}
      dots={part.dots === true}
      areas={look?.areas}
      canvas={drawing.canvas === undefined ? undefined : { opened: drawing.canvas.opened }}
    />
  );
}

export const parts = { tabs: Tabs, slides: Slides };
