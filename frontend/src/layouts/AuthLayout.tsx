import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { FlashMessages } from "../components/FlashMessages";
import { useShared } from "../hooks/useShared";

/** A centred card for sign-in pages. */
export function AuthLayout({ children }: { children: ReactNode }) {
  const { site } = useShared();
  return (
    <div className="auth">
      <header className="auth__header">
        <Link href="/" className="auth__brand">
          {site.name}
        </Link>
      </header>
      <main id="main" className="auth__card">
        <FlashMessages />
        {children}
      </main>
    </div>
  );
}
