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
  return (
    <div className="reorder" role="group" aria-label={`Arrange ${itemLabel}`}>
      <Button
        variant="ghost"
        aria-label={`Move ${itemLabel} up`}
        disabled={index === 0}
        onClick={() => {
          onMove(index, index - 1);
        }}
      >
        ↑
      </Button>
      <Button
        variant="ghost"
        aria-label={`Move ${itemLabel} down`}
        disabled={index === count - 1}
        onClick={() => {
          onMove(index, index + 1);
        }}
      >
        ↓
      </Button>
      {confirmRemove ? (
        <ConfirmAction
          label="Remove"
          ariaLabel={`Remove ${itemLabel}`}
          title={confirmRemove.title}
          message={confirmRemove.message}
          onConfirm={onRemove}
        />
      ) : (
        <Button variant="ghost" aria-label={`Remove ${itemLabel}`} onClick={onRemove}>
          Remove
        </Button>
      )}
    </div>
  );
}
