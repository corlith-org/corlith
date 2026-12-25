import { render } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PageMeasure } from "../types/contract";
import { measurePage, MEASURED_URL, tell } from "./measure";

const all: PageMeasure[] = [
  { plugin: "goals", name: "partner", what: "clicks", pattern: "partner.example" },
  { plugin: "goals", name: "shop", what: "clicks", pattern: "/shop" },
  { plugin: "goals", name: "files", what: "downloads" },
  { plugin: "goals", name: "away", what: "outside_links" },
  { plugin: "goals", name: "sent", what: "submissions" },
  { plugin: "goals", name: "depth", what: "scroll_depth" },
];

const beacon = vi.fn<(url: string, body: Blob) => boolean>(() => true);

async function sent(index: number): Promise<unknown> {
  const [url, body] = beacon.mock.calls[index] ?? [];
  expect(url).toBe(MEASURED_URL);
  const text = await new Promise<string>((resolve) => {
    const reader = new FileReader();
    reader.onload = () => {
      resolve(typeof reader.result === "string" ? reader.result : "");
    };
    reader.readAsText(body ?? new Blob());
  });
  return JSON.parse(text) as unknown;
}

beforeEach(() => {
  beacon.mockClear();
  Object.defineProperty(navigator, "sendBeacon", { value: beacon, configurable: true });
  Object.defineProperty(document.documentElement, "scrollHeight", { value: window.innerHeight * 2, configurable: true });
  document.body.addEventListener("click", stay);
  document.body.addEventListener("submit", stay);
});

afterEach(() => {
  measurePage("", []);
  document.body.removeEventListener("click", stay);
  document.body.removeEventListener("submit", stay);
});

/** No click leaves the page; one on a button still sends its form. */
function stay(event: Event): void {
  if (!(event.target instanceof HTMLButtonElement)) {
    event.preventDefault();
  }
}

it("counts what was declared, and sends it once the page is left", async () => {
  render(
    <>
      <a id="partner" href="https://partner.example/offer?ref=me">
        <b>Offer</b>
      </a>
      <a id="shop" href="/shop/shoes">
        Shoes
      </a>
      <a id="file" href="/files/1">
        List
      </a>
      <a id="mail" href="mailto:ann@example.com">
        Ann
      </a>
      <form id="search">
        <button>Find</button>
      </form>
      <form id="ask" method="post">
        <button>Ask</button>
      </form>
    </>,
  );
  measurePage("/about", all);
  for (const id of ["partner", "partner", "shop", "file", "mail"]) {
    document.querySelector<HTMLElement>(`#${id}`)?.click();
  }
  document.querySelector<HTMLElement>("#search button")?.click();
  document.querySelector<HTMLElement>("#ask button")?.click();
  expect(beacon).not.toHaveBeenCalled();
  measurePage("/next", all);
  const found = (measure: string, value: number) => ({ plugin: "goals", measure, value });
  expect(await sent(0)).toEqual({
    path: "/about",
    found: [found("partner", 2), found("shop", 1), found("files", 1), found("away", 2), found("sent", 1), found("depth", 50)],
    pieces: [],
  });
});

it("tells how far was read once for each page, and nothing where nothing is measured", async () => {
  measurePage("/long", all);
  tell();
  tell();
  expect(beacon).toHaveBeenCalledTimes(1);
  expect(await sent(0)).toEqual({ path: "/long", found: [{ plugin: "goals", measure: "depth", value: 50 }], pieces: [] });
  measurePage("/plain", []);
  tell();
  expect(beacon).toHaveBeenCalledTimes(1);
});

it("tells of what is done with a piece whose plugin asks, and not of what others show in it", async () => {
  render(
    <>
      <section data-counted="chat button here">
        <a id="write" href="/contact">
          Write
        </a>
        <button id="close" type="button" data-dismiss="">
          Close
        </button>
        <form method="post">
          <button id="send">Send</button>
        </form>
        <div className="ui-piece">
          <a id="inner" href="/elsewhere">
            Elsewhere
          </a>
        </div>
        <dialog className="ui-popup" />
      </section>
      <a id="outside" href="/other">
        Other
      </a>
    </>,
  );
  measurePage("/pieces", [], true);
  for (const id of ["write", "write", "close", "send", "inner", "outside"]) {
    document.querySelector<HTMLElement>(`#${id}`)?.click();
  }
  document.querySelector("dialog")?.dispatchEvent(new Event("close"));
  tell();
  const done = (interaction: string, value: number) => ({ plugin: "chat", piece: "button", placement: "here", interaction, value });
  expect(await sent(0)).toEqual({ path: "/pieces", found: [], pieces: [done("click", 2), done("dismiss", 2), done("submit", 1)] });
});
