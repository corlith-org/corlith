import { act, render, renderHook, screen } from "@testing-library/react";
import { useLayoutEffect } from "react";
import { describe, expect, it } from "vitest";
import { Can } from "../components/Can";
import { renderWithPage, setPage, spyVisits, userAuth, visit } from "../test/harness";
import { useAppForm, withOld } from "./useAppForm";
import { useListKeys } from "./useListKeys";
import { useCan, useCurrentUrl, useShared } from "./useShared";
import { useThemeStyles } from "./useTheme";

describe("withOld", () => {
  it("takes known keys of a compatible shape only", () => {
    const initial = { title: "", count: 0, tags: [] as string[], meta: { a: 1 }, maybe: null as string | null };
    const old = { title: "Old", count: "nope", tags: ["x"], meta: [1], maybe: "set", extra: "ignored" };
    expect(withOld(initial, old)).toEqual({ title: "Old", count: 0, tags: ["x"], meta: { a: 1 }, maybe: "set" });
  });

  it("accepts objects for object values and rejects null for them", () => {
    expect(withOld({ meta: { a: 1 } }, { meta: { b: 2 } })).toEqual({ meta: { b: 2 } });
    expect(withOld({ meta: { a: 1 } }, { meta: null })).toEqual({ meta: { a: 1 } });
    expect(withOld({ tags: ["a"] }, { tags: "x" })).toEqual({ tags: ["a"] });
  });
});

describe("useAppForm", () => {
  it("merges old input, exposes page errors and submits with preserved scroll", () => {
    setPage({ old: { title: "From server" }, errors: { title: "Too short" } });
    const visits = spyVisits();
    const { result } = renderHook(() => useAppForm({ title: "", published: false }));
    expect(result.current.data.title).toBe("From server");
    expect(result.current.error("title")).toEqual(["Too short"]);
    expect(result.current.error("other")).toEqual([]);
    expect(result.current.errors).toEqual({ title: "Too short" });
    expect(result.current.processing).toBe(false);
    expect(result.current.isDirty).toBe(false);

    act(() => {
      result.current.set("published", true);
    });
    act(() => {
      result.current.update((data) => ({ ...data, title: `${data.title}!` }));
    });
    expect(result.current.data).toEqual({ title: "From server!", published: true });

    act(() => {
      result.current.transform((data) => ({ ...data, extra: 1 }));
    });
    act(() => {
      result.current.submit("put", "/admin/thing");
    });
    const sent = visit(visits);
    expect(sent.url).toBe("/admin/thing");
    expect(sent.method).toBe("put");
    expect(sent.data).toEqual({ title: "From server!", published: true, extra: 1 });
    expect(sent.options.preserveScroll).toBe(true);
  });
});

describe("useShared / useCan / useCurrentUrl", () => {
  it("reads shared props and the URL", () => {
    setPage({ site: { name: "Mine" } }, { url: "/admin?x=1" });
    const { result } = renderHook(() => ({ shared: useShared(), url: useCurrentUrl() }));
    expect(result.current.shared.site.name).toBe("Mine");
    expect(result.current.url).toBe("/admin?x=1");
  });

  it("grants everything to admins and listed permissions to others", () => {
    const { result: admin } = renderHook(() => useCan());
    expect(admin.current("anything")).toBe(true);
    setPage({ auth: userAuth(["content.article.create"]) });
    const { result } = renderHook(() => useCan());
    expect(result.current("content.article.create")).toBe(true);
    expect(result.current("content.page.create")).toBe(false);
  });

  it("gates UI with <Can>", () => {
    renderWithPage(
      <>
        <Can permission="a"><span>Allowed</span></Can>
        <Can permission="b" fallback={<span>Denied</span>}>
          Hidden
        </Can>
      </>,
      { auth: userAuth(["a"]) },
    );
    expect(screen.getByText("Allowed")).toBeInTheDocument();
    expect(screen.getByText("Denied")).toBeInTheDocument();
    expect(screen.queryByText("Hidden")).not.toBeInTheDocument();
  });
});

describe("useListKeys", () => {
  it("keeps stable keys through add, move and remove", () => {
    const { result, rerender } = renderHook(({ length }) => useListKeys(length), { initialProps: { length: 2 } });
    const [a, b] = result.current.keys;
    let added = "";
    act(() => {
      added = result.current.add();
    });
    rerender({ length: 3 });
    expect(result.current.keys).toEqual([a, b, added]);
    act(() => {
      result.current.move(2, 0);
    });
    expect(result.current.keys).toEqual([added, a, b]);
    act(() => {
      result.current.remove(1);
    });
    rerender({ length: 2 });
    expect(result.current.keys).toEqual([added, b]);
  });

  it("pads or trims when the length changes externally", () => {
    const { result, rerender } = renderHook(({ length }) => useListKeys(length), { initialProps: { length: 1 } });
    rerender({ length: 3 });
    expect(result.current.keys).toHaveLength(3);
    expect(new Set(result.current.keys).size).toBe(3);
    rerender({ length: 0 });
    expect(result.current.keys).toEqual([]);
  });
});

describe("useThemeStyles", () => {
  it("syncs the theme's stylesheet links before the page is painted (fourteenth review E12)", () => {
    const seen: string[][] = [];
    function Styled({ hrefs }: { hrefs: string[] }) {
      useThemeStyles(hrefs);
      return null;
    }
    // A later sibling's layout effect runs after the hook's own and before paint: it must
    // already see the links the page wants.
    function Painter() {
      useLayoutEffect(() => {
        seen.push(Array.from(document.head.querySelectorAll("link[data-theme-style]")).map((link) => link.getAttribute("href") ?? ""));
      });
      return null;
    }
    const { rerender, unmount } = render(
      <>
        <Styled hrefs={["/theme-tokens/t/0000000000000001.css"]} />
        <Painter />
      </>,
    );
    expect(seen.at(-1)).toEqual(["/theme-tokens/t/0000000000000001.css"]);
    rerender(
      <>
        <Styled hrefs={["/theme-tokens/t/0000000000000002.css"]} />
        <Painter />
      </>,
    );
    expect(seen.at(-1)).toEqual(["/theme-tokens/t/0000000000000002.css"]);
    unmount();
    for (const link of Array.from(document.head.querySelectorAll("link[data-theme-style]"))) {
      link.remove();
    }
  });
});
