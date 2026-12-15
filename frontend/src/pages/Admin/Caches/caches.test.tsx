import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { CachesIndexProps } from "../../../types/contract";
import CachesIndex from "./Index";

function props(cache: Partial<CachesIndexProps["cache"]> = {}, pages = { hits: 7, misses: 2, bypassed: 5 }): CachesIndexProps {
  return {
    cache: {
      backend: "chain",
      pages_enabled: true,
      page_ttl_secs: 300,
      page_http_max_age_secs: 0,
      pending_invalidations: 0,
      ...cache,
    },
    pages,
  };
}

describe("Admin/Caches/Index", () => {
  it("shows how the cache is set up and what it did", () => {
    renderPage(CachesIndex, props());
    expect(document.title).toBe("Caches");
    expect(screen.getByText("Memory in front of the shared database")).toBeInTheDocument();
    expect(screen.getByText("Cached for up to 300 seconds")).toBeInTheDocument();
    expect(screen.getByText("Always ask this server again")).toBeInTheDocument();
    expect(screen.getByText("7")).toBeInTheDocument();
    expect(screen.queryByText("Cache invalidations are waiting")).not.toBeInTheDocument();
  });

  it("describes every backend and the browser cache setting", () => {
    const { unmount } = renderPage(
      CachesIndex,
      props({ backend: "none", pages_enabled: false, page_http_max_age_secs: 30 }),
    );
    expect(screen.getByText("Nothing is cached")).toBeInTheDocument();
    expect(screen.getByText("Not cached")).toBeInTheDocument();
    expect(screen.getByText("May reuse a page for 30 seconds (private)")).toBeInTheDocument();
    unmount();
    renderPage(CachesIndex, props({ backend: "memory" }));
    expect(screen.getByText("Memory of this server only")).toBeInTheDocument();
  });

  it("warns about pending invalidations", () => {
    const { unmount } = renderPage(CachesIndex, props({ pending_invalidations: 3 }));
    expect(screen.getByRole("alert")).toHaveTextContent("3 invalidation(s) failed");
    unmount();
    renderPage(CachesIndex, props({ pending_invalidations: null, backend: "database" }));
    expect(screen.getByRole("alert")).toHaveTextContent("A full invalidation failed");
    expect(screen.getByText("The shared database")).toBeInTheDocument();
  });

  it("clears every cache after confirming", async () => {
    const visits = spyVisits();
    renderPage(CachesIndex, props());
    await userEvent.click(screen.getByRole("button", { name: "Clear caches" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear caches" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/caches/clear", method: "post" });
  });
});
