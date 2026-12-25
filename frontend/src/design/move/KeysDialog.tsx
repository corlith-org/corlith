/** The keys of the designer, and the switch for single letters (criterion 2.1.4 of WCAG). */
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { useActionsState, useDesignActions } from "./actions";
import { COMMAND_KEY } from "./keys";

const KEYS: readonly (readonly [keys: string, does: string])[] = [
  ["↑ ↓", messageId("admin-design-keys-arrows")],
  ["← →", messageId("admin-design-keys-in-out")],
  ["Shift ↑ ↓", messageId("admin-design-keys-several")],
  ["Enter", messageId("admin-design-keys-edit")],
  ["Esc", messageId("admin-design-keys-up")],
  ["M", messageId("admin-design-keys-move")],
  ["Alt ↑ ↓ ← →", messageId("admin-design-keys-nudge")],
  ["W", messageId("admin-design-keys-width")],
  ["Shift F10", messageId("admin-design-keys-menu")],
  [`${COMMAND_KEY} D`, messageId("admin-design-keys-duplicate")],
  [`${COMMAND_KEY} C, ${COMMAND_KEY} X, ${COMMAND_KEY} V`, messageId("admin-design-keys-clipboard")],
  ["Delete", messageId("admin-design-keys-delete")],
  ["H", messageId("admin-design-keys-hide")],
  ["F2", messageId("admin-design-keys-rename")],
  [`${COMMAND_KEY} K`, messageId("admin-design-keys-find")],
  [`${COMMAND_KEY} Z, ${COMMAND_KEY} Shift Z`, messageId("admin-design-keys-undo")],
  ["F6, Shift F6", messageId("admin-design-keys-panels")],
];

export function KeysDialog() {
  const t = useT();
  const actions = useDesignActions();
  const open = useActionsState((state) => state.keys);
  const letters = useActionsState((state) => state.letters);
  const close = () => {
    actions.showKeys(false);
  };
  return (
    <Dialog open={open} title={t("admin-design-keys-title")} onClose={close} footer={<Button onClick={close}>{t("admin-design-close-dialog")}</Button>}>
      <dl className="design-keys">
        {KEYS.map(([keys, does]) => (
          <div key={keys}>
            <dt>
              <kbd>{keys}</kbd>
            </dt>
            <dd>{t(does)}</dd>
          </div>
        ))}
      </dl>
      <label className="design-keys__letters">
        <input
          type="checkbox"
          checked={letters}
          onChange={(event) => {
            actions.setLetters(event.target.checked);
          }}
        />
        <span>{t("admin-design-keys-letters")}</span>
      </label>
    </Dialog>
  );
}
