import { PageBoundary } from "../components/PageFailed";
import type { ReactNode } from "react";
import { SiteShell } from "../components/SiteShell";

/**
 * Sign-in, sign-up and password pages: the theme's layout, zones, colours, fonts, logo and
 * stylesheets, so they match the rest of the site. The form sits in a card.
 */
export function AuthLayout({ children }: { children: ReactNode }) {
  return (
    <SiteShell kind="account">
      <div className="auth__card">
        <PageBoundary>{children}</PageBoundary>
      </div>
    </SiteShell>
  );
}
