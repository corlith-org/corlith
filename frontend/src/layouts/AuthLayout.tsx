import { PageBoundary } from "../components/PageFailed";
import type { ReactNode } from "react";
import { SiteShell } from "../components/SiteShell";

/**
 * Sign-in, sign-up and password pages: the theme's layout, zones, colours, fonts and logo, but never
 * its stylesheets (the account kind of page), so no theme can restyle, move or overlay a password
 * field. The form sits in a card.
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
