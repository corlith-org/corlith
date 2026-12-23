import { render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Layout } from "../types/contract";
import { PageHead } from "./PageHead";

import type * as InertiaReactModule from "@inertiajs/react";

vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<typeof InertiaReactModule>();
  const harness = await import("../test/harness");
  return { ...actual, Head: harness.HeadStub };
});

it("writes what plugins say about the page", () => {
  const layout = {
    canonical_url: "https://example.org/b",
    meta: {
      title: "B",
      description: "",
      noindex: true,
      robots: ["noarchive"],
      next: "https://example.org/c",
      social_card: { card: "summary", creator: "@ada" },
      og: { title: "B", description: "", type: "article", url: "https://example.org/b", site_name: "S" },
    },
  } as unknown as Layout;
  render(<PageHead layout={layout} fallback={{ title: "", description: "", ogTitle: "", ogType: "article" }} />);
  const content = (name: string) => document.querySelector(`meta[name="${name}"]`)?.getAttribute("content");
  expect(content("robots")).toBe("noindex, noarchive");
  expect(content("twitter:card")).toBe("summary");
  expect(content("twitter:creator")).toBe("@ada");
  expect(content("twitter:image")).toBeUndefined();
  expect(document.querySelector('link[rel="next"]')).toHaveAttribute("href", "https://example.org/c");
  expect(document.querySelector('link[rel="prev"]')).toBeNull();
});
