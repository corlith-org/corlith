import { useState } from "react";
import { useFlashMessages } from "../hooks/useShared";
import type { FlashLevel, FlashMessage } from "../types/contract";

const LEVEL_LABEL: Record<FlashLevel, string> = {
  success: "Success",
  info: "Information",
  warning: "Warning",
  error: "Error",
};

/**
 * Flash messages from the page-level `flash` data. The live region is always rendered so that
 * screen readers announce messages that arrive with a new page.
 */
export function FlashMessages() {
  const flash = useFlashMessages();
  const [dismissed, setDismissed] = useState<readonly FlashMessage[]>([]);
  const visible = flash.filter((message) => !dismissed.includes(message));
  return (
    <div className="flash-region" role="status" aria-live="polite">
      {visible.map((message, index) => (
        <div key={`${message.level}-${String(index)}`} className={`flash flash--${message.level}`}>
          <p className="flash__message">
            <span className="visually-hidden">{LEVEL_LABEL[message.level]}: </span>
            {message.message}
          </p>
          <button
            type="button"
            className="flash__dismiss"
            aria-label="Dismiss message"
            onClick={() => {
              setDismissed([...dismissed, message]);
            }}
          >
            ×
          </button>
        </div>
      ))}
    </div>
  );
}
