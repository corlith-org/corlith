import type { ReactNode } from "react";
import { PageBoundary } from "../components/PageFailed";

/** The pages of a site that is still being set up: no menus, no account and no theme are there yet. */
export function SetupLayout({ children }: { children: ReactNode }) {
  return (
    <main id="main" className="setup">
      <PageBoundary>{children}</PageBoundary>
    </main>
  );
}
