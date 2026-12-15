import type { InertiaAppSSRResponse, Page } from "@inertiajs/core";
import { createInertiaApp } from "@inertiajs/react";
import type { ComponentType } from "react";
import { renderToString } from "react-dom/server";
import { appTree, pageTitle, resolvePage } from "./app";
import { layoutFor } from "./layouts";

/**
 * Render `page` to markup on the server (the render service's handler, see `ssr.tsx`): the same
 * pages, layouts, titles and element tree as the browser, so the client hydrates it without a
 * mismatch. The answer is `{ head, body }`; the Rust server keeps only `<title>`, `<meta>` and
 * `<link>` head elements and the markup inside the root element (docs/PAGES.md).
 */
export function renderPage(page: Page): Promise<InertiaAppSSRResponse> {
  return createInertiaApp({
    page,
    render: renderToString,
    resolve: (name) => resolvePage(name),
    layout: layoutFor,
    title: pageTitle,
    setup: ({ App, props }) => appTree(App as ComponentType<object>, props),
  });
}
