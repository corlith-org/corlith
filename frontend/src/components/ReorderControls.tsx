import { useT } from "../hooks/useMessages";
import { Button } from "./Button";
import { ConfirmAction } from "./Dialog";

export interface ReorderControlsProps {
  index: number;
  count: number;
  /** Names the item in the buttons' accessible labels, e.g. "Tags item 2". */
  itemLabel: string;
  onMove: (from: number, to: number) => void;
  onRemove: () => void;
  /** Ask before removing (when removal loses saved data). */
  confirmRemove?: { title: string; message: string };
}

/** Keyboard-operable move up / move down / remove buttons for one item of an ordered list. */
export function ReorderControls({ index, count, itemLabel, onMove, onRemove, confirmRemove }: ReorderControlsProps) {
  const t = useT();
  return (
    <div className="reorder" role="group" aria-label={t("admin-structure-reorder-group", { item: itemLabel })}>
      <Button
        variant="ghost"
        aria-label={t("admin-structure-reorder-up", { item: itemLabel })}
        disabled={index === 0}
        onClick={() => {
          onMove(index, index - 1);
        }}
      >
        ↑
      </Button>
      <Button
        variant="ghost"
        aria-label={t("admin-structure-reorder-down", { item: itemLabel })}
        disabled={index === count - 1}
        onClick={() => {
          onMove(index, index + 1);
        }}
      >
        ↓
      </Button>
      {confirmRemove ? (
        <ConfirmAction
          label={t("common-remove")}
          ariaLabel={t("admin-structure-reorder-remove", { item: itemLabel })}
          title={confirmRemove.title}
          message={confirmRemove.message}
          onConfirm={onRemove}
        />
      ) : (
        <Button variant="ghost" aria-label={t("admin-structure-reorder-remove", { item: itemLabel })} onClick={onRemove}>
          {t("common-remove")}
        </Button>
      )}
    </div>
  );
}
