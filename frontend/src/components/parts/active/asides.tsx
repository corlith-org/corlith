/**
 * Parts whose inside is not in the way: a box with two sides, a panel at the side, and a hint. As
 * those of `holders.tsx`, whose notes hold here too.
 */
import { useEffect, useId, useRef, useState, type MouseEvent } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import type { ShownDesignedPart } from "../../../types/design";
import { useHydrated } from "../../display";
import { Icon, type Of, type PartProps } from "../basic";
import { opens, Title } from "../basic/switch";

// Two sides ----------------------------------------------------------------------------------

function Flip({ part, drawing, root, behind }: PartProps<Of<"flip">>) {
  const t = useT();
  const [pressed, setPressed] = useState(false);
  const { canvas } = drawing;
  // Pointing at it turns it once scripts run; without them both sides are there.
  const live = useHydrated() && canvas === undefined;
  const turned = canvas === undefined ? pressed : canvas.opened === 1;
  const areas = part.look?.areas;
  return (
    <div {...root} className={cx(root.className, `part-flip--${part.turns}`, turned && "part-flip--turned", live && "part-flip--live")}>
      {behind}
      <div className="part-flip__sides">
        {part.items.map((item, index) => (
          <div key={index} className={cx("part-flip__side", index === 1 && "part-flip__side--back", index === 1 ? areas?.back : areas?.front)}>
            {(item.title !== "" || item.icon) && (
              <p className="part-flip__title">
                <Title item={item} />
              </p>
            )}
            {drawing.parts(item.parts)}
          </div>
        ))}
      </div>
      <button type="button" className="part-tool part-flip__button" aria-pressed={turned} aria-label={t("parts-turn")} {...opens(drawing, turned ? 0 : 1)} onClick={() => { setPressed(!turned); }}>
        <Icon icon={{ name: part.turns === "sideways" ? "chevron-right" : "chevron-up" }} />
      </button>
    </div>
  );
}

// A panel at the side ------------------------------------------------------------------------

/**
 * A dialog that lies over the page. Without scripts the button opens it all the same, as the
 * browser's own popover; with them it is modal: the focus stays in it, and comes back.
 */
function SidePanel({ part, drawing, root }: PartProps<Of<"side_panel">>) {
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  const { canvas } = drawing;
  const here = canvas !== undefined && canvas.opened === 0;
  const popover = canvas === undefined ? { popover: "auto" as const } : {};
  const target = (action: "show" | "hide") => (canvas === undefined ? { popoverTarget: id, popoverTargetAction: action } : {});
  const show = (event: MouseEvent) => {
    event.preventDefault();
    dialog.current?.showModal();
    setOpen(true);
  };
  const close = (event: MouseEvent) => {
    event.preventDefault();
    dialog.current?.close();
  };
  return (
    <>
      <button type="button" {...root} aria-haspopup="dialog" aria-expanded={canvas === undefined ? open : here} {...target("show")} {...opens(drawing, here ? -1 : 0)} onClick={show}>
        {part.icon && <Icon icon={part.icon} />}
        <span>{part.button}</span>
      </button>
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/click-events-have-key-events -- a press beside the panel; the keyboard has Escape and the button */}
      <dialog
        ref={dialog}
        id={id}
        {...popover}
        aria-label={part.label}
        {...(canvas && { "data-inside": canvas.mark["data-part"] })}
        className={cx("part-side-panel", `part-side-panel--${part.side}`, here && "part-side-panel--here", part.look?.areas?.panel)}
        onClose={() => { setOpen(false); }}
        onClick={(event) => {
          // On what is round it, or away to somewhere on this page or another.
          if (event.target === event.currentTarget ? isBeside(event) : (event.target as Element).closest("a[href]") !== null) {
            dialog.current?.close();
          }
        }}
      >
        <button type="button" className="part-tool part-side-panel__close" aria-label={t("common-close")} {...target("hide")} {...opens(drawing, -1)} onClick={close}>
          <Icon icon={{ name: "cross" }} />
        </button>
        {drawing.parts(part.parts)}
      </dialog>
    </>
  );
}

/** Whether a press on the dialog's element was on its backdrop, which is outside its box. */
function isBeside({ clientX, clientY, currentTarget }: MouseEvent): boolean {
  const { left, right, top, bottom } = currentTarget.getBoundingClientRect();
  return clientX < left || clientX >= right || clientY < top || clientY >= bottom;
}

// A hint -------------------------------------------------------------------------------------

/** Whether something in `parts` takes the focus by itself: known from the page's data, so the server knows it too. */
const takesFocus = (parts: readonly ShownDesignedPart[]) => /"(link|href)":|"(opens_large|closes|copies)":true|"part":"(video|audio|tabs|accordion|slides|flip|side_panel|compare|map|search|menu)"/.test(JSON.stringify(parts));

function Hint({ part, drawing, root, behind }: PartProps<Of<"hint">>) {
  const id = useId();
  const frame = useRef<HTMLDivElement>(null);
  const bubble = useRef<HTMLSpanElement>(null);
  const [shown, setShown] = useState(false);
  const { canvas } = drawing;
  const own = canvas === undefined && !takesFocus(part.parts);

  useEffect(() => {
    // Read with what has the focus, when that is something inside.
    const inside = own ? null : frame.current?.querySelector(":is(a[href], button, input, summary, audio, video)");
    inside?.setAttribute("aria-describedby", id);
    return () => inside?.removeAttribute("aria-describedby");
  }, [id, own]);
  useEffect(() => {
    const [element, view] = [bubble.current, frame.current?.ownerDocument.defaultView];
    if (!shown || !element || !view) {
      return;
    }
    // Kept in the window: moved from the edge, and below when there is no room above.
    element.style.setProperty("--over", "0px");
    element.classList.remove("part-hint__bubble--below");
    const box = element.getBoundingClientRect();
    const over = Math.max(0, box.right - view.innerWidth + 8) || Math.min(0, box.left - 8);
    element.style.setProperty("--over", `${-over}px`);
    if (box.top < 0) {
      element.classList.add("part-hint__bubble--below");
    }
    // Escape puts it away without moving the pointer or the focus.
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") {
        setShown(false);
      }
    };
    view.document.addEventListener("keydown", onKey);
    return () => {
      view.document.removeEventListener("keydown", onKey);
    };
  }, [shown]);
  return (
    // eslint-disable-next-line jsx-a11y/no-static-element-interactions -- shown by whatever points at it or focuses it; nothing is pressed
    <div
      {...root}
      ref={frame}
      className={cx(root.className, (canvas === undefined ? shown : canvas.opened === 0) && "part-hint--shown")}
      {...(own && { role: "group", tabIndex: 0, "aria-describedby": id })}
      onPointerEnter={() => { setShown(true); }}
      onPointerLeave={() => { setShown(false); }}
      onFocus={() => { setShown(true); }}
      onBlur={() => { setShown(false); }}
    >
      {behind}
      {drawing.parts(part.parts)}
      <span ref={bubble} id={id} role="tooltip" className={cx("part-hint__bubble", part.look?.areas?.bubble)}>
        {part.text}
      </span>
    </div>
  );
}

export const parts = { flip: Flip, side_panel: SidePanel, hint: Hint };
