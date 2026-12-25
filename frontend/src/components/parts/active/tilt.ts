/** Parts that lean towards the mouse. Not for a finger or a pen, and not where less motion is asked for. */
import { LESS_MOTION } from "../basic/switch";

/** Degrees at the edge of a part. */
const MOST = 7;

/** Lean the parts in `root` with the class `tilts`; what ends it. */
export function watchTilting(root: Element): () => void {
  const view = root.ownerDocument.defaultView;
  const less = view?.matchMedia(LESS_MOTION);
  const parts = Array.from(root.querySelectorAll<HTMLElement>(".tilts"));
  const lean = (event: PointerEvent) => {
    const part = event.currentTarget as HTMLElement;
    if (event.pointerType !== "mouse" || less?.matches === true) {
      return;
    }
    const { left, top, width, height } = part.getBoundingClientRect();
    // From -1 at one edge to 1 at the other.
    const across = Math.min(1, Math.max(-1, ((event.clientX - left) / (width || 1)) * 2 - 1));
    const down = Math.min(1, Math.max(-1, ((event.clientY - top) / (height || 1)) * 2 - 1));
    const far = Math.min(1, Math.hypot(across, down));
    part.style.rotate = far === 0 ? "" : `${(-down).toFixed(2)} ${across.toFixed(2)} 0 ${(far * MOST).toFixed(1)}deg`;
  };
  const rest = (event: PointerEvent) => {
    (event.currentTarget as HTMLElement).style.rotate = "";
  };
  for (const part of parts) {
    part.addEventListener("pointermove", lean);
    part.addEventListener("pointerleave", rest);
  }
  return () => {
    for (const part of parts) {
      part.removeEventListener("pointermove", lean);
      part.removeEventListener("pointerleave", rest);
      part.style.rotate = "";
    }
  };
}
