import type { GlobalEvent, Page } from "@inertiajs/core";
import { createInertiaApp, router } from "@inertiajs/react";
import { StrictMode, type ComponentType, type ReactElement } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { partsOf } from "./components/parts/basic/late";
import { MessagesProvider } from "./hooks/useMessages";
import { PageFailed } from "./components/PageFailed";
import { countsPieces, loadDocumentView, showsDocument } from "./components/PluginDocument";
import { layoutFor } from "./layouts";
import { HTTP_OPTIONS, SiteHttpClient } from "./lib/csrf";
import { isHeld } from "./lib/held-page";
import { drawArrived, pageArrives, watchHistoryKey } from "./lib/history-key";
import { catalogueHref, fallbackMessages, loadMessages, setFallbackMessages, type Messages } from "./lib/messages";
import { watchReadingPosition } from "./lib/reading-position";
import { awaitSheets } from "./lib/theme";
import { recall } from "./lib/written";
import type { SharedProps } from "./types/contract";

type PageModule = { default: ComponentType };
type PageLoaders = Record<string, () => Promise<PageModule>>;

const PAGES: PageLoaders = import.meta.glob<PageModule>(["./pages/**/*.tsx", "!./pages/**/*.test.tsx"]);

/** Load the page component named by the server (`Admin/Content/Index` → `pages/Admin/Content/Index.tsx`). */
export async function resolvePage(name: string, pages: PageLoaders = PAGES): Promise<ComponentType> {
  const load = pages[`./pages/${name}.tsx`];
  if (!load) {
    throw new Error(`Unknown page component: ${name}`);
  }
  return (await load()).default;
}

/**
 * The component of `page`, once everything it is drawn with has arrived: a page that shows a
 * plugin's document also waits for the code that draws those, which no other page loads.
 */
export async function resolveFor(name: string, page?: Page): Promise<ComponentType> {
  const [component] = await Promise.all([resolvePage(name), page !== undefined && showsDocument(page) ? loadDocumentView(page.props) : undefined]);
  return component;
}

/** Milliseconds before what did not arrive is asked for once more. */
const AGAIN_AFTER = 400;

/**
 * `resolveFor` in the browser. A part of the page that does not arrive (a connection that broke, or
 * a new release whose files have other names) is asked for once more; then the page says so, with a
 * button that loads all of it anew. Unhandled it would leave a first visit blank.
 */
export async function resolveOrSay(name: string, page?: Page, resolve: typeof resolveFor = resolveFor): Promise<ComponentType> {
  try {
    return await resolve(name, page).catch(async () => {
      await new Promise((done) => setTimeout(done, AGAIN_AFTER));
      return resolve(name, page);
    });
  } catch (error) {
    console.error(error);
    return PageFailed;
  }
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
/** Whether `title` already begins or ends with the site's name (a `{title} | {site}` pattern). */
function namesSite(title: string, name: string): boolean {
  // What a pattern puts between the two: a spaced bar, dot, dash or hyphen, or a colon.
  return (
    (title.startsWith(name) && /^(?:\s[|·–—-]|:)\s/.test(title.slice(name.length))) ||
    (title.endsWith(name) && /(?:\s[|·–—-]|:)\s$/.test(title.slice(0, -name.length)))
  );
}

export function pageTitle(title: string, page: Page): string {
  const site: unknown = page.props.site;
  const name =
    typeof site === "object" && site !== null && "name" in site && typeof site.name === "string"
      ? escapeHtml(site.name)
      : "";
  if (title === "" || title === name) {
    return name;
  }
  if (name !== "" && namesSite(title, name)) {
    return title;
  }
  return name === "" ? title : `${title} · ${name}`;
}

/** What the frame of the `Error` page (`SiteShell`) reads. */
const FRAME_PROPS = ["site", "auth", "menu", "language", "theme"] satisfies (keyof SharedProps)[];

/**
 * Put the `Error` page in the place of the one on the screen, unless that is held back: its frame
 * names the account, and the notice in its place says what to do (fifty-eighth review AY1). Of that page's props it takes those
 * of the frame alone: the rest is not shown, and would stay readable in the browser's history
 * (fifty-sixth review AW1).
 */
function showError(status: number, message: string): void {
  if (isHeld()) {
    return;
  }
  router.replace({
    component: "Error",
    props: (current) => ({
      ...Object.fromEntries(FRAME_PROPS.filter((name) => name in current).map((name) => [name, current[name]])),
      errors: {},
      status,
      message,
    }),
    preserveState: false,
  });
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
  showError(status, fallbackMessages().format("app-error-server"));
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
  showError(NO_RESPONSE, fallbackMessages().format("app-error-no-response"));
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
  recall(doc);
  router.on("httpException", handleHttpException);
  router.on("networkError", handleNetworkError);
  let measuring = false;
  router.on("navigate", ({ detail: { page } }) => {
    const { measures = [] } = (page.props as unknown as Partial<SharedProps>).theme ?? {};
    const pieces = countsPieces(page);
    if (measuring || pieces || measures.length > 0) {
      measuring = true;
      void import("./lib/measure").then(({ measurePage }) => {
        measurePage(new URL(page.url, location.origin).pathname, measures, pieces);
      });
    }
  });
  // Before the client library starts: it reads the history's key at once.
  watchHistoryKey();
  watchReadingPosition();
  return createInertiaApp({
    resolve: (name, page) => resolveOrSay(name, page, async (wanted, shown) => {
      const [component] = await Promise.all([resolveFor(wanted, shown), partsOf(shown?.props, document), awaitSheets(doc, wanted, shown?.props)]);
      return component;
    }),
    layout: layoutFor,
    title: pageTitle,
    http: new SiteHttpClient(HTTP_OPTIONS),
    // The bar's CSS lives in our stylesheet (no injected <style>, which a strict CSP blocks).
    progress: { delay: 250, includeCSS: false, showSpinner: false },
    setup({ el, App, props }) {
      // Before the library looks at the history, whose page it prefers to this one after Back.
      pageArrives(props.initialPage);
      void drawArrived(props.initialPage, () => {
        mount(el, appTree(App as ComponentType<object>, props, messages));
      });
    },
  });
}
