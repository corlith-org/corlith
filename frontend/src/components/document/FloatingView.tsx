import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { cx } from "../../lib/cx";
import { Away } from "../Away";
import { useHydrated } from "../display";
import { Icon } from "../parts/basic/Icon";
import { SharedSheet } from "../parts/basic/PartsSheet";
import { useDocument, useWord } from "./context";
import { destination, isRecord, text, type Untrusted } from "./values";

const CORNERS = ["top_left", "top_right", "bottom_left", "bottom_right"] as const;
const known = <Value extends string>(values: readonly Value[], value: unknown): Value | undefined => values.find((one) => one === value);

/** In its place without scripts; with them in a corner of the window, below any dialog. */
export function FloatingView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const hydrated = useHydrated();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const box = ref.current;
    // Older browsers keep it in its place.
    if (hydrated && box !== null && typeof box.showPopover === "function" && !box.matches(":popover-open")) {
      box.showPopover();
    }
  }, [hydrated]);
  const corner = known(CORNERS, node.corner) ?? "bottom_right";
  const distance = known(["near", "far"], node.distance);
  const screens = known(["phones", "not_phones"], node.screens);
  const button = isRecord(node.button) ? node.button : undefined;
  return (
    <div
      ref={ref}
      className={cx("ui-floating", hydrated && `ui-floating--${corner}`, distance && `ui-floating--${distance}`, screens && `ui-floating--on-${screens}`, button && "ui-parts ui-floating--button")}
      popover={hydrated ? "manual" : undefined}
    >
      {button === undefined ? children : <CornerButton button={button}>{children}</CornerButton>}
    </div>
  );
}

/** One filled button: a link, or what opens a window beside it. The page stays usable meanwhile, so the window is no modal one. */
function CornerButton({ button, children }: { button: Untrusted; children: ReactNode }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const id = useId();
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) {
      box.current?.focus();
    }
  }, [open]);
  const label = text(button.text);
  // Packages write the names of the site's icons with a line below.
  const icon = text(button.icon).replaceAll("_", "-");
  const round = button.round === true && icon !== "";
  const look = cx("ui-corner", round && "ui-corner--round");
  const face = (
    <>
      <SharedSheet />
      {icon !== "" && <Icon icon={{ name: open ? "cross" : icon }} />}
      <span className={round ? "visually-hidden" : undefined}>{label}</span>
    </>
  );
  if (button.href !== undefined) {
    const target = destination(pluginId, button.href);
    return target === null ? null : target.host === null ? (
      <a className={look} href={target.href}>
        {face}
      </a>
    ) : (
      <Away className={look} href={target.href}>
        {face}
      </Away>
    );
  }
  if (!hydrated) {
    return (
      <details className="ui-panel">
        <summary>{label}</summary>
        <div className="ui-panel__body">{children}</div>
      </details>
    );
  }
  const close = () => {
    setOpen(false);
    opener.current?.focus();
  };
  return (
    <>
      {open && (
        // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- Escape closes it, beside the button that does
        <div
          ref={box}
          id={id}
          role="dialog"
          aria-label={label}
          tabIndex={-1}
          className="ui-corner__window"
          onKeyDown={(event) => {
            if (event.key === "Escape" && !event.defaultPrevented) {
              event.stopPropagation();
              close();
            }
          }}
        >
          <button type="button" className="part-tool ui-corner__close" data-dismiss="" aria-label={word("close")} onClick={close}>
            <Icon icon={{ name: "cross" }} />
          </button>
          {children}
        </div>
      )}
      <button ref={opener} type="button" className={look} aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => { setOpen(!open); }}>
        {face}
      </button>
    </>
  );
}
