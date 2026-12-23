import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { useDocument } from "./context";
import { destination } from "./values";

/** A link of the plugin. One that may not be followed is shown as its text. */
export function PluginLink({ href, className, current, beside, children }: { href: unknown; className?: string; current?: boolean; /** Opens in a new tab, and these words say so. */ beside?: string; children: ReactNode }) {
  const { pluginId, admin } = useDocument();
  const target = destination(pluginId, href);
  if (target === null) {
    return <>{children}</>;
  }
  if (beside !== undefined) {
    return (
      <a href={target.href} className={className} target="_blank" rel={target.host === null ? "noopener" : "noopener noreferrer nofollow"}>
        {children}
        <span className="visually-hidden"> {beside}</span>
      </a>
    );
  }
  if (target.host !== null) {
    return (
      <a href={target.href} className={className} aria-current={current === true ? "page" : undefined} rel="noopener noreferrer nofollow">
        {children}
      </a>
    );
  }
  // On the site a link may lead to a file or a calendar, which only the browser can open.
  return admin ? (
    <Link href={target.href} className={className} aria-current={current === true ? "page" : undefined}>
      {children}
    </Link>
  ) : (
    <a href={target.href} className={className} aria-current={current === true ? "page" : undefined}>
      {children}
    </a>
  );
}
