import { usePage } from "@inertiajs/react";
import type { ReactNode } from "react";
import { SiteShell } from "../components/SiteShell";
import { pageKind } from "../lib/theme";

/** Shell of the public site pages (and error pages): the site's theme, through Corlith's own components. */
export function SiteLayout({ children }: { children: ReactNode }) {
  const { component } = usePage();
  return <SiteShell kind={pageKind(component) ?? "error"}>{children}</SiteShell>;
}
