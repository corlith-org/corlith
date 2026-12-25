/**
 * The parts of a designed page that show what the site holds, given what the server filled in for
 * the viewer (`corlith_kernel::design::live`); listings are in `listing.tsx`. Complete without
 * scripts: menus fold.
 */
import { Link } from "@inertiajs/react";
import { Suspense, useId, type FocusEvent, type KeyboardEvent } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { onScreen } from "../../../lib/screens";
import type { NavLink, RenderContext, RenderTree } from "../../../types/contract";
import type { ShownLive, ShownTerm } from "../../../types/design";
import type { UiDocument } from "../../../types/ui-document";
import { PluginPart } from "../../CompositionView";
import { Time } from "../../display";
import { menuLinks } from "../../Pieces";
import { countedAs } from "../../PluginDocument";
import { RenderedNode, RenderTreeView } from "../../RenderTree";
import { SearchForm } from "../../SearchForm";
import { Icon, LinkTo, type PartProps } from "../basic";
import { documents, useChunk } from "../basic/chunk";
import { pictureOf } from "./picture";
import { useRound } from "./round";

export type Live<Name extends ShownLive["part"]> = PartProps<Extract<ShownLive, { part: Name }> & { look?: PartLook }>;
type PartLook = { label?: string; areas?: Partial<Record<string, string>> };

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function MenuLink({ link, className }: { link: NavLink; className?: string }) {
  return link.external ? (
    <a href={link.href} className={className} rel="noopener noreferrer">
      {link.title}
    </a>
  ) : (
    <Link href={link.href} className={className} aria-current={link.active ? "page" : link.in_trail ? "true" : undefined}>
      {link.title}
    </Link>
  );
}

/** Escape and leaving it with the keyboard close what opened over the page; without scripts its button does. */
const closing = {
  onKeyDown: (event: KeyboardEvent<HTMLDetailsElement>) => {
    if (event.key === "Escape" && event.currentTarget.open) {
      event.stopPropagation();
      event.currentTarget.open = false;
      event.currentTarget.querySelector("summary")?.focus();
    }
  },
  onBlur: (event: FocusEvent<HTMLDetailsElement>) => {
    if (event.relatedTarget !== null && !event.currentTarget.contains(event.relatedTarget)) {
      event.currentTarget.open = false;
    }
  },
};

/** `opens`: links below others are behind a button beside them, not under them. */
function MenuList({ links, className, look, opens }: { links: readonly NavLink[]; className?: string; look?: string; opens: boolean }) {
  const t = useT();
  return (
    <ul className={cx("part-menu__list", className)}>
      {links.map((link) => (
        <li key={link.id}>
          <MenuLink link={link} className={cx("part-menu__link", look)} />
          {link.children.length > 0 &&
            (opens ? (
              <details className="part-menu__below" {...closing}>
                <summary aria-label={t("parts-menu-below", { title: link.title })}>
                  <Icon icon={{ name: "chevron-down" }} />
                </summary>
                <MenuList links={link.children} look={look} opens={false} />
              </details>
            ) : (
              <MenuList links={link.children} look={look} opens={false} />
            ))}
        </li>
      ))}
    </ul>
  );
}

function Menu({ part, root, behind }: Live<"menu">) {
  const t = useT();
  const { layout } = useRound();
  const links = menuLinks(layout?.menus, part.menu);
  if (links.length === 0) {
    return null;
  }
  const down = part.down === true;
  const look = part.look?.areas?.link;
  return (
    <nav
      {...root}
      className={cx(root.className, !down && "part-menu--across", part.marked !== undefined && `part-menu--${part.marked}`, part.button_on !== undefined && onScreen("part-menu", part.button_on))}
      aria-label={part.look?.label ?? part.label}
    >
      {behind}
      <MenuList links={links} className="part-menu__links" look={look} opens={!down} />
      {part.button_on !== undefined && (
        // The same links again, behind a button: the site's sheet shows one or the other by the
        // width of the window, so neither needs a script, and what is not shown is not read out.
        <details className="part-menu__fold" {...closing}>
          <summary className={part.look?.areas?.button}>
            <Icon icon={{ name: "menu" }} />
            {t("parts-menu")}
          </summary>
          <MenuList links={links} look={look} opens={false} />
        </details>
      )}
    </nav>
  );
}

function TermList({ terms, look }: { terms: readonly ShownTerm[]; look: string | undefined }) {
  const t = useT();
  return (
    <ul className="part-terms__list">
      {terms.map((term) => (
        <li key={term.href}>
          <Link href={term.href} className={look}>
            {term.title}
            {term.count !== undefined && (
              <>
                {" "}
                <span aria-hidden="true">({term.count})</span>
                <span className="visually-hidden">{t("parts-term-count", { count: term.count })}</span>
              </>
            )}
          </Link>
          {term.terms !== undefined && <TermList terms={term.terms} look={look} />}
        </li>
      ))}
    </ul>
  );
}

function Search({ part, root, behind }: Live<"search">) {
  const t = useT();
  const id = useId();
  const label = part.look?.label ?? part.label ?? t("ui-search-site");
  const form = <SearchForm action={part.action} idPrefix={id} label={label} field={part.label} classes={{ field: part.look?.areas?.field, button: part.look?.areas?.button }} />;
  return (
    <div {...root}>
      {behind}
      {part.behind_icon === true ? (
        <details className="part-search__fold" {...closing}>
          <summary aria-label={label}>
            <Icon icon={{ name: "search" }} />
          </summary>
          {form}
        </details>
      ) : (
        form
      )}
    </div>
  );
}

function Trail({ part, root, behind }: Live<"trail">) {
  const t = useT();
  const crumbs = useRound().layout?.breadcrumbs ?? [];
  if (crumbs.length < 2) {
    return null;
  }
  return (
    <nav {...root} aria-label={part.look?.label ?? t("ui-breadcrumb")}>
      {behind}
      <ol className={cx("part-trail__list", part.between === undefined && "part-trail__list--strokes")}>
        {crumbs.map(({ title, href }, index) => (
          <li key={`${index}-${title}`}>
            {index === 0 && part.icon !== undefined && <Icon icon={part.icon} />}
            {index > 0 && part.between !== undefined && <Icon icon={part.between} />}
            {index === crumbs.length - 1 || href === null ? (
              <span aria-current={index === crumbs.length - 1 ? "page" : undefined}>{title}</span>
            ) : (
              <Link href={href} className={part.look?.areas?.link}>
                {title}
              </Link>
            )}
          </li>
        ))}
      </ol>
    </nav>
  );
}

function Site({ part, root, behind }: Live<"site">) {
  const { logo } = useRound();
  const shown = part.shows === "logo" && logo !== null ? <img className={cx("part-site__logo", part.look?.areas?.picture)} src={logo.url} alt={part.text} width={logo.width ?? undefined} height={logo.height ?? undefined} /> : part.text;
  return (
    <div {...root} role={part.look?.label === undefined ? undefined : "group"} aria-label={part.look?.label}>
      {behind}
      {part.link === undefined ? shown : <LinkTo link={part.link}>{shown}</LinkTo>}
    </div>
  );
}

function FieldOf({ found, picture: look, share }: { found: RenderContext & { display: RenderTree }; picture: string | undefined; share: number }) {
  const { picture, rest } = pictureOf(found.display);
  return (
    <>
      {picture !== undefined && <RenderedNode node={picture} context={found} picture={{ className: look, late: true, share, stretches: true }} />}
      <RenderTreeView tree={rest} context={found} />
    </>
  );
}

function Item({ part, drawing, root, behind }: Live<"item">) {
  const { level, text, found, datetime } = part;
  const words = part.link === undefined ? text : <LinkTo link={part.link}>{text}</LinkTo>;
  const Tag = level === undefined ? undefined : HEADINGS[level - 1];
  return (
    <div {...root}>
      {behind}
      {text !== undefined && (Tag === undefined ? <p>{words}</p> : <Tag className="composition__heading">{words}</Tag>)}
      {datetime !== undefined && (
        <p>
          <Time value={datetime} style="date" />
        </p>
      )}
      {found !== undefined && <FieldOf found={found} picture={part.look?.areas?.picture} share={drawing.share} />}
    </div>
  );
}

function PieceDocument({ plugin, document }: { plugin: string; document: UiDocument }) {
  const { UiDocumentView } = useChunk(documents);
  return <UiDocumentView pluginId={plugin} document={document} />;
}

const Terms = ({ part, root, behind }: Live<"terms">) => (
  <div {...root}>
    {behind}
    <TermList terms={part.terms} look={part.look?.areas?.link} />
  </div>
);

const Piece = ({ part, root, behind }: Live<"piece">) => (
  <div {...root} data-counted={countedAs(part)}>
    {behind}
    {/* In content without a design, what it shows comes beside the content. */}
    {"key" in part && typeof part.key === "string" && <PluginPart pieceKey={part.key} />}
    {part.document !== undefined && (
      <Suspense fallback={null}>
        <PieceDocument plugin={part.plugin} document={part.document} />
      </Suspense>
    )}
    {part.items !== undefined && (
      <ul>
        {part.items.map(({ text, href }, index) => (
          <li key={index}>{href === null ? text : <LinkTo link={{ href }}>{text}</LinkTo>}</li>
        ))}
      </ul>
    )}
  </div>
);

/** The live parts but listings. */
export const parts = { menu: Menu, terms: Terms, search: Search, trail: Trail, site: Site, item: Item, piece: Piece };
