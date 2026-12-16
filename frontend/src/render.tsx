import type { InertiaAppSSRResponse, Page } from "@inertiajs/core";
import { createInertiaApp } from "@inertiajs/react";
import type { ComponentType } from "react";
import { renderToString } from "react-dom/server";
import { appTree, pageTitle, resolvePage } from "./app";
import { layoutFor } from "./layouts";
import { fallbackMessages, isCatalogue, Messages } from "./lib/messages";

/** The page object the server posts: the page, and the catalogue it is shown with. */
export type RenderRequest = Page & { catalogue?: unknown; catalogueHash?: unknown };

const CACHED = 16;
const cache = new Map<string, Messages>();

/**
 * The messages of a render request's catalogue (kept by its hash, so each language's
 * formatters are built once per process).
 */
export function messagesOf(request: RenderRequest): Messages {
  const { catalogue, catalogueHash } = request;
  if (!isCatalogue(catalogue)) {
    return fallbackMessages();
  }
  if (typeof catalogueHash !== "string") {
    return new Messages(catalogue);
  }
  let messages = cache.get(catalogueHash);
  if (messages === undefined) {
    messages = new Messages(catalogue);
    if (cache.size >= CACHED) {
      cache.clear();
    }
    cache.set(catalogueHash, messages);
  }
  return messages;
}

/**
 * Render `page` to markup on the server (the render service's handler, see `ssr.tsx`): the same
 * pages, layouts, titles, catalogue and element tree as the browser, so the client hydrates it
 * without a mismatch. The answer is `{ head, body }`; the Rust server keeps only `<title>`, `<meta>` and
 * `<link>` head elements and the markup inside the root element (docs/PAGES.md).
 */
export function renderPage(request: RenderRequest): Promise<InertiaAppSSRResponse> {
  const messages = messagesOf(request);
  // The page the app sees is the page object alone, as in the browser.
  const page: Page = { ...request };
  Reflect.deleteProperty(page, "catalogue");
  Reflect.deleteProperty(page, "catalogueHash");
  return createInertiaApp({
    page,
    render: renderToString,
    resolve: (name) => resolvePage(name),
    layout: layoutFor,
    title: pageTitle,
    setup: ({ App, props }) => appTree(App as ComponentType<object>, props, messages),
  });
}
