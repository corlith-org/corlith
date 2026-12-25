import { createServer, request } from "node:http";
import type { AddressInfo } from "node:net";
import type { Page } from "@playwright/test";
import { test as base } from "./support";

/** How late each answer comes on the slow line: much longer than a page takes to be drawn. */
const LATE_MS = 2_000;

/**
 * What lies between the browser and the server. A real one: answers that Playwright's `route` gives
 * turn the HTTP cache off, and Chromium still judges a page by the headers the server sent.
 */
interface Line {
  state: "fast" | "slow" | "down";
  /** What the server was asked for, in order: method and path. Without pictures, which a page asks for when it likes. */
  asked: string[];
  /** Keep the answer to the next such request (method and path) on the line until it is let go. */
  hold: (request: string) => HeldAnswer;
  /**
   * The browser may keep pages whole, as one does that sees nothing against it in `no-store`.
   * With the server's own headers Chromium keeps none of these pages: a cookie changed since, which
   * the session's does when it is renewed. So what is shown on this line holds for a browser that
   * keeps more than Chromium does.
   */
  keepsWhole: boolean;
}

/** An answer whose place in the order of things a test decides, whatever the speed of the machine. */
export interface HeldAnswer {
  /** The server has given it; the browser does not know. */
  given: Promise<void>;
  /** The browser is to have it now. */
  letGo: () => void;
}

interface Waiting {
  request: string;
  give: () => void;
  goes: Promise<void>;
}

interface Fixtures {
  /** The answers to keep, in the order in which they were asked for. */
  waiting: Waiting[];
  keepsWhole: boolean;
  line: Line;
}

/** A promise with what fulfils it. */
function signal(): { done: Promise<void>; say: () => void } {
  let say: () => void = () => undefined;
  const done = new Promise<void>((resolve) => {
    say = resolve;
  });
  return { done, say };
}

export const test = base.extend<Fixtures>({
  keepsWhole: [false, { option: true }],
  // eslint-disable-next-line no-empty-pattern
  waiting: async ({}, provide) => {
    await provide([]);
  },
  line: async ({ keepsWhole, waiting }, provide) => {
    const hold = (request: string): HeldAnswer => {
      const [given, goes] = [signal(), signal()];
      waiting.push({ request, give: given.say, goes: goes.done });
      return { given: given.done, letGo: goes.say };
    };
    await provide({ state: "fast", asked: [], hold, keepsWhole });
  },
  baseURL: async ({ baseURL, line, waiting }, provide) => {
    const target = new URL(baseURL ?? "http://127.0.0.1:8080");
    let own = "";
    const proxy = createServer((incoming, outgoing) => {
      if (line.state === "down") {
        incoming.socket.destroy();
        return;
      }
      const headers = { ...incoming.headers, host: target.host };
      for (const name of ["origin", "referer"] as const) {
        const from = headers[name];
        if (from !== undefined) {
          headers[name] = from.replace(own, target.origin);
        }
      }
      const { url: path, method } = incoming;
      const asked = `${method ?? ""} ${path ?? ""}`;
      if (headers["sec-fetch-dest"] !== "image") {
        line.asked.push(asked);
      }
      const at = waiting.findIndex(({ request }) => request === asked);
      const [held] = at < 0 ? [] : waiting.splice(at, 1);
      // As the line is now, not when the answer comes.
      const late = line.state === "slow" ? LATE_MS : 0;
      const passedOn = request(target, { path, method, headers }, (answer) => {
        const back = { ...answer.headers };
        for (const name of ["location", "x-inertia-location"]) {
          const to = back[name];
          if (typeof to === "string") {
            back[name] = to.replace(target.origin, own);
          }
        }
        if (line.keepsWhole && back["cache-control"]?.includes("no-store")) {
          back["cache-control"] = "private, no-cache";
        }
        const deliver = () => {
          outgoing.writeHead(answer.statusCode ?? 502, back);
          answer.pipe(outgoing);
        };
        if (held === undefined) {
          setTimeout(deliver, late);
        } else {
          held.give();
          void held.goes.then(deliver);
        }
      });
      passedOn.on("error", () => outgoing.destroy());
      incoming.pipe(passedOn);
    });
    await new Promise<void>((resolve) => {
      proxy.listen(0, target.hostname, resolve);
    });
    own = `${target.protocol}//${target.hostname}:${String((proxy.address() as AddressInfo).port)}`;
    await provide(own);
    proxy.closeAllConnections();
    proxy.close();
  },
});

/**
 * What the browser presents of `page`: the frames themselves, as a screen recording has them. The
 * style of an element does not tell that: a page out of the back/forward cache is first shown as
 * it was last drawn, whatever was hidden since (sixtieth review BA1).
 */
export interface Recording {
  /** Wait until the marked page, which is there, has been presented. */
  presented(): Promise<void>;
  /** Judge the frames from here on. */
  restart(): void;
  /** For each frame presented since, whether the marked page was in it. */
  marked(): Promise<boolean[]>;
}

/**
 * Record `page`. Marked is what it shows of an account at `path`: a patch, by which its frames can
 * be told from others, is there for as long as the frame around the page offers to log out, in each
 * document at that address (sixty-third review BD2), and is hidden as the page is. An account whose
 * name is `next` is not meant.
 */
export async function recording(page: Page, path: string, next = ""): Promise<Recording> {
  const context = page.context();
  await page.addInitScript(
    ([path, next]) => {
      let patch: HTMLElement | null = null;
      new MutationObserver(() => {
        const [header] = document.getElementsByTagName("header");
        const account = [...(header?.querySelectorAll("button") ?? [])].some(({ textContent }) => textContent === "Log out");
        const marked = location.pathname === path && account && (next === "" || !header?.textContent.includes(next));
        if (!marked) {
          patch?.remove();
          patch = null;
        } else if (patch === null) {
          patch = document.createElement("div");
          Object.assign(patch.style, { position: "fixed", inset: "0 0 auto 0", height: "100px", background: "rgb(255, 0, 255)", zIndex: "9999" });
          patch.className = "test-patch";
          // The page can still be used.
          patch.style.pointerEvents = "none";
          document.body.append(patch);
        }
      }).observe(document, { childList: true, subtree: true, characterData: true });
    },
    [path, next] as const,
  );
  const session = await context.newCDPSession(page);
  let frames: string[] = [];
  session.on("Page.screencastFrame", ({ data, sessionId }) => {
    frames.push(data);
    // The page may be closed by now.
    void session.send("Page.screencastFrameAck", { sessionId }).catch(() => undefined);
  });
  await session.send("Page.startScreencast", { format: "png", everyNthFrame: 1 });
  // Reads the pictures, away from the site's content policy.
  const reader = await context.newPage();
  return {
    presented: async () => {
      await page.locator(".test-patch").waitFor();
      await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    },
    restart: () => {
      frames = [];
    },
    marked: () =>
      reader.evaluate(async (pictures) => {
        const seen: boolean[] = [];
        for (const picture of pictures) {
          const image = new Image();
          image.src = `data:image/png;base64,${picture}`;
          await image.decode();
          const context = new OffscreenCanvas(image.width, image.height).getContext("2d");
          if (context === null) {
            throw new Error("no canvas to read the frames with");
          }
          context.drawImage(image, 0, 0);
          const { data } = context.getImageData(0, 0, image.width, image.height);
          let patch = 0;
          for (let at = 0; at < data.length; at += 4) {
            if ((data[at] ?? 0) > 230 && (data[at + 1] ?? 255) < 30 && (data[at + 2] ?? 0) > 230) {
              patch += 1;
            }
          }
          seen.push(patch > 1000);
        }
        return seen;
      }, frames),
  };
}
