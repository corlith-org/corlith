import type { ReactNode } from "react";
import { FlashMessages } from "../components/FlashMessages";
import { useShared } from "../hooks/useShared";
import { useThemeStyles } from "../hooks/useTheme";
import { useDocumentLanguage } from "../lib/language";

const NO_STYLES: readonly string[] = [];

/** The Page Designer's shell: the whole window, without the admin's bar and menu. */
export function DesignLayout({ children }: { children: ReactNode }) {
  const { language } = useShared();
  useDocumentLanguage(language);
  // As in the rest of the admin, no theme: the canvas links the site's sheets in its own frame.
  useThemeStyles(NO_STYLES);
  return (
    <main id="main" className="design">
      <FlashMessages />
      {children}
    </main>
  );
}
