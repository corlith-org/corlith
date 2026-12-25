/** The site and the page as the controls know them: the theme's colours are read off the canvas. */
import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { ColourToken } from "../../types/design";
import { BUILT_IN } from "../controls/colours";
import { SurroundingsProvider, type Surroundings } from "../controls/surroundings";
import { useActionsState, useDesignActions } from "../move/actions";
import type { DesignDocument } from "../store/document";
import { useDesign } from "../store/hooks";
import { useSite } from "../site/store";

/** The custom property the theme gives a colour, and the built-in look's under it. */
const VARIABLES: Record<ColourToken, [string, string]> = {
  ["text"]: ["--corlith-text", "--color-text"],
  muted: ["--corlith-muted", "--color-muted"],
  background: ["--corlith-background", "--color-bg"],
  surface: ["--corlith-surface", "--color-surface"],
  accent: ["--corlith-accent", "--color-primary"],
  accent_text: ["--corlith-accent-text", "--color-on-primary"],
  link: ["--corlith-link", "--color-link"],
};

function tokensOf(root: Element): Record<ColourToken, string> {
  const style = root.ownerDocument.defaultView?.getComputedStyle(root);
  const read = (name: string) => style?.getPropertyValue(name).trim() ?? "";
  return Object.fromEntries(Object.entries(VARIABLES).map(([token, [own, plain]]) => [token, read(own) || read(plain) || BUILT_IN[token as ColourToken]])) as Record<ColourToken, string>;
}

/** The files of the page's pictures, each once. */
function picturesOf(doc: DesignDocument): string {
  const files = new Set<string>();
  for (const { part } of doc.nodes.values()) {
    if (part.kind === "image") {
      files.add(part.file);
    } else if (part.kind === "gallery") {
      part.items.forEach(({ file }) => files.add(file));
    }
  }
  return [...files].slice(0, 12).join(" ");
}

export function PageSurroundings({ rightToLeft, children }: { rightToLeft: boolean; children: ReactNode }) {
  const actions = useDesignActions();
  const root = useActionsState(() => actions.root);
  const site = useSite((state) => state.value);
  const pictures = useDesign((state) => picturesOf(state.doc));
  const [tokens, setTokens] = useState<Record<ColourToken, string>>(BUILT_IN);
  useEffect(() => {
    if (root === null) {
      return;
    }
    const doc = root.ownerDocument;
    const read = () => {
      const next = tokensOf(root);
      setTokens((now) => (JSON.stringify(now) === JSON.stringify(next) ? now : next));
    };
    read();
    // The theme's sheets arrive after the canvas does.
    doc.addEventListener("load", read, true);
    const view = doc.defaultView as (Pick<Window, never> & { matchMedia?: Window["matchMedia"] }) | null;
    const scheme = view?.matchMedia?.("(prefers-color-scheme: dark)");
    scheme?.addEventListener("change", read);
    return () => {
      doc.removeEventListener("load", read, true);
      scheme?.removeEventListener("change", read);
    };
  }, [root]);
  const value = useMemo<Surroundings>(() => ({ site, palette: { tokens, site: site.colours }, rightToLeft, pictures: pictures === "" ? [] : pictures.split(" ") }), [site, tokens, rightToLeft, pictures]);
  return <SurroundingsProvider value={value}>{children}</SurroundingsProvider>;
}
