import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { Away } from "../Away";
import { useDocument } from "./context";
import { destination } from "./values";

/** A link of the plugin. One that may not be followed is shown as its text. */
export function PluginLink({ href, className, current, beside, byVisitor, children }: { href: unknown; className?: string; current?: boolean; /** A visitor gave the address. */ byVisitor?: boolean; /** Opens in a new tab, and these words say so. */ beside?: string; children: ReactNode }) {
  const { pluginId, admin } = useDocument();
  const target = destination(pluginId, href);
  if (target === null) {
    return <>{children}</>;
  }
  if (beside !== undefined) {
    const inside = (
      <>
        {children}
        <span className="visually-hidden"> {beside}</span>
      </>
    );
    return target.host === null ? (
      <a href={target.href} className={className} target="_blank" rel="noopener">
        {inside}
      </a>
    ) : (
      <Away href={target.href} className={className} target="_blank" byVisitor={byVisitor}>
        {inside}
      </Away>
    );
  }
  if (target.host !== null) {
    return (
      <Away href={target.href} className={className} aria-current={current === true ? "page" : undefined} byVisitor={byVisitor}>
        {children}
      </Away>
    );
  }
  // On the site a link may lead to a file or a calendar, which only the browser can open.
  return admin && target.contact !== true ? (
    <Link href={target.href} className={className} aria-current={current === true ? "page" : undefined}>
      {children}
    </Link>
  ) : (
    <a href={target.href} className={className} aria-current={current === true ? "page" : undefined}>
      {children}
    </a>
  );
}
