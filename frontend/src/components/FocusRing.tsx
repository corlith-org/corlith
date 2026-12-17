import { useEffect, useRef, type RefObject } from "react";

/** Pixels between the focused element's box and the ring: room for its own accent outline. */
export const RING_GAP = 5;

/** Whether `element` shows keyboard focus (`:focus-visible`, where the browser knows it). */
export function showsFocus(element: Element): boolean {
  try {
    return element.matches(":focus-visible");
  } catch {
    return true;
  }
}

/**
 * Corlith's keyboard focus indicator on public pages, drawn **outside** the themed subtree
 * (fifteenth review F3, F16): a two-tone ring (white inside black, so one of them contrasts
 * with whatever is under it) laid over the focused element's box, in an element no theme rule
 * can select (theme stylesheets are scoped to the themed root), clip (its ancestors are
 * outside that root) or cover (the root is its own stacking context below the ring, held by
 * the `corlith-protect` layer). It follows the element while it moves and hides when focus
 * leaves the root or is not keyboard focus. Positions are set through the CSSOM: nothing in the
 * markup needs a style attribute.
 */
export function FocusRing({ root }: { root: RefObject<HTMLElement | null> }) {
  const ring = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let frame = 0;
    let target: HTMLElement | null = null;
    const hide = () => {
      cancelAnimationFrame(frame);
      target = null;
      if (ring.current) {
        ring.current.hidden = true;
      }
    };
    const place = () => {
      const element = ring.current;
      if (element === null || target === null || !target.isConnected) {
        hide();
        return;
      }
      const box = target.getBoundingClientRect();
      element.style.setProperty("transform", `translate(${String(box.left - RING_GAP)}px, ${String(box.top - RING_GAP)}px)`);
      element.style.setProperty("width", `${String(box.width + 2 * RING_GAP)}px`);
      element.style.setProperty("height", `${String(box.height + 2 * RING_GAP)}px`);
      element.hidden = false;
      frame = requestAnimationFrame(place);
    };
    const follow = (focused: EventTarget | null) => {
      cancelAnimationFrame(frame);
      // The page's main region takes focus only to move the reading position: no ring.
      if (focused instanceof HTMLElement && focused.tagName !== "MAIN" && root.current?.contains(focused) && showsFocus(focused)) {
        target = focused;
        place();
      } else {
        hide();
      }
    };
    const onFocusIn = (event: FocusEvent) => {
      follow(event.target);
    };
    // Keyboard focus that arrived before the page was hydrated (a server-rendered page is
    // usable before its script runs) is ringed as soon as the ring is live.
    follow(document.activeElement);
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("focusout", hide);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("focusout", hide);
      cancelAnimationFrame(frame);
    };
  }, [root]);
  return <div ref={ring} className="corlith-focus-ring" aria-hidden="true" hidden />;
}
