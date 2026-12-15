import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderWithPage } from "../test/harness";
import { LanguageSwitcher } from "./LanguageSwitcher";
import { PageHead } from "./PageHead";
import type { Layout } from "../types/contract";

describe("LanguageSwitcher", () => {
  it("links every other language, each named in its own language and direction", () => {
    renderWithPage(
      <LanguageSwitcher
        links={[
          { code: "en", name: "English", dir: "ltr", href: "/about", current: true, available: true },
          { code: "ar", name: "العربية", dir: "rtl", href: "/ar/about", current: false, available: false },
        ]}
      />,
    );
    const nav = screen.getByRole("navigation", { name: "Languages" });
    const current = within(nav).getByText("English");
    expect(current).toHaveAttribute("aria-current", "true");
    expect(current.closest("a")).toBeNull();
    const arabic = within(nav).getByRole("link", { name: "العربية" });
    expect(arabic).toHaveAttribute("href", "/ar/about");
    expect(arabic).toHaveAttribute("hreflang", "ar");
    expect(arabic).toHaveAttribute("lang", "ar");
    expect(arabic).toHaveAttribute("dir", "rtl");
  });

  it("shows nothing for one language", () => {
    renderWithPage(<LanguageSwitcher links={[{ code: "en", name: "English", dir: "ltr", href: "/", current: true, available: true }]} />);
    expect(screen.queryByRole("navigation", { name: "Languages" })).not.toBeInTheDocument();
  });
});

describe("PageHead alternates", () => {
  it("links each alternate with its hreflang", () => {
    const layout: Layout = {
      canonical_url: "https://example.org/fr/a-propos",
      alternates: [
        { hreflang: "en", href: "https://example.org/about" },
        { hreflang: "x-default", href: "https://example.org/about" },
        { hreflang: "fr", href: "https://example.org/fr/a-propos" },
      ],
      menus: {},
      breadcrumbs: [],
      meta: { title: "À propos", description: "", noindex: false, og: { title: "À propos", description: "", type: "website", url: "u", site_name: "S" } },
    };
    renderWithPage(<PageHead layout={layout} fallback={{ title: "x", description: "", ogTitle: "x", ogType: "website" }} />);
    const links = [...document.querySelectorAll('link[rel="alternate"]')];
    expect(links.map((link) => [link.getAttribute("hreflang"), link.getAttribute("href")])).toEqual([
      ["en", "https://example.org/about"],
      ["x-default", "https://example.org/about"],
      ["fr", "https://example.org/fr/a-propos"],
    ]);
  });

  it("has no alternates when the layout lists none", () => {
    const layout: Layout = {
      canonical_url: "https://example.org/",
      menus: {},
      breadcrumbs: [],
      meta: { title: "Home", description: "", noindex: false, og: { title: "Home", description: "", type: "website", url: "u", site_name: "S" } },
    };
    renderWithPage(<PageHead layout={layout} fallback={{ title: "x", description: "", ogTitle: "x", ogType: "website" }} />);
    expect(document.querySelectorAll('link[rel="alternate"]')).toHaveLength(0);
  });
});
