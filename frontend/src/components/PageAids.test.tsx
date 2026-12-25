import { act, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { pageFrame } from "../lib/theme";
import { PageAids } from "./PageAids";

it("shows what the page's design asks for, on pages whose kind shows designs", () => {
  const sent = { sheets: [], frame: "theme", hide_title: false, reading_bar: true, to_top: "ring" };
  const { container, rerender } = render(<PageAids {...pageFrame("item", sent)} />);
  expect(container.querySelector(".reading-bar")).toHaveAttribute("aria-hidden", "true");
  expect(screen.getByRole("link", { name: "Back to top" })).toHaveAttribute("href", "#top");
  expect(container.querySelector("circle")).not.toBeNull();
  rerender(<PageAids {...pageFrame("item", { ...sent, reading_bar: false, to_top: "words" })} />);
  expect(screen.getByRole("link")).toHaveTextContent("Back to top");
  expect(container.querySelector("svg, .reading-bar")).toBeNull();
  rerender(<PageAids {...pageFrame("item", { ...sent, to_top: "arrow" })} />);
  expect(container.querySelector("circle")).toBeNull();
  rerender(<PageAids {...pageFrame("item", { ...sent, reading_bar: "yes", to_top: "javascript:" })} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<PageAids {...pageFrame("account", sent)} />);
  expect(container).toBeEmptyDOMElement();
});

it("has the site's button on a page whose design does not say, and none where it says so", () => {
  expect(pageFrame("home", undefined, "ring").toTop).toBe("ring");
  expect(pageFrame("item", { sheets: [] }, "words").toTop).toBe("words");
  expect(pageFrame("item", { to_top: "none" }, "words").toTop).toBeUndefined();
  expect(pageFrame("account", undefined, "ring").toTop).toBeUndefined();
});

it("lists the boxes of the page that say what they are, and marks the one in the middle", async () => {
  let tell: (entries: { isIntersecting: boolean; target: Element }[]) => void = () => undefined;
  vi.stubGlobal("IntersectionObserver", class {
    constructor(told: typeof tell) { tell = told; }
    observe() { /* told below */ }
    disconnect() { /* nothing is kept */ }
  });
  render(
    <>
      <main>
        <div className="composition composition--designed">
          <div className="part-box" id="boats"><h2>Boats</h2></div>
          <section className="part-box" aria-label="Prices" />
          <div className="part-box">No title</div>
          <div className="part-box"><div className="composition composition--designed"><div className="part-box"><h2>Inside</h2></div></div></div>
        </div>
      </main>
      <PageAids {...pageFrame("item", { snaps: true, dots: true })} />
    </>,
  );
  expect(document.querySelector(".page-snaps")).not.toBeNull();
  const links = await screen.findAllByRole("link");
  expect(links.map((link) => [link.textContent, link.getAttribute("href")])).toEqual([["Boats", "#boats"], ["Prices", "#part-stop-2"], ["Inside", "#part-stop-4"]]);
  act(() => { tell([{ isIntersecting: true, target: document.getElementById("part-stop-2")! }]); });
  expect(screen.getByRole("link", { name: "Prices" })).toHaveAttribute("aria-current", "true");
  vi.unstubAllGlobals();
});
