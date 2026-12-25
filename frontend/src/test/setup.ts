import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";
import { setFallbackWords } from "../components/document/context";
import { setFallbackMessages } from "../lib/messages";
import ENGLISH_WORDS from "./catalogues/en.document.json";
import { resetHarness } from "./harness";
import { ENGLISH } from "./messages";

import type * as InertiaReactModule from "@inertiajs/react";

type InertiaReact = typeof InertiaReactModule;

// jsdom does not implement modal dialogs; emulate the parts the components use. (Server
// render tests run in the `node` environment, which has no DOM at all.)
const hasDialog = typeof HTMLDialogElement !== "undefined";
if (hasDialog && typeof HTMLDialogElement.prototype.showModal !== "function") {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
}
if (hasDialog && typeof HTMLDialogElement.prototype.close !== "function") {
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    if (this.hasAttribute("open")) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    }
  };
}

// Pages read their page object through `usePage`, which needs the provider that
// `createInertiaApp` mounts. Tests supply the page object from the harness instead, and
// `<Head>` (which needs the head manager) writes `document.title` so titles are testable.
vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<InertiaReact>();
  const harness = await import("./harness");
  return { ...actual, usePage: harness.usePageStub, Head: harness.HeadStub };
});

// Stylesheets are not built for tests: the parts' have addresses all the same.
vi.mock("../styles/parts-basic.css?url", () => ({ default: "/build/assets/parts-basic.css" }));
vi.mock("../styles/parts-shared.css?url", () => ({ default: "/build/assets/parts-shared.css" }));
vi.mock("../styles/parts-active.css?url", () => ({ default: "/build/assets/parts-active.css" }));
vi.mock("../styles/parts-values.css?url", () => ({ default: "/build/assets/parts-values.css" }));
vi.mock("../styles/motion.css?url", () => ({ default: "/build/assets/motion.css" }));
vi.mock("../styles/parts-live.css?url", () => ({ default: "/build/assets/parts-live.css" }));

// Components format with the page's catalogue; outside a provider (every unit test) that is
// the English catalogue compiled from the Fluent sources (`cargo xtask catalogues`).
setFallbackMessages(ENGLISH);
setFallbackWords(ENGLISH_WORDS);

afterEach(() => {
  cleanup();
  resetHarness();
  setFallbackMessages(ENGLISH);
});
