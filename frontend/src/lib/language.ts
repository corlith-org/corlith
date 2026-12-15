import { useEffect } from "react";
import type { PageLanguage, TextDirection } from "../types/contract";

/** The writing direction of a page language (`ltr` when the server sent none). */
export function directionOf(language: { dir?: TextDirection } | undefined): TextDirection {
  return language?.dir === "rtl" ? "rtl" : "ltr";
}

/**
 * Keep the document's root `lang` and `dir` in step with the page's language: the server
 * writes them on the first response; client-side visits change pages without a new document.
 */
export function useDocumentLanguage(language: PageLanguage | undefined): void {
  const code = language?.code;
  const dir = directionOf(language);
  useEffect(() => {
    if (code === undefined || code === "") {
      return;
    }
    const root = document.documentElement;
    root.lang = code;
    if (dir === "rtl") {
      root.dir = "rtl";
    } else {
      root.removeAttribute("dir");
    }
  }, [code, dir]);
}

/**
 * `lang` (and `dir`) for content written in `contentLanguage` inside a page in
 * `pageLanguage`: empty when they agree, so only a fallback version is marked.
 */
export function contentLanguageAttributes(
  contentLanguage: string | undefined,
  page: PageLanguage | undefined,
): { lang?: string; dir?: TextDirection } {
  if (contentLanguage === undefined || contentLanguage === "" || contentLanguage === "und" || page === undefined) {
    return {};
  }
  if (contentLanguage === page.code) {
    return {};
  }
  const known = page.enabled.find((language) => language.code === contentLanguage);
  return known === undefined ? { lang: contentLanguage } : { lang: contentLanguage, dir: known.dir };
}
