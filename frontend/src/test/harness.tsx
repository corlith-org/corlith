/**
 * Test harness: a controllable Inertia page object, shared-prop builders and a router spy.
 * `setup.ts` routes `usePage` and `<Head>` here.
 */
import type { Page, VisitOptions } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { render, type RenderResult } from "@testing-library/react";
import { useEffect, type ComponentType, type ReactElement, type ReactNode } from "react";
import { vi, type MockInstance } from "vitest";
import type { Auth, PageFlash, SharedProps } from "../types/contract";

export const ADMIN: Auth = {
  user: { id: "0190a000-0000-7000-8000-000000000001", username: "admin", email: "admin@example.com" },
  roles: ["administrator"],
  permissions: [],
  is_admin: true,
};

export function userAuth(permissions: string[], roles: string[] = ["editor"]): Auth {
  return {
    user: { id: "0190a000-0000-7000-8000-000000000002", username: "editor", email: "editor@example.com" },
    roles,
    permissions,
    is_admin: false,
  };
}

export const ANONYMOUS: Auth = { user: null, roles: [], permissions: [], is_admin: false };

export function sharedProps(overrides: Partial<SharedProps> = {}): SharedProps {
  return {
    site: { name: "Test Site" },
    auth: ADMIN,
    errors: {},
    menu: [],
    ...overrides,
  };
}

export interface PageOptions {
  url?: string;
  /** Page-level flash data (not a prop). */
  flash?: PageFlash;
}

function makePage(props: Record<string, unknown>, { url = "/", flash = {} }: PageOptions = {}): Page<SharedProps> {
  return {
    component: "Test",
    props: { ...sharedProps(), ...props } as Page<SharedProps>["props"],
    url,
    version: null,
    rescuedProps: [],
    flash,
    rememberedState: {},
  };
}

let currentPage = makePage({});

export function setPage(props: Record<string, unknown>, options: PageOptions = {}): void {
  currentPage = makePage(props, options);
}

export function resetHarness(): void {
  currentPage = makePage({});
  if (typeof document !== "undefined") {
    document.title = "";
  }
}

export function usePageStub(): Page<SharedProps> {
  return currentPage;
}

export function HeadStub({ title, children }: { title?: string; children?: ReactNode }): ReactElement | null {
  useEffect(() => {
    if (title !== undefined) {
      document.title = title;
    }
  }, [title]);
  return children === undefined ? null : <>{children}</>;
}

/** Render `ui` with the given shared/page props visible to `usePage`. */
export function renderWithPage(
  ui: ReactElement,
  props: Partial<SharedProps> & Record<string, unknown> = {},
  options: PageOptions = {},
): RenderResult {
  setPage(props, options);
  return render(ui);
}

/** Render a page component: its props are passed directly and exposed through `usePage`. */
export function renderPage<P extends object>(
  Component: ComponentType<P>,
  props: P,
  shared: Partial<SharedProps> = {},
  options: PageOptions = {},
): RenderResult {
  return renderWithPage(<Component {...props} />, { ...shared, ...props }, options);
}

type VisitSpy = MockInstance<typeof router.visit>;

/** Replace `router.visit` (which every Inertia request goes through) with a spy. */
export function spyVisits(): VisitSpy {
  return vi.spyOn(router, "visit").mockImplementation(() => undefined);
}

export interface RecordedVisit {
  url: string;
  method: string;
  data: unknown;
  options: VisitOptions;
}

export function visit(spy: VisitSpy, index = -1): RecordedVisit {
  const call = spy.mock.calls.at(index);
  if (!call) {
    throw new Error("no visit recorded");
  }
  const [href, options = {}] = call;
  return {
    url: typeof href === "string" ? href : href instanceof URL ? href.toString() : href.url,
    method: options.method ?? "get",
    data: options.data,
    options,
  };
}
