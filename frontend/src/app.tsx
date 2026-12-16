import type { GlobalEvent, HttpClientOptions, Page } from "@inertiajs/core";
import { createInertiaApp, router } from "@inertiajs/react";
import { StrictMode, type ComponentType, type ReactElement } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { MessagesProvider } from "./hooks/useMessages";
import { layoutFor } from "./layouts";
import { catalogueHref, fallbackMessages, loadMessages, setFallbackMessages, type Messages } from "./lib/messages";

type PageModule = { default: ComponentType };
type PageLoaders = Record<string, () => Promise<PageModule>>;

const PAGES: PageLoaders = import.meta.glob<PageModule>(["./pages/**/*.tsx", "!./pages/**/*.test.tsx"]);

/**
 * CSRF: Inertia's XHR client reads the readable `XSRF-TOKEN` cookie the server sets and
 * sends it as `X-XSRF-TOKEN` on every same-origin request (JSON and multipart alike). These
 * are the client's defaults; they are pinned here because the server contract names them.
 */
export const HTTP_OPTIONS: HttpClientOptions = {
  xsrfCookieName: "XSRF-TOKEN",
  xsrfHeaderName: "X-XSRF-TOKEN",
};

/** Load the page component named by the server (`Admin/Content/Index` → `pages/Admin/Content/Index.tsx`). */
export async function resolvePage(name: string, pages: PageLoaders = PAGES): Promise<ComponentType> {
  const load = pages[`./pages/${name}.tsx`];
  if (!load) {
    throw new Error(`Unknown page component: ${name}`);
  }
  return (await load()).default;
}

/** `text` with the HTML special characters escaped. */
export function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (char) => `&#${String(char.charCodeAt(0))};`);
}

/**
 * `<title>`: "Page · Site name", or just the site name when the page sets none.
 *
 * Inertia's head manager hands `title` over already HTML-escaped and parses the result as HTML
 * (in the browser, and verbatim into server-rendered `<head>`), so the site name is escaped too:
 * a name like `</title><meta …>` must stay text.
 */
export function pageTitle(title: string, page: Page): string {
  const site: unknown = page.props.site;
  const name =
    typeof site === "object" && site !== null && "name" in site && typeof site.name === "string"
      ? escapeHtml(site.name)
      : "";
  if (title === "" || title === name) {
    return name;
  }
  return name === "" ? title : `${title} · ${name}`;
}

/**
 * A non-Inertia response (e.g. a proxy's HTML 502) would make Inertia open its debug dialog,
 * which injects a `<style>` element and an iframe: blocked by the CSP and unhelpful in
 * production. Show the `Error` page instead.
 */
export function handleHttpException(event: GlobalEvent<"httpException">): void {
  const { status, headers } = event.detail.response;
  if (headers["x-inertia"] !== undefined) {
    // An Inertia error page (e.g. `Error` with 403): let Inertia render it normally.
    return;
  }
  event.preventDefault();
  router.replace({
    component: "Error",
    props: (current) => ({ ...current, status, message: fallbackMessages().format("app-error-server") }),
    preserveState: false,
  });
}

/** `status` of the Error page when no HTTP response arrived at all. */
export const NO_RESPONSE = 0;

/**
 * No response at all: the connection failed or was closed, e.g. when the server refuses an
 * upload over its size limit before reading it. Inertia would otherwise do nothing visible
 * (the button just stops "processing"), so show the Error page with a useful message.
 */
export function handleNetworkError(event: GlobalEvent<"networkError">): void {
  event.preventDefault();
  router.replace({
    component: "Error",
    props: (current) => ({
      ...current,
      status: NO_RESPONSE,
      message: fallbackMessages().format("app-error-no-response"),
    }),
    preserveState: false,
  });
}

/**
 * The element tree of the app (identical on the server and in the browser, so hydration
 * matches): the page's catalogue around the app.
 */
export function appTree(App: ComponentType<object>, props: object, messages: Messages = fallbackMessages()): ReactElement {
  return (
    <StrictMode>
      <MessagesProvider messages={messages}>
        <App {...props} />
      </MessagesProvider>
    </StrictMode>
  );
}

/**
 * Mount `tree` on `el`: hydrate the markup when the server rendered the page (`data-server-rendered`,
 * public pages with SSR enabled), otherwise render from scratch.
 */
export function mount(el: HTMLElement, tree: ReactElement): void {
  if (el.hasAttribute("data-server-rendered")) {
    hydrateRoot(el, tree);
  } else {
    createRoot(el).render(tree);
  }
}

/**
 * Mount the Inertia app on the `#app` element (hydrating it when it was rendered on the server),
 * once the page's catalogue has arrived. The catalogue is named by the page head (and preloaded
 * there); every page with another catalogue — another language, the admin's — is a full page
 * load, because the server makes the catalogue part of the Inertia asset version.
 */
export async function boot(doc: Document = document): Promise<void> {
  const messages = await loadMessages(catalogueHref(doc), doc.documentElement.lang || "en");
  setFallbackMessages(messages);
  router.on("httpException", handleHttpException);
  router.on("networkError", handleNetworkError);
  return createInertiaApp({
    resolve: (name) => resolvePage(name),
    layout: layoutFor,
    title: pageTitle,
    http: HTTP_OPTIONS,
    // The bar's CSS lives in our stylesheet (no injected <style>, which a strict CSP blocks).
    progress: { delay: 250, includeCSS: false, showSpinner: false },
    setup({ el, App, props }) {
      mount(el, appTree(App as ComponentType<object>, props, messages));
    },
  });
}
