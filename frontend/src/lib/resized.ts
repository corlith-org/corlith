/**
 * Tells `told` when `element` has another size, in the frame after: what it reads of the page
 * makes the browser lay it out, and that must not change a size while sizes are being told
 * (WebKit does so while a stylesheet is still coming, and reports an error on the page). Returns
 * what ends it.
 */
export function whenResized(element: Element, told: () => void): () => void {
  const view = element.ownerDocument.defaultView as (Window & { ResizeObserver?: typeof ResizeObserver }) | null;
  if (!view?.ResizeObserver) {
    return () => undefined;
  }
  let frame: number | undefined;
  const sizes = new view.ResizeObserver(() => {
    frame ??= view.requestAnimationFrame(() => {
      frame = undefined;
      told();
    });
  });
  sizes.observe(element);
  return () => {
    sizes.disconnect();
    if (frame !== undefined) {
      view.cancelAnimationFrame(frame);
    }
  };
}
