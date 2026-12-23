import { PageBoundary } from "./PageFailed";
import { Link, router } from "@inertiajs/react";
import { useRef, type ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { useLayout } from "../hooks/useLayout";
import { useShared } from "../hooks/useShared";
import { useTheme, useThemeStyles } from "../hooks/useTheme";
import { cx } from "../lib/cx";
import { messageId } from "../lib/messages";
import { useDocumentLanguage } from "../lib/language";
import { useLogout } from "../lib/session";
import { showsSidebar, wantedStyles } from "../lib/theme";
import type { PageKind, Piece, ThemeProp, ZoneName } from "../types/contract";
import { Button } from "./Button";
import { FlashMessages } from "./FlashMessages";
import { FocusRing } from "./FocusRing";
import { useHydrated } from "./display";
import { LanguageSwitcher } from "./LanguageSwitcher";
import { NavTree } from "./NavTree";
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

/** A zone that has no default content: shown only when the theme has it and pieces are placed. */
function OptionalZone({
  theme,
  all,
  zone,
  site,
  as: Element = "div",
}: {
  theme: ThemeProp;
  all: Placed;
  zone: Exclude<ZoneName, "header" | "navigation" | "footer">;
  site: string;
  as?: "div" | "aside";
}) {
  const t = useT();
  const hydrated = useHydrated();
  const pieces = placed(all, zone)?.filter(showsSomething) ?? [];
  if (!theme.zones.includes(zone) || pieces.length === 0) {
    return null;
  }
  const label = t(ZONE_LABELS[zone]);
  const bare = pieces.map((piece) => unframed(piece, hydrated));
  const frame = cx("zone", bare.every((one) => one !== undefined) && "zone--bar", bare.every((one) => one === "floating") && "zone--floating");
  return Element === "aside" ? (
    <aside className={cx("site-sidebar", frame)} data-zone={zone} aria-label={label}>
      <PieceList pieces={pieces} site={site} logo={theme.logo} />
    </aside>
  ) : (
    <div className={frame} data-zone={zone} role="region" aria-label={label}>
      <PieceList pieces={pieces} site={site} logo={theme.logo} />
    </div>
  );
}

function PreviewNotice({ theme }: { theme: string }) {
  const t = useT();
  return (
    <div className="preview-notice" role="status">
      <p>{t("ui-shell-previewing", { theme })}</p>
      <Button
        onClick={() => {
          router.delete("/admin/themes/preview");
        }}
      >
        {t("ui-shell-end-preview")}
      </Button>
    </div>
  );
}

/**
 * Every public page's frame — home, items, terms, previews, error and account pages — drawn by
 * Corlith's own components from the theme's choices: which zones exist, the arrangement of this
 * kind of page, the pieces placed in each zone. A theme styles it (only inside the themed root,
 * and never on account pages) but supplies no markup and no code.
 */
export function SiteShell({ kind, children }: { kind: PageKind; children: ReactNode }) {
  const t = useT();
  const signOut = useLogout();
  const { site, auth, menu, language } = useShared();
  const theme = useTheme();
  const layout = useLayout();
  // Credential pages too: `lang` and `dir` follow the page's language on client-side visits.
  useDocumentLanguage(language);
  useThemeStyles(wantedStyles(theme, kind));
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
  // Corlith's focus indicator is drawn beside the themed root, never inside it.
  const root = useRef<HTMLDivElement>(null);
  return (
    <>
    <div
      ref={root}
      className={cx("corlith-site", themed && "corlith-themed", ...theme.classes)}
      data-kind={kind}
      data-arrangement={arrangement}
    >
      <a href="#main" className="skip-link">
        {t("ui-shell-skip")}
      </a>
      {theme.preview && theme.id !== null && <PreviewNotice theme={theme.id} />}
      <OptionalZone theme={theme} all={all} zone="announcement" site={site.name} />
      <header className="site-header" data-zone={has("header") ? "header" : undefined}>
        {has("header") &&
          (header === undefined ? <Branding site={site.name} logo={theme.logo} /> : <PieceList pieces={header} site={site.name} logo={theme.logo} />)}
        {has("navigation") && (
          <div className="site-navigation" data-zone="navigation">
            {navigation === undefined ? (
              <NavTree label={t("ui-shell-main-menu")} links={menuLinks(layout?.menus, "main")} className="site-navigation__menu" />
            ) : (
              <PieceList pieces={navigation} site={site.name} logo={theme.logo} />
            )}
          </div>
        )}
        <LanguageSwitcher links={layout?.languages ?? []} />
        {(auth.user !== null || site.account_links !== false) && (
          <nav aria-label={t("ui-shell-account")} className="account-nav">
            {auth.user ? (
              <>
                {menu.length > 0 && <Link href="/admin">{t("ui-shell-administration")}</Link>}
                <Button variant="ghost" {...signOut}>
                  {t("ui-shell-log-out")}
                </Button>
              </>
            ) : (
              kind !== "account" && <Link href="/login">{t("ui-shell-log-in")}</Link>
            )}
          </nav>
        )}
      </header>
      <OptionalZone theme={theme} all={all} zone="feature" site={site.name} />
      <div className="site-body">
        {showsSidebar(arrangement, "sidebar_start") && <OptionalZone theme={theme} all={all} zone="sidebar_start" site={site.name} as="aside" />}
        <main id="main" className={cx("site-main", kind === "account" && "site-main--account")} tabIndex={-1}>
          <FlashMessages />
          <OptionalZone theme={theme} all={all} zone="before_content" site={site.name} />
          <PageBoundary>{children}</PageBoundary>
          <OptionalZone theme={theme} all={all} zone="after_content" site={site.name} />
        </main>
        {showsSidebar(arrangement, "sidebar_end") && <OptionalZone theme={theme} all={all} zone="sidebar_end" site={site.name} as="aside" />}
      </div>
      <footer className="site-footer" data-zone={has("footer") ? "footer" : undefined}>
        {has("footer") && footer !== undefined ? (
          <PieceList pieces={footer} site={site.name} logo={theme.logo} />
        ) : (
          <>
            <NavTree label={t("ui-shell-footer-menu")} links={menuLinks(layout?.menus, "footer")} className="site-footer__menu" />
            <p>{site.name}</p>
          </>
        )}
      </footer>
    </div>
    <FocusRing root={root} />
    </>
  );
}
