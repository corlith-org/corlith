import type { AnchorHTMLAttributes } from "react";
import { useLayout } from "../hooks/useLayout";

function originOf(url: string | undefined): string | null {
  try {
    return url === undefined ? null : new URL(url).origin;
  } catch {
    return null;
  }
}

/**
 * A link by its full address. One that leaves the site tells search engines not to follow it, and
 * that a visitor wrote it (`byVisitor`); the site's own address in full is the site.
 */
export function Away({ href, byVisitor = false, children, ...rest }: Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href" | "rel"> & { href: string; byVisitor?: boolean }) {
  const site = originOf(useLayout()?.canonical_url);
  const leaves = site === null || originOf(href) !== site;
  return (
    <a {...rest} href={href} rel={leaves ? `noopener noreferrer nofollow${byVisitor ? " ugc" : ""}` : "noopener noreferrer"}>
      {children}
    </a>
  );
}
