/**
 * What happens when a part comes into the window. Every part is there without this: only what is
 * still below the window when the script comes is made to wait, and plays as it arrives.
 */
import { LESS_MOTION, queryOf } from "../basic/switch";

/**
 * Tell when `element` arrives. `waits` is called with the first frame that is drawn, or never: where
 * less motion is asked for, for what is already in the window (it would vanish and come again), and
 * in a page that draws no frames (a tab in the background), nothing happens, and the part is there.
 * `edge`: how far from the window's lower edge it counts as arrived.
 */
export function whenItArrives(element: Element, waits: () => void, comes: () => void, edge = "-8%"): () => void {
  const view = element.ownerDocument.defaultView;
  if (view === null || !("IntersectionObserver" in view) || view.matchMedia(LESS_MOTION).matches) {
    return () => undefined;
  }
  const watch = new view.IntersectionObserver(
    (entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        watch.disconnect();
        comes();
      }
    },
    { rootMargin: `0px 0px ${edge} 0px` },
  );
  const request = view.requestAnimationFrame(() => {
    if (element.getBoundingClientRect().top >= view.innerHeight) {
      waits();
      watch.observe(element);
    }
  });
  return () => {
    view.cancelAnimationFrame(request);
    watch.disconnect();
  };
}

/** Whether the design says that `part` stands still in a window this wide (`motion-not-<least>-<most>`, `scrolls-not-…`). */
function standsStill(part: Element, what: "motion" | "scrolls"): boolean {
  return Array.from(part.classList).some((name) => {
    const [, kind, min, max] = /^(motion|scrolls)-not-(\d*)-(\d*)$/.exec(name) ?? [];
    return kind === what && part.ownerDocument.defaultView?.matchMedia(queryOf({ ...(min ? { min: Number(min) } : {}), ...(max ? { max: Number(max) } : {}) })).matches === true;
  });
}

/** Keep the parts still that do not follow the scrolling in a window this wide, also when it changes. */
function keepStill(root: Element): () => void {
  const parts = Array.from(root.querySelectorAll(".scrolls--scripted"));
  const view = root.ownerDocument.defaultView;
  if (view === null || parts.length === 0) {
    return () => undefined;
  }
  const look = () => {
    for (const part of parts) {
      part.classList.toggle("scrolls--still", standsStill(part, "scrolls"));
    }
  };
  look();
  view.addEventListener("resize", look);
  return () => {
    view.removeEventListener("resize", look);
  };
}

/** Draw `icon` again each time it comes into view; it is finished until it has been out of it. */
function drawEachTime(icon: Element): () => void {
  const view = icon.ownerDocument.defaultView;
  if (view === null || !("IntersectionObserver" in view) || view.matchMedia(LESS_MOTION).matches) {
    return () => undefined;
  }
  const watch = new view.IntersectionObserver((entries) => {
    const seen = entries.at(-1)?.isIntersecting === true;
    if (seen) {
      icon.classList.replace("draws--waits", "draws--now");
    } else {
      icon.classList.remove("draws--now");
      icon.classList.add("draws--waits");
    }
  });
  watch.observe(icon);
  return () => {
    watch.disconnect();
  };
}

/** Play the movements and drawings in `root` that wait for the script; what ends them. */
export function watchArrivals(root: Element): () => void {
  const parts = Array.from(root.querySelectorAll(".motion--scripted")).filter((part) => !standsStill(part, "motion"));
  const icons = Array.from(root.querySelectorAll(".draws--seen"));
  const once = (part: Element, name: "motion" | "draws") =>
    whenItArrives(
      part,
      () => {
        part.classList.add(`${name}--waits`);
      },
      () => {
        part.classList.replace(`${name}--waits`, `${name}--now`);
      },
    );
  const ends = [keepStill(root), ...parts.map((part) => once(part, "motion")), ...icons.map((icon) => (icon.classList.contains("draws--again") ? drawEachTime(icon) : once(icon, "draws")))];
  return () => {
    for (const end of ends) {
      end();
    }
  };
}
