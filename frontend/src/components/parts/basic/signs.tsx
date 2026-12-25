/** An icon by itself, a list with icons, and a notice. */
import { useState } from "react";
import { useT } from "../../../hooks/useMessages";
import { cx } from "../../../lib/cx";
import { messageId } from "../../../lib/messages";
import { drawClass } from "../../../lib/motion";
import type { Tone } from "../../../types/design";
import { useHydrated } from "../../display";
import { Icon, LinkTo, type Of, type PartProps, type RootAttributes } from ".";
import { MotionSheet } from "./PartsSheet";

function IconPart({ part, root, drawing }: PartProps<Of<"icon">>) {
  const name = part.look?.label ?? part.alt;
  // On the canvas nothing moves: there the drawing is finished.
  const { draws } = part;
  const still = drawing.canvas !== undefined;
  const icon =
    draws === undefined ? (
      <Icon icon={part.icon} />
    ) : (
      <>
        <MotionSheet />
        <Icon icon={part.icon} className={still ? cx("draws", draws.filled && `draws--filled-${draws.filled}`) : drawClass(draws)} drawn={!still} />
      </>
    );
  if (part.link !== undefined) {
    return (
      <LinkTo link={part.link} {...root} aria-label={name ?? part.link.href}>
        {icon}
      </LinkTo>
    );
  }
  return name === undefined || name === "" ? (
    <span {...root}>{icon}</span>
  ) : (
    <span {...root} role="img" aria-label={name}>
      {icon}
    </span>
  );
}

function IconList({ part, drawing: { Runs }, root, behind }: PartProps<Of<"icon_list">>) {
  const areas = part.look?.areas;
  const list = (attributes: Partial<RootAttributes>) => (
    <ul {...attributes}>
      {part.items.map((item, index) => (
        <li key={index} className={areas?.entry}>
          <Icon icon={item.icon ?? { name: "check" }} className={areas?.icon} />
          <span>
            <Runs runs={item.text} />
          </span>
        </li>
      ))}
    </ul>
  );
  if (behind === undefined) {
    return list(root);
  }
  // A list holds nothing but its entries.
  const { className, ...outer } = root;
  return (
    <div {...outer} className="part-backed">
      {behind}
      {list({ className })}
    </div>
  );
}

const TONES: Record<Tone, { level: string; name: string }> = {
  information: { level: "info", name: messageId("ui-flash-info") },
  success: { level: "success", name: messageId("ui-flash-success") },
  warning: { level: "warning", name: messageId("ui-flash-warning") },
  error: { level: "error", name: messageId("ui-flash-error") },
};

function NoticePart({ part, drawing: { Runs, canvas }, root, behind }: PartProps<Of<"notice">>) {
  const t = useT();
  // A button only scripts can answer is there only with them.
  const closable = useHydrated() && part.closes === true;
  const [closed, setClosed] = useState(false);
  if (closed) {
    return null;
  }
  const tone = TONES[part.tone];
  return (
    <div {...root} className={cx("notice", `notice--${tone.level}`, root.className)}>
      {behind}
      <div className="part-notice__text">
        {part.title === undefined ? (
          <span className="visually-hidden">{t(tone.name)}: </span>
        ) : (
          <p className={cx("notice__title", part.look?.areas?.title)}>{part.title}</p>
        )}
        <p>
          <Runs runs={part.text} />
        </p>
      </div>
      {closable && (
        <button
          type="button"
          className="part-tool part-notice__close"
          aria-label={t("ui-flash-dismiss")}
          onClick={() => {
            setClosed(canvas === undefined);
          }}
        >
          <Icon icon={{ name: "cross" }} />
        </button>
      )}
    </div>
  );
}

export const parts = { icon: IconPart, icon_list: IconList, notice: NoticePart };
