/**
 * The demo has no server, but the designer asks one for things. It is answered here, in the page.
 *
 * The demo is served from the address of a real site, so a request that got out would carry the
 * cookies of whoever is signed in there. So nothing may get out: `shutOff` takes the page's ways to
 * the network away before the designer starts, and what it does not know is refused here, not passed
 * on. Only the demo's own files are still fetched, without cookies. The page's policy (`policy.ts`)
 * says the same once more, to the browser.
 */
import type { FileView, Paginated, UploadRules } from "../../types/contract";
import type { DesignedComposition, DesignEditProps } from "../../types/design";
import { fallbackMessages, messageId } from "../../lib/messages";
import { contentUrl } from "../../lib/routes";
import { setUploader } from "../../lib/upload";
import { StreamError } from "../../lib/stream";
import { OWN_URL } from "../own/backend";
import { PREFS_URL } from "../prefs/prefs";
import { broughtFile, FILES } from "./files";
import type { Keeper } from "./keep";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const refused = () => json({ error: { code: "forbidden", message: fallbackMessages().format(messageId("admin-design-demo-needs-site")) } }, 403);

const NO_UPLOADS: UploadRules = { allowed: false, max_bytes: 0, types: [], extensions: [], url: "" };

type Answers = Record<string, (body: Record<string, unknown>) => Response>;

/** What the designer may ask, by method and path. */
function answersOf(item: DesignEditProps["item"], keeper: Keeper): Answers {
  const base = contentUrl(item.entity_type, item.id, "design");
  const items = Object.values(FILES);
  const library: Paginated<FileView> = { items, total: items.length, limit: items.length, offset: 0 };
  return {
    [`POST ${base}/working-copy`]: ({ value }) => json({ saved_at: keeper.write(value as DesignedComposition).saved_at, conflict: false }),
    [`POST ${base}/render`]: () => json({ parts: {}, later: [], sheets: [] }),
    [`POST ${PREFS_URL}`]: () => json({ saved: true }),
    [`GET ${OWN_URL}`]: () => json({ starters: [] }),
    "GET /admin/references": () => json({ items: [] }),
    "GET /admin/media": () => json({ component: "Admin/Media/Index", props: { files: library, upload: NO_UPLOADS } }),
  };
}

const bodyOf = (init: RequestInit | undefined): Record<string, unknown> => {
  const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : null;
  return typeof body === "object" && body !== null ? (body as Record<string, unknown>) : {};
};

/** `fetch` for the demo: `own` is the address of its folder, and `load` the browser's `fetch` for the files in it. */
export function answering(item: DesignEditProps["item"], keeper: Keeper, own: URL, load: typeof fetch): typeof fetch {
  const answers = answersOf(item, keeper);
  return (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, own);
    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
    // The address as the browser reads it: no `..` is left in it.
    if (method === "GET" && url.origin === own.origin && url.pathname.startsWith(`${own.pathname}assets/`)) {
      return load(url.href, { credentials: "omit", redirect: "error" });
    }
    const key = `${method} ${url.pathname}`;
    const answer = url.origin === own.origin && Object.hasOwn(answers, key) ? answers[key] : undefined;
    try {
      return Promise.resolve(answer === undefined ? refused() : answer(bodyOf(init)));
    } catch {
      return Promise.resolve(refused());
    }
  };
}

/** Stands for a way to the network that the demo does not have. */
function Shut(): never {
  throw new Error("the demo sends nothing");
}
const SHUT = ["XMLHttpRequest", "WebSocket", "WebSocketStream", "WebTransport", "EventSource"] as const;

/** Take the network from `view`; the designer's requests are answered in the page from now on. */
export function shutOff(view: Window & typeof globalThis, item: DesignEditProps["item"], keeper: Keeper, own: URL): void {
  const put = (on: object, name: string, value: unknown) => {
    Object.defineProperty(on, name, { value, writable: false, configurable: false });
  };
  put(view, "fetch", answering(item, keeper, own, view.fetch.bind(view)));
  for (const name of SHUT) {
    put(view, name, Shut);
  }
  put(view.navigator, "sendBeacon", () => false);
  // Files are not sent either. The starters' drawings are here already.
  setUploader((_, file) => {
    const drawing = broughtFile(file.name);
    return drawing === undefined ? Promise.reject(new StreamError(fallbackMessages().format(messageId("admin-design-demo-own-files")), 403)) : Promise.resolve(drawing);
  });
}
