/** The editor's own settings. Each takes effect at once. */
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { useActionsState, useDesignActions } from "../move/actions";
import { USUAL, usePrefs, usePrefsStore, type Prefs } from "./prefs";

const CHOICES = {
  scheme: { label: messageId("admin-design-prefs-scheme"), of: [["system", messageId("admin-design-prefs-scheme-system")], ["light", messageId("admin-design-prefs-scheme-light")], ["dark", messageId("admin-design-prefs-scheme-dark")]] },
  side: { label: messageId("admin-design-prefs-side"), of: [["start", messageId("admin-design-prefs-side-start")], ["end", messageId("admin-design-prefs-side-end")]] },
  width: { label: messageId("admin-design-prefs-width"), of: [["narrow", messageId("admin-design-prefs-width-narrow")], ["usual", messageId("admin-design-prefs-width-usual")], ["wide", messageId("admin-design-prefs-width-wide")]] },
} as const satisfies Partial<Record<keyof Prefs, { label: string; of: readonly (readonly [string, string])[] }>>;

const SWITCHES = [
  ["guides", messageId("admin-design-prefs-guides")],
  ["faint", messageId("admin-design-prefs-faint")],
  ["keepFormatting", messageId("admin-design-prefs-keep")],
] as const;

export function PrefsDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const t = useT();
  const store = usePrefsStore();
  const prefs = usePrefs();
  const actions = useDesignActions();
  const letters = useActionsState((state) => state.letters);
  return (
    <Dialog
      open={open}
      title={t("admin-design-prefs")}
      onClose={onClose}
      footer={
        <>
          <Button
            variant="ghost"
            onClick={() => {
              store.set({ ...USUAL, favourites: prefs.favourites, closed: prefs.closed });
              actions.setLetters(true);
            }}
          >
            {t("admin-design-prefs-reset")}
          </Button>
          <Button onClick={onClose}>{t("admin-design-close-dialog")}</Button>
        </>
      }
    >
      <div className="design-prefs">
        {(Object.keys(CHOICES) as (keyof typeof CHOICES)[]).map((name) => (
          <fieldset key={name}>
            <legend>{t(CHOICES[name].label)}</legend>
            {CHOICES[name].of.map(([value, label]) => (
              <label key={value}>
                <input type="radio" name={`design-prefs-${name}`} checked={prefs[name] === value} onChange={() => { store.set({ [name]: value }); }} />
                <span>{t(label)}</span>
              </label>
            ))}
          </fieldset>
        ))}
        <fieldset className="design-prefs__switches">
          <legend>{t("admin-design-prefs-work")}</legend>
          {SWITCHES.map(([name, label]) => (
            <label key={name}>
              <input type="checkbox" checked={prefs[name]} onChange={(event) => { store.set({ [name]: event.target.checked }); }} />
              <span>{t(label)}</span>
            </label>
          ))}
          <label>
            <input type="checkbox" checked={letters} onChange={(event) => { actions.setLetters(event.target.checked); }} />
            <span>{t("admin-design-keys-letters")}</span>
          </label>
        </fieldset>
        <p className="design-panel__note">{t("admin-design-prefs-kept")}</p>
      </div>
    </Dialog>
  );
}
