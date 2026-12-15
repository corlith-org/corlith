import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { contentLanguageAttributes, directionOf, useDocumentLanguage } from "./language";
import type { PageLanguage } from "../types/contract";

const ARABIC: PageLanguage = {
  code: "ar",
  name: "العربية",
  dir: "rtl",
  source: "url",
  default: "en",
  enabled: [
    { code: "en", name: "English", dir: "ltr" },
    { code: "ar", name: "العربية", dir: "rtl" },
    { code: "fr", name: "Français", dir: "ltr" },
  ],
};

function Probe({ language }: { language: PageLanguage | undefined }) {
  useDocumentLanguage(language);
  return <p>page</p>;
}

afterEach(() => {
  document.documentElement.lang = "en";
  document.documentElement.removeAttribute("dir");
});

describe("the page's language", () => {
  it("sets lang and dir on the root, and removes dir again for a left-to-right page", () => {
    const { rerender } = render(<Probe language={ARABIC} />);
    expect(document.documentElement.lang).toBe("ar");
    expect(document.documentElement.dir).toBe("rtl");
    rerender(<Probe language={{ ...ARABIC, code: "fr", name: "Français", dir: "ltr" }} />);
    expect(document.documentElement.lang).toBe("fr");
    expect(document.documentElement.hasAttribute("dir")).toBe(false);
    expect(screen.getByText("page")).toBeInTheDocument();
  });

  it("leaves the root alone without a language", () => {
    render(<Probe language={undefined} />);
    expect(document.documentElement.lang).toBe("en");
    render(<Probe language={{ ...ARABIC, code: "" }} />);
    expect(document.documentElement.lang).toBe("en");
  });

  it("knows directions", () => {
    expect(directionOf(undefined)).toBe("ltr");
    expect(directionOf({ dir: "rtl" })).toBe("rtl");
    expect(directionOf({})).toBe("ltr");
  });

  it("marks content written in another language than the page only", () => {
    expect(contentLanguageAttributes("ar", ARABIC)).toEqual({});
    expect(contentLanguageAttributes("fr", ARABIC)).toEqual({ lang: "fr", dir: "ltr" });
    expect(contentLanguageAttributes("de", ARABIC)).toEqual({ lang: "de" });
    expect(contentLanguageAttributes("und", ARABIC)).toEqual({});
    expect(contentLanguageAttributes(undefined, ARABIC)).toEqual({});
    expect(contentLanguageAttributes("", ARABIC)).toEqual({});
    expect(contentLanguageAttributes("fr", undefined)).toEqual({});
  });
});
