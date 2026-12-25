import type { HTMLAttributes, ReactNode } from "react";
import { usePageStyles } from "../hooks/useTheme";
import { cx } from "../lib/cx";
import { pageFrame } from "../lib/theme";
import type { Breadcrumb } from "../types/contract";
import { useT } from "../hooks/useMessages";
import { Breadcrumbs } from "./Breadcrumbs";
import { Time } from "./display";

interface Head {
  crumbs: readonly Breadcrumb[];
  title: string;
  children: ReactNode;
}

/** The way to an item, its title and what is known of it. `more`: attributes of the canvas's own. */
export function ItemHead({ crumbs, title, more, children }: Head & { more?: Pick<HTMLAttributes<HTMLElement>, "className" | "aria-hidden" | "inert"> }) {
  return (
    <>
      <Breadcrumbs crumbs={crumbs} more={more} />
      <header {...more} className={cx("entity__header", more?.className)}>
        <h1>{title}</h1>
        {children !== false && <p className="teaser__meta">{children}</p>}
      </header>
    </>
  );
}

/** {@link ItemHead} of a public page; nothing when its design hides the title. */
export function ItemHeader(props: Head) {
  return pageFrame("item", usePageStyles()).hideTitle ? null : <ItemHead {...props} />;
}

/** What a public page says of its item: its type, who it is by and when it was made. */
export function ItemFacts({ subtype, owner, ownerUrl, at }: { subtype: string; owner: string | null; ownerUrl: string | undefined; at: string }) {
  const t = useT();
  return (
    <>
      {subtype}
      {owner !== null && <> · {ownerUrl === undefined ? t("site-by", { owner }) : <a href={ownerUrl}>{t("site-by", { owner })}</a>}</>} · <Time value={at} />
    </>
  );
}
