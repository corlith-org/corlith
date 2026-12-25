/**
 * How a part is drawn on the canvas: with the public page's own components, given what a public
 * page would be sent. The parts inside are drawn by the canvas, each on its own, so that a change
 * draws one part again.
 *
 * This is drawn in the frame: no global `document` or `window`, no `instanceof` of a DOM class.
 */
import { createContext, use, useMemo, type ComponentType, type ReactNode } from "react";
import "../../components/parts/basic/atHand";
import { PartView } from "../../components/parts/basic/Dressed";
import type { Drawing } from "../../components/parts/basic/drawing";
import { Runs } from "../../components/parts/basic/Runs";
import { RenderedNode } from "../../components/RenderTree";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import { own } from "../../lib/own";
import type { DesignedPart, DesignedRun, ShownLook } from "../../types/design";
import { KIND_NAMES } from "../store/words";
import { useCanvasFiles, useFilesContext } from "./files";
import { useRound } from "../../components/parts/live/round";
import { menuLinks } from "../../components/Pieces";
import { isLive, useLive } from "./live";
import { listsOf, mainFile, shownPart, textsOf, withPictures } from "./shown";

export interface DrawProps {
  /** The part without the parts inside it. */
  part: DesignedPart;
  /** Class names by area; `look.class` belongs on the outermost element. */
  look: ShownLook;
  /** Put on the outermost element: how the canvas finds the part. */
  mark: { "data-part": string };
  /** The parts inside, ready drawn: one for each column or item. */
  slots: readonly ReactNode[];
  /** While the text is edited in place: what stands where text `index` of the part does. */
  words?: (index: number) => ReactNode;
  /** Which of `slots` is shown, where one is at a time. */
  opened?: number;
}

export type DrawPart = ComponentType<DrawProps>;

/** The texts that are being edited, and what stands in the place of each. */
interface Edited {
  texts: readonly (readonly DesignedRun[])[];
  words: (index: number) => ReactNode;
}
const EditedContext = createContext<Edited | null>(null);

/**
 * Runs, or the editor of them. One component for both and for good: another one after each key
 * press would be a new editor, without the caret.
 */
function CanvasRuns({ runs }: { runs: readonly DesignedRun[] }) {
  const edited = use(EditedContext);
  const index = edited?.texts.indexOf(runs) ?? -1;
  return edited === null || index < 0 ? <Runs runs={runs} /> : edited.words(index);
}

export function RealPart({ part, look, mark, slots, words, opened }: DrawProps): ReactNode {
  const t = useT();
  const nameOfItem = t(KIND_NAMES.embed);
  const { devices } = useCanvasFiles();
  const live = useLive(part);
  const round = useRound();
  const made = useMemo(() => shownPart(part, nameOfItem, devices), [part, nameOfItem, devices]);
  const shown = live ?? made;
  const files = useFilesContext();
  const file = mainFile(part);
  if (shown === null || (file !== undefined && own(files.media, file) === undefined)) {
    return <OtherPart part={part} look={look} mark={mark} slots={slots} nothing={live === null} />;
  }
  if ((shown.part === "menu" && menuLinks(round.layout?.menus, shown.menu).length === 0) || (shown.part === "trail" && (round.layout?.breadcrumbs.length ?? 0) < 2)) {
    // Drawn as nothing on the page, which could not be found or pressed here.
    return <OtherPart part={part} look={look} mark={mark} slots={slots} nothing />;
  }
  const context = withPictures(files, part, look.behind);
  const lists = listsOf(shown);
  const drawing: Drawing = {
    context,
    leaf: (node, picture) => <RenderedNode node={node} context={context} picture={picture} />,
    first: undefined,
    share: 1,
    parts: (list) => slots[lists.indexOf(list)],
    Runs: CanvasRuns,
    canvas: { mark, words: part.kind === "button" ? words?.(0) : undefined, opened },
  };
  const drawn = <PartView part={{ ...shown, look }} drawing={drawing} />;
  // Always round it, so that beginning to edit draws nothing anew; and none of the parts inside is edited with this one.
  return <EditedContext value={words === undefined ? null : { words, texts: textsOf(part) }}>{drawn}</EditedContext>;
}

/** A part a later package of work draws, one of a file nothing is known of, or one that shows visitors `nothing`. */
function OtherPart({ part, look, mark, slots, nothing }: DrawProps & { nothing: boolean }): ReactNode {
  const t = useT();
  return (
    <div {...mark} className={cx("canvas-card", look.class)} aria-label={look.label}>
      <p className="canvas-card__name">{t(KIND_NAMES[part.kind])}</p>
      {isLive(part) && <p>{t(nothing ? "admin-design-live-nothing" : "admin-design-live-looking")}</p>}
      {slots}
    </div>
  );
}
