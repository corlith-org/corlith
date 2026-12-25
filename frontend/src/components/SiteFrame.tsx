import { Link } from "@inertiajs/react";
import type { HTMLAttributes, ReactNode, Ref } from "react";
import { useT } from "../hooks/useMessages";
import { cx } from "../lib/cx";
import { messageId } from "../lib/messages";
import { showsSidebar, type PageFrame } from "../lib/theme";
import type { Layout, PageKind, Piece, ThemeProp, ZoneName } from "../types/contract";
import { LanguageSwitcher } from "./LanguageSwitcher";
import { NavTree } from "./NavTree";
import { useHydrated } from "./display";
import { PageBoundary } from "./PageFailed";
import { Branding, menuLinks, PieceList, showsSomething, unframed } from "./Pieces";

/** The message ids of the zones that have a name of their own. */
const ZONE_LABELS = {
  announcement: messageId("ui-shell-zone-announcement"),
  feature: messageId("ui-shell-zone-feature"),
  before_content: messageId("ui-shell-zone-before-content"),
  after_content: messageId("ui-shell-zone-after-content"),
  sidebar_start: messageId("ui-shell-zone-sidebar-start"),
  sidebar_end: messageId("ui-shell-zone-sidebar-end"),
} satisfies Partial<Record<ZoneName, string>>;

type Placed = Partial<Record<ZoneName, Piece[]>> | undefined;

/** The pieces placed in `zone`, or `undefined` when nothing is (the zone shows its default). */
function placed(pieces: Placed, zone: ZoneName): readonly Piece[] | undefined {
  return pieces !== undefined && Object.hasOwn(pieces, zone) ? pieces[zone] : undefined;
}

/** How the designer's canvas marks what is round the page: seen, and neither pressed nor read out. */
type Faint = Pick<HTMLAttributes<HTMLElement>, "className" | "aria-hidden" | "inert">;

/** A zone that has no default content: shown only when the theme has it and pieces are placed. */
function OptionalZone({
  theme,
  all,
  zone,
  site,
  as: Element = "div",
  faint,
}: {
  theme: ThemeProp;
  all: Placed;
  zone: Exclude<ZoneName, "header" | "navigation" | "footer">;
  site: string;
  as?: "div" | "aside";
  faint: Faint | undefined;
}) {
  const t = useT();
  const hydrated = useHydrated();
  const pieces = placed(all, zone)?.filter(showsSomething) ?? [];
  if (!theme.zones.includes(zone) || pieces.length === 0) {
    return null;
  }
  const label = t(ZONE_LABELS[zone]);
  const bare = pieces.map((piece) => unframed(piece, hydrated));
  const frame = cx("zone", bare.every((one) => one !== undefined) && "zone--bar", bare.every((one) => one === "floating") && "zone--floating", faint?.className);
  return Element === "aside" ? (
    <aside {...faint} className={cx("site-sidebar", frame)} data-zone={zone} aria-label={label}>
      <PieceList pieces={pieces} site={site} logo={theme.logo} />
    </aside>
  ) : (
    <div {...faint} className={frame} data-zone={zone} role="region" aria-label={label}>
      <PieceList pieces={pieces} site={site} logo={theme.logo} />
    </div>
  );
}

export interface SiteFrameProps {
  kind: PageKind;
  theme: ThemeProp;
  site: string;
  layout: Layout | undefined;
  /** What the page's own design says of the page. */
  page: Pick<PageFrame, "frame" | "look">;
  /** The way to the account, at the end of the header; `null` where the site shows none. */
  account: ReactNode;
  /** Before everything: the way past it for keys, notices. */
  before?: ReactNode;
  /** Over the page, inside its `main`. */
  notices?: ReactNode;
  root?: Ref<HTMLDivElement>;
  /** On the canvas alone. The page itself is no `main` there: the editor's page has one. */
  faint?: Faint;
  children: ReactNode;
}

/** The way to signing in, as a visitor has it. */
export function SignIn({ kind }: { kind: PageKind }) {
  const t = useT();
  return (
    <nav aria-label={t("ui-shell-account")} className="account-nav">
      {kind !== "account" && <Link href="/login">{t("ui-shell-log-in")}</Link>}
    </nav>
  );
}

/**
 * What is round a public page, drawn from what it is given: the site draws its pages in it
 * (`SiteShell`), and the designer's canvas the page that is designed.
 */
export function SiteFrame({ kind, theme, site, layout, page: { frame, look }, account, before, notices, root, faint, children }: SiteFrameProps) {
  const t = useT();
  const alone = frame === "blank";
  const arrangement = theme.arrangements[kind];
  // The theme's own stylesheets apply only inside this class, which pages that take
  // credentials never carry.
  const themed = theme.id !== null && kind !== "account";
  const has = (zone: ZoneName) => theme.zones.includes(zone);
  // Public pages send their pieces in `layout`; sign-in and error pages with the theme.
  const all: Placed = layout?.zones ?? theme.pieces;
  const header = placed(all, "header");
  const navigation = placed(all, "navigation");
  const footer = placed(all, "footer");
  const Main = faint === undefined ? "main" : "div";
  const inMain = (
    <>
      {!alone && <OptionalZone theme={theme} all={all} zone="before_content" site={site} faint={faint} />}
      <PageBoundary>{children}</PageBoundary>
      {!alone && <OptionalZone theme={theme} all={all} zone="after_content" site={site} faint={faint} />}
    </>
  );
  return (
    <div
      ref={root}
      className={cx("corlith-site", themed && "corlith-themed", ...theme.classes)}
      data-kind={kind}
      data-arrangement={arrangement}
    >
      {before}
      {!alone && (
        <>
          <OptionalZone theme={theme} all={all} zone="announcement" site={site} faint={faint} />
          <header {...faint} className={cx("site-header", faint?.className)} data-zone={has("header") ? "header" : undefined}>
            {has("header") &&
              (header === undefined ? <Branding site={site} logo={theme.logo} /> : <PieceList pieces={header} site={site} logo={theme.logo} />)}
            {has("navigation") && (
              <div className="site-navigation" data-zone="navigation">
                {navigation === undefined ? (
                  <NavTree label={t("ui-shell-main-menu")} links={menuLinks(layout?.menus, "main")} className="site-navigation__menu" />
                ) : (
                  <PieceList pieces={navigation} site={site} logo={theme.logo} />
                )}
              </div>
            )}
            <LanguageSwitcher links={layout?.languages ?? []} />
            {account}
          </header>
          <OptionalZone theme={theme} all={all} zone="feature" site={site} faint={faint} />
        </>
      )}
      <div className={cx("site-body", frame !== "theme" && "site-body--full")}>
        {frame === "theme" && showsSidebar(arrangement, "sidebar_start") && <OptionalZone theme={theme} all={all} zone="sidebar_start" site={site} as="aside" faint={faint} />}
        <Main id="main" className={cx("site-main", kind === "account" && "site-main--account")} tabIndex={faint === undefined ? -1 : undefined}>
          {notices}
          {/* The page's own look is not the messages': it could hide or cover them. */}
          {look === undefined ? inMain : <div className={cx("site-page", look)}>{inMain}</div>}
        </Main>
        {frame === "theme" && showsSidebar(arrangement, "sidebar_end") && <OptionalZone theme={theme} all={all} zone="sidebar_end" site={site} as="aside" faint={faint} />}
      </div>
      {!alone && (
        <footer {...faint} className={cx("site-footer", faint?.className)} data-zone={has("footer") ? "footer" : undefined}>
          {has("footer") && footer !== undefined ? (
            <PieceList pieces={footer} site={site} logo={theme.logo} />
          ) : (
            <>
              <NavTree label={t("ui-shell-footer-menu")} links={menuLinks(layout?.menus, "footer")} className="site-footer__menu" />
              <p>{site}</p>
            </>
          )}
        </footer>
      )}
    </div>
  );
}
