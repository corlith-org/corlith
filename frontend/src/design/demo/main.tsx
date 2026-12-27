/**
 * The Page Designer for everybody, without an account: a page of static files that anyone can host.
 * It is the site's own designer. What a site would answer is answered here (`answers.ts`), and what
 * the visitor makes stays in their browser (`keep.ts`). Built by `vite.demo.config.ts`.
 */
import type { Page } from "@inertiajs/core";
import { createInertiaApp, router } from "@inertiajs/react";
import { StrictMode, type ComponentType } from "react";
import { createRoot } from "react-dom/client";
import "../../styles/tokens.css";
import "../../styles/app.css";
import { MessagesProvider } from "../../hooks/useMessages";
import { DesignLayout } from "../../layouts/DesignLayout";
import { catalogueHref, loadMessages, setFallbackMessages } from "../../lib/messages";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { TrialProvider, type Trial } from "../trial";
import { shutOff } from "./answers";
import "./demo.css";
import { Keeper } from "./keep";
import { ABOUT_URL } from "./links";
import { Failed, Rescue, trialOf } from "./parts";
import { demoProps, ITEM, SHARED } from "./props";
import { samplePage } from "./sample";

const sheetHref = (name: string) => document.querySelector<HTMLLinkElement>(`link[data-canvas-sheet="${name}"]`)?.href ?? "";

async function start(): Promise<void> {
  const own = new URL(".", document.baseURI);
  const messages = await loadMessages(catalogueHref(document), "en");
  setFallbackMessages(messages);
  const keeper = new Keeper();
  shutOff(window, ITEM, keeper, own);
  // The designer's own links lead to an admin there is none of.
  router.on("before", () => false);
  const again = () => {
    keeper.forget();
    window.location.reload();
  };
  const trial: Trial = {
    title: messages.format("admin-design-demo-title"),
    back: { href: ABOUT_URL, label: messages.format("admin-design-demo-back") },
    saveAfter: 300,
    ...trialOf(keeper, again),
  };
  const page = {
    component: "Admin/Design/Edit",
    props: { ...SHARED, ...demoProps(keeper.read()?.value ?? samplePage(), { tokens: sheetHref("tokens"), theme: sheetHref("theme") }, own.href) },
    url: window.location.pathname,
    version: null,
    flash: {},
    rescuedProps: [],
    encryptHistory: false,
    clearHistory: false,
  } as unknown as Page;
  await createInertiaApp({
    page: page as never,
    resolve: () => DesignEdit as ComponentType,
    layout: () => DesignLayout,
    title: (title) => title,
    http: { request: () => Promise.reject(new Error("the demo sends nothing")) },
    progress: false,
    setup({ el, App, props }) {
      createRoot(el).render(
        <StrictMode>
          <MessagesProvider messages={messages}>
            <Rescue fallback={<Failed again={again} />}>
              <TrialProvider value={trial}>
                <App {...props} />
              </TrialProvider>
            </Rescue>
          </MessagesProvider>
        </StrictMode>,
      );
    },
  });
}

start().catch((error: unknown) => {
  console.error(error);
  document.querySelector<HTMLElement>(".demo-waiting")?.remove();
  document.querySelector<HTMLElement>(".demo-broken")?.removeAttribute("hidden");
});
