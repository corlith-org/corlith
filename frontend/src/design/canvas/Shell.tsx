/**
 * The site round the page, faintly, drawn by the public pages' own components from what a visitor
 * would be sent: the page is judged, and its parts stand, where they will be. Not selectable, not
 * pressed and not read out. The other fields of the item are not drawn. Drawn in the frame.
 */
import { useMemo, type ReactNode } from "react";
import { ItemFacts, ItemHead } from "../../components/ItemHeader";
import { PageAids } from "../../components/PageAids";
import { SignIn, SiteFrame } from "../../components/SiteFrame";
import { RoundContext } from "../../components/parts/live/round";
import { useShared } from "../../hooks/useShared";
import { normaliseTheme } from "../../lib/theme";
import type { DesignEditProps, PageDesign } from "../../types/design";
import { useSite } from "../site/store";
import { PAGE_CLASS } from "./looks";

const FAINT = { className: "canvas-shell", "aria-hidden": true, inert: true } as const;

export function Shell({ canvas, title, field, page, children }: { canvas: DesignEditProps["canvas"]; title: string; field: string; page: PageDesign | undefined; children: ReactNode }) {
  const { site } = useShared();
  const { layout, subtype, owner, owner_url: ownerUrl, created_at: at } = canvas.round;
  const usual = useSite((state) => state.value.to_top);
  const toTop = page?.to_top ?? usual;
  const theme = useMemo(() => normaliseTheme(canvas.theme), [canvas.theme]);
  const round = useMemo(() => ({ layout, logo: theme.logo }), [layout, theme]);
  return (
    <RoundContext value={round}>
    <SiteFrame
      kind="item"
      theme={theme}
      site={site.name}
      layout={layout}
      page={{ frame: page?.frame ?? "theme", look: PAGE_CLASS }}
      account={site.account_links !== false && <SignIn kind="item" />}
      faint={FAINT}
    >
      <article className="entity">
        {page?.hide_title !== true && (
          <ItemHead crumbs={layout.breadcrumbs} title={title} more={FAINT}>
            <ItemFacts subtype={subtype} owner={owner} ownerUrl={ownerUrl} at={at} />
          </ItemHead>
        )}
        <div className="rendered rendered--full">
          <div className={`rendered-field rendered-field--${field}`}>
            <span className="rendered-field__value">{children}</span>
          </div>
        </div>
      </article>
    </SiteFrame>
    <div {...FAINT}>
      <PageAids readingBar={page?.reading_bar === true} toTop={toTop === "none" ? undefined : toTop} />
    </div>
    </RoundContext>
  );
}
