/** A listing on a designed page, given the entries the server found for the viewer: later pages are reached by plain links. */
import { Link } from "@inertiajs/react";
import { useId, useRef, useState, type ReactNode } from "react";
import { useT } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { cx } from "../../../lib/cx";
import { contentLanguageAttributes } from "../../../lib/language";
import { own } from "../../../lib/own";
import type { RenderContext } from "../../../types/contract";
import type { EntryPart, ShownEntry, ShownListing } from "../../../types/design";
import { Time } from "../../display";
import { ListingResults } from "../../ListingResults";
import { RenderedNode, RenderTreeView } from "../../RenderTree";
import { Icon } from "../basic";
import { LESS_MOTION, Switch, useMatches } from "../basic/switch";
import type { Live } from ".";
import { pictureOf } from "./picture";

/** Without a choice of its own, a card shows what makes it one. */
const USUAL: readonly EntryPart[] = ["picture", "title", "text"];

function Entry({ entry, found, shows, dated, areas, share, id, plain = false }: { plain?: boolean; entry: ShownEntry; found: ShownListing; shows: readonly EntryPart[]; dated: boolean; areas: Partial<Record<string, string>>; share: number; id: string }) {
  const t = useT();
  const { language } = useShared();
  const context: RenderContext = found;
  const tree = own(found.displays, entry.id);
  const { picture, rest } = tree === undefined ? { picture: undefined, rest: undefined } : pictureOf(tree);
  const href = own(found.urls, entry.id);
  const titled = shows.includes("title");
  const Title = plain ? "p" : "h2";
  const pieces: Record<EntryPart, () => ReactNode> = {
    picture: () => {
      if (picture === undefined) {
        return null;
      }
      const drawn = <RenderedNode node={picture} context={context} picture={{ className: areas.picture, late: true, share, stretches: true }} />;
      return (
        <div className="part-listing__picture">
          {href === undefined ? (
            drawn
          ) : titled ? (
            // The title says and does the same: one stop for keys, one link read out.
            <Link href={href} tabIndex={-1} aria-hidden="true">
              {drawn}
            </Link>
          ) : (
            <Link href={href} aria-label={entry.title}>
              {drawn}
            </Link>
          )}
        </div>
      );
    },
    title: () => (
      // The part has no heading of its own, so nothing is left out between the page's title and this.
      <Title id={id} className={cx("part-listing__title", areas.title)}>
        {href === undefined ? entry.title : <Link href={href}>{entry.title}</Link>}
      </Title>
    ),
    date: () =>
      entry.datetime === undefined || dated ? null : (
        <p className={cx("part-listing__about", areas.about)}>
          <Time value={entry.datetime} style="date" />
        </p>
      ),
    author: () =>
      entry.author === undefined ? null : (
        <p className={cx("part-listing__about", areas.about)}>{entry.author_url === undefined ? entry.author : <Link href={entry.author_url}>{entry.author}</Link>}</p>
      ),
    text: () =>
      (rest === undefined || rest.items.length === 0) && entry.words === undefined ? null : (
        <div className={cx("part-listing__text", areas.text)}>
          {rest === undefined || rest.items.length === 0 ? <p>{entry.words}</p> : <RenderTreeView tree={rest} context={context} />}
        </div>
      ),
    more: () =>
      href === undefined ? null : (
        <p className="part-listing__more">
          <Link href={href} className={areas.more}>
            {t("parts-read-more")}
            <span className="visually-hidden">: {entry.title}</span>
          </Link>
        </p>
      ),
  };
  return (
    <li className="part-listing__item">
      {dated && entry.datetime !== undefined && (
        <p className={cx("part-listing__when", areas.about)}>
          <Time value={entry.datetime} style="date" />
        </p>
      )}
      <article className={cx("part-listing__entry", areas.entry)} aria-labelledby={titled ? id : undefined} aria-label={titled ? undefined : entry.title} {...contentLanguageAttributes(entry.language, language)}>
        {shows.map((name) => (
          <PieceOf key={name} draw={pieces[name]} />
        ))}
      </article>
    </li>
  );
}

const PieceOf = ({ draw }: { draw: () => ReactNode }) => draw();

function Pages({ found, more, title }: { found: ShownListing; more: boolean; title: string }) {
  const t = useT();
  const { paging, rest } = found;
  const named = <span className="visually-hidden">: {title}</span>;
  return (
    <>
      {paging !== undefined &&
        (more ? (
          <p className="part-listing__pages">
            <Link className="btn btn--secondary" href={paging.next ?? ""} preserveScroll>
              {t("parts-more")}
              {named}
            </Link>
          </p>
        ) : (
          <nav className="pagination part-listing__pages" aria-label={`${t("ui-pagination")}: ${title}`}>
            <ul className="pagination__links">
              {paging.previous !== undefined && (
                <li>
                  <Link className="btn btn--ghost" href={paging.previous} rel="prev">
                    {t("common-previous")}
                  </Link>
                </li>
              )}
              <li aria-current="page" className="pagination__page">
                {paging.of === undefined ? t("ui-pagination-page-only", { page: paging.number }) : t("ui-pagination-page", { page: paging.number, pages: paging.of })}
              </li>
              {paging.next !== undefined && (
                <li>
                  <Link className="btn btn--ghost" href={paging.next} rel="next">
                    {t("common-next")}
                  </Link>
                </li>
              )}
            </ul>
          </nav>
        ))}
      {rest !== undefined && (
        <p className="part-listing__pages">
          <Link href={rest}>
            {t("ui-listing-more")}
            {named}
          </Link>
        </p>
      )}
    </>
  );
}

function Step({ forth, onPress }: { forth: boolean; onPress: () => void }) {
  const t = useT();
  return (
    <button type="button" className="part-tool part-listing__step" aria-label={t(forth ? "parts-entry-next" : "parts-entry-previous")} onClick={onPress}>
      <Icon icon={{ name: forth ? "chevron-right" : "chevron-left" }} />
    </button>
  );
}

/**
 * Entries that move past in one line. A second row of the same, for the eye alone, follows the
 * first so that there is no gap; without scripts, or where less motion is asked for, there is one
 * row, to be scrolled. Its titles are no headings: nothing stands below them. It waits while it is pointed at or used, and has buttons that stop it and go to the entry before and after.
 */
function Ticker({ part, drawing, root, behind }: Live<"listing">) {
  const id = useId();
  const frame = useRef<HTMLDivElement>(null);
  const belt = useRef<HTMLDivElement>(null);
  const less = useMatches(frame, LESS_MOTION);
  const [stopped, setStopped] = useState(false);
  const { found, shows = ["title"] } = part;
  const title = part.look?.label ?? found.listing.title;
  const moves = drawing.canvas === undefined && less === false;
  /** Bring the entry after or before the first one in sight to the beginning of the line, and stop there to be read. */
  const step = (forth: boolean) => {
    const element = belt.current;
    const first = element?.firstElementChild;
    const moving = element?.getAnimations()[0];
    const lasts = moving?.effect?.getComputedTiming().duration;
    if (!first || moving === undefined || typeof lasts !== "number") {
      return;
    }
    const whole = first.getBoundingClientRect();
    const mirrored = first.ownerDocument.defaultView?.getComputedStyle(first).direction === "rtl";
    // Where each entry begins, as a share of the row; one row goes past in the time the movement lasts.
    const begins = Array.from(first.children, (entry) => {
      const { left, right } = entry.getBoundingClientRect();
      return (mirrored ? whole.right - right : left - whole.left) / whole.width;
    });
    const now = ((Number(moving.currentTime ?? 0) / lasts) % 1 + 1) % 1;
    const near = 0.002;
    const to = forth ? (begins.find((at) => at > now + near) ?? 1) : (begins.findLast((at) => at < now - near) ?? (begins.at(-1) ?? 0));
    moving.currentTime = (to % 1) * lasts;
    setStopped(true);
  };
  const row = (copy: boolean) => (
    <ul className="part-listing__row" aria-hidden={copy || undefined} inert={copy}>
      {found.items.map((entry) => (
        <Entry key={entry.id} plain entry={entry} found={found} shows={shows} dated={false} areas={part.look?.areas ?? {}} share={drawing.share / 3} id={`${id}-${entry.id}${copy ? "-copy" : ""}`} />
      ))}
    </ul>
  );
  return (
    <div {...root} ref={frame} role="group" aria-label={title} className={cx(root.className, "part-listing--ticker")}>
      {behind}
      <div id={found.place} className={cx("part-listing__line", moves && "part-listing__line--moves", stopped && "part-listing__line--stopped")}>
        <div ref={belt} className="part-listing__belt">
          {row(false)}
          {moves && row(true)}
        </div>
      </div>
      <div className="part-listing__tools">
        <Step forth={false} onPress={() => { step(false); }} />
        <Switch moves={moves && !stopped} onPress={() => { setStopped(!stopped); }} />
        <Step forth onPress={() => { step(true); }} />
      </div>
      <Pages found={found} more={false} title={title} />
    </div>
  );
}

function Listing({ part, drawing, root, behind }: Live<"listing">) {
  const t = useT();
  const id = useId();
  const { found, layout, across, shows, empty } = part;
  const title = part.look?.label ?? found.listing.title;
  const areas = part.look?.areas ?? {};
  const said = empty ?? found.listing.empty_text;
  const dated = layout === "timeline";
  if (layout === "ticker" && found.items.length > 0) {
    return <Ticker part={part} drawing={drawing} root={root} behind={behind} />;
  }
  let entries: ReactNode;
  if (found.items.length === 0 && found.rest !== undefined) {
    // The page shows no more entries, but there are some.
    entries = <h2 className={cx("part-listing__title", areas.title)}>{title}</h2>;
  } else if (found.items.length === 0) {
    entries = <p className="part-listing__empty">{said === "" ? t("ui-listing-empty") : said}</p>;
  } else if (layout === undefined && shows === undefined) {
    entries = <ListingResults listing={found.listing} items={found.items} displays={found.displays} context={found} level={2} prefix={id} />;
  } else {
    const Entries = dated ? "ol" : "ul";
    entries = (
      <Entries className={cx("part-listing__entries", `part-listing__entries--${layout ?? "list"}`, layout === "cards" && `part-across-${across ?? 3}`)}>
        {found.items.map((entry) => (
          <Entry key={entry.id} entry={entry} found={found} shows={shows ?? USUAL} dated={dated} areas={areas} share={layout === "cards" ? drawing.share / (across ?? 3) : drawing.share} id={`${id}-${entry.id}`} />
        ))}
      </Entries>
    );
  }
  return (
    <div {...root} role="group" aria-label={title}>
      {behind}
      <div id={found.place} className="part-listing__found">
        {entries}
        <Pages found={found} more={part.pages === "more"} title={title} />
      </div>
    </div>
  );
}

export const parts = { listing: Listing };
