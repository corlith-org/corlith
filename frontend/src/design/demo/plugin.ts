/**
 * What the demo's build adds to what Vite makes of its code: the theme's two sheets for the
 * canvas, the catalogue cut down to the code's messages, and in the page's head their addresses
 * and the content security policy.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Plugin } from "vite";
import { oneLayer } from "../../../e2e/design-proofs/layers.ts";
import type { CatalogueData } from "../../lib/messages.ts";
import { trimmed } from "./catalogue.ts";
import { demoPolicy } from "./policy.ts";

const FRONTEND = join(import.meta.dirname, "../../..");
const THEME = join(FRONTEND, "../crates/corlith-design/samples/themes/harbour.json");
const CATALOGUE = join(FRONTEND, "src/test/catalogues/en.admin.json");

/** Where the built page finds what the plugin emits, relative to the demo's folder. */
export interface Addresses {
  messages: string;
  tokens: string;
  theme: string;
}

/** Harbour's sheets as a site serves them: in the layer that Corlith's own look is in. */
export function canvasSheets(): { tokens: string; theme: string } {
  const harbour = JSON.parse(readFileSync(THEME, "utf8")) as { tokens: string; stylesheet: string };
  const { tokens, theme } = oneLayer({ app: "", tokens: harbour.tokens, theme: harbour.stylesheet });
  return { tokens, theme };
}

/**
 * `html` with the policy and the three addresses before its first link or script: a policy in a
 * page governs only what comes after it.
 */
export function withHead(html: string, addresses: Addresses): string {
  const at = html.search(/<(?:link|script)\b/);
  if (at < 0) {
    throw new Error("the demo's page has no link or script to put its policy before");
  }
  const tags = [
    `<meta http-equiv="Content-Security-Policy" content="${demoPolicy()}">`,
    `<link rel="preload" as="fetch" data-messages href="${addresses.messages}" crossorigin>`,
    `<link rel="prefetch" as="style" data-canvas-sheet="tokens" href="${addresses.tokens}">`,
    `<link rel="prefetch" as="style" data-canvas-sheet="theme" href="${addresses.theme}">`,
  ];
  return `${html.slice(0, at)}${tags.join("\n    ")}\n    ${html.slice(at)}`;
}

export function demoPlugin(): Plugin {
  return {
    name: "corlith-design-demo",
    apply: "build",
    enforce: "post",
    generateBundle: {
      // After the page and every script are in the bundle.
      order: "post",
      handler(_options, bundle) {
        const page = bundle["index.html"];
        if (page?.type !== "asset") {
          throw new Error("the demo's build made no index.html");
        }
        const code = Object.values(bundle).flatMap((file) => (file.type === "chunk" ? [file.code] : []));
        const catalogue = JSON.parse(readFileSync(CATALOGUE, "utf8")) as CatalogueData;
        // Vite puts a hash of the content in each name.
        const emit = (name: string, source: string) => `./${this.getFileName(this.emitFile({ type: "asset", name, source }))}`;
        const sheets = canvasSheets();
        page.source = withHead(String(page.source), {
          messages: emit("messages.json", JSON.stringify(trimmed(catalogue, code))),
          tokens: emit("tokens.css", sheets.tokens),
          theme: emit("theme.css", sheets.theme),
        });
      },
    },
  };
}
