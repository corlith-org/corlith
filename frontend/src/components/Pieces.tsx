import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import { contentLanguageAttributes } from "../lib/language";
import { Away } from "./Away";
import { safeExternalUrl } from "../lib/url";
import type { ContentPiece, ListingPiece, NavLink, Piece, ThemeLogo } from "../types/contract";
import { useHydrated } from "./display";
import { ListingResults } from "./ListingResults";
import { NavTree } from "./NavTree";
import { late } from "./parts/basic/late";
import { countedAs, PluginDocument } from "./PluginDocument";
import { RenderTreeView } from "./RenderTree";
import { SearchForm } from "./SearchForm";

/**
 * A piece that needs no panel: one of bars alone brings its own ground, and one that floats has
 * left its place (with scripts; without them it stands there like any other).
 */
export function unframed(piece: Piece, hydrated: boolean): "bar" | "floating" | undefined {
  const body = piece.kind === "plugin" && piece.title === null ? (piece.document?.body ?? []) : [];
  const only = (type: string) => body.length > 0 && body.every((node) => node.type === type);
  if (only("bar")) {
    return "bar";
  }
  return hydrated && only("floating") ? "floating" : undefined;
}

/** Whether there is anything of a piece to see: a plugin may have nothing to say on a page. */
export function showsSomething(piece: Piece): boolean {
  return piece.kind !== "plugin" || piece.title !== null || (piece.document?.body ?? piece.items ?? []).length > 0;
}

/** The site's name and logo, linking home. */
export function Branding({ site, logo, showLogo = true }: { site: string; logo: ThemeLogo | null; showLogo?: boolean }) {
  return (
    <div className="site-branding">
      <Link href="/" className="site-branding__link">
        {showLogo && logo !== null && (
          <img
            className="site-branding__logo"
            src={logo.url}
            alt=""
            width={logo.width ?? undefined}
            height={logo.height ?? undefined}
          />
        )}
        <span className="site-branding__name">{site}</span>
      </Link>
    </div>
  );
}

/** A link a piece offers: this site's paths through Inertia, other sites only when http(s). */
function PieceLink({ href, children }: { href: string; children: ReactNode }) {
  if (href.startsWith("/") && !href.startsWith("//")) {
    return <Link href={href}>{children}</Link>;
  }
  const external = safeExternalUrl(href);
  return external === null ? <>{children}</> : <Away href={external}>{children}</Away>;
}

function Titled({ piece, children, label }: { piece: Piece; children: ReactNode; label?: string }) {
  const headingId = `piece-${piece.id}`;
  const bare = unframed(piece, useHydrated());
  return (
    <section className={bare === undefined ? "piece" : `piece piece--${bare}`} data-piece={piece.kind} data-counted={piece.kind === "plugin" ? countedAs(piece) : undefined} aria-labelledby={piece.title === null ? undefined : headingId} aria-label={piece.title === null ? label : undefined}>
      {piece.title !== null && (
        <h2 className="piece-title" id={headingId}>
          {piece.title}
        </h2>
      )}
      {children}
    </section>
  );
}

/** A custom content piece: its item's render tree, marked with the item's language when it is
 * not the page's (a fallback version). */
function ContentView({ piece }: { piece: ContentPiece }) {
  const { language } = useShared();
  return (
    <Titled piece={piece} label={piece.item.title}>
      <div className="piece-content" {...contentLanguageAttributes(piece.item.language, language)}>
        <RenderTreeView tree={piece.display} context={{ markup: piece.markup, media: piece.media, urls: piece.urls }} />
      </div>
    </Titled>
  );
}

/** A listing's first results, shown as its page shows them, with a link to the rest. */
function ListingView({ piece }: { piece: ListingPiece }) {
  const t = useT();
  const path = piece.listing.path;
  // Fetched before a page with groups is drawn (`partsOf`).
  const Groups = late.groups?.ListingGroups;
  return (
    <Titled piece={piece} label={piece.listing.title}>
      {piece.groups === undefined || piece.groups === null ? (
        <ListingResults
          listing={piece.listing}
          items={piece.items}
          displays={piece.displays}
          context={{ markup: piece.markup, media: piece.media, urls: piece.urls }}
          level={3}
        />
      ) : (
        Groups && <Groups listing={piece.listing} groups={piece.groups} base={path} level={3} />
      )}
      {piece.more && path !== null && (
        <p className="piece-more">
          <Link href={path}>
            {t("ui-listing-more")}
            <span className="visually-hidden">: {piece.listing.title}</span>
          </Link>
        </p>
      )}
    </Titled>
  );
}

/**
 * One placed piece, by kind: a fixed set of components. Every text is text (React escapes it);
 * links go through {@link PieceLink}; an item's content only through its render tree.
 */
export function PieceView({ piece, site, logo }: { piece: Piece; site: string; logo: ThemeLogo | null }): ReactNode {
  const t = useT();
  switch (piece.kind) {
    case "branding":
      return <Branding site={site} logo={logo} showLogo={piece.show_logo} />;
    case "menu":
      return <NavTree label={piece.title ?? piece.menu} links={piece.links} className="piece piece--menu" />;
    case "text":
      return (
        <Titled piece={piece}>
          <p className="prewrap">{piece.text}</p>
        </Titled>
      );
    case "content":
      return <ContentView piece={piece} />;
    case "terms":
      return (
        <Titled piece={piece} label={piece.title ?? undefined}>
          <ul className="piece-list">
            {piece.terms.map((term) => (
              <li key={term.id}>
                <PieceLink href={term.href}>{term.title}</PieceLink>
              </li>
            ))}
          </ul>
        </Titled>
      );
    case "listing":
      return <ListingView piece={piece} />;
    case "search":
      return (
        <Titled piece={piece} label={t("ui-search-site")}>
          <SearchForm action={piece.action} idPrefix={`piece-${piece.id}`} />
        </Titled>
      );
    case "plugin":
      if (piece.document !== undefined) {
        return (
          <Titled piece={piece}>
            <PluginDocument pluginId={piece.plugin} document={piece.document} level={piece.title === null ? 2 : 3} />
          </Titled>
        );
      }
      return (
        <Titled piece={piece}>
          <ul className="piece-list">
            {(piece.items ?? []).map((item, index) => (
              <li key={`${item.text}-${String(index)}`}>{item.href === null ? item.text : <PieceLink href={item.href}>{item.text}</PieceLink>}</li>
            ))}
          </ul>
        </Titled>
      );
    default:
      return null;
  }
}

/** The pieces of a zone, in order. */
export function PieceList({ pieces, site, logo }: { pieces: readonly Piece[]; site: string; logo: ThemeLogo | null }) {
  return (
    <>
      {pieces.filter(showsSomething).map((piece) => (
        <PieceView key={piece.id} piece={piece} site={site} logo={logo} />
      ))}
    </>
  );
}

/** The links of menu `name` of the layout, or none. */
export function menuLinks(menus: Record<string, NavLink[]> | undefined, name: string): NavLink[] {
  return (menus !== undefined && Object.hasOwn(menus, name) ? menus[name] : undefined) ?? [];
}
