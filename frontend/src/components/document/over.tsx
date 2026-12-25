import { useEffect, useState, type ReactNode } from "react";
import { Button } from "../Button";
import { Dialog } from "../Dialog";
import { useHydrated } from "../display";
import { useDocument, useWord } from "./context";
import { isRecord, text, whole, type Untrusted } from "./values";

const DAY = 86_400_000;

function storeOf(frequency: unknown): Storage | null {
  const every = isRecord(frequency) ? frequency.every : "session";
  try {
    return every === "page" ? null : every === "days" || every === "once" ? localStorage : sessionStorage;
  } catch {
    // Storage may be refused: then it is shown again.
    return null;
  }
}

/** Whether this browser may see it again. Only the time it was seen is kept, in this browser. */
export function due(key: string, frequency: unknown, now = Date.now()): boolean {
  try {
    const seen = Number(storeOf(frequency)?.getItem(key) ?? Number.NaN);
    if (Number.isNaN(seen)) {
      return true;
    }
    return isRecord(frequency) && frequency.every === "days" && now - seen >= whole(frequency.days, 1, 365) * DAY;
  } catch {
    return true;
  }
}

function saw(key: string, frequency: unknown): void {
  try {
    storeOf(frequency)?.setItem(key, String(Date.now()));
  } catch {
    // Not kept: shown again.
  }
}

/** Calls `show` once when `trigger` happens; returns how to stop waiting. */
function wait(trigger: Untrusted, show: () => void): () => void {
  if (trigger.on === "delay") {
    const timer = setTimeout(show, whole(trigger.seconds, 0, 3600) * 1000);
    return () => {
      clearTimeout(timer);
    };
  }
  if (trigger.on === "scroll") {
    const percent = whole(trigger.percent, 0, 100);
    const look = () => {
      const room = document.documentElement.scrollHeight - window.innerHeight;
      if (room <= 0 || (window.scrollY / room) * 100 >= percent) {
        show();
      }
    };
    window.addEventListener("scroll", look, { passive: true });
    return () => {
      window.removeEventListener("scroll", look);
    };
  }
  if (trigger.on === "exit") {
    const leave = (event: MouseEvent) => {
      if (event.clientY <= 0) {
        show();
      }
    };
    document.documentElement.addEventListener("mouseleave", leave);
    return () => {
      document.documentElement.removeEventListener("mouseleave", leave);
    };
  }
  return () => undefined;
}

/**
 * Shown over the page. One opened by the reader is a disclosure without scripts; one that opens
 * by itself needs them, and never opens over another dialog or while something is being typed.
 */
export function PopupView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const [open, setOpen] = useState(false);
  const title = text(node.title);
  const key = `corlith-popup:${pluginId}:${text(node.id)}`;
  const trigger = isRecord(node.trigger) ? node.trigger : {};
  const click = trigger.on === "click";
  // The document is new with every visit; what it says is what matters.
  const settings = JSON.stringify([trigger, node.frequency]);
  useEffect(() => {
    const [when, frequency] = JSON.parse(settings) as [Untrusted, unknown];
    if (when.on === "click" || !due(key, frequency)) {
      return undefined;
    }
    let done = false;
    return wait(when, () => {
      const typing = document.activeElement?.matches("input, textarea, select, [contenteditable]") ?? false;
      if (!done && !typing && document.querySelector("dialog[open]") === null) {
        done = true;
        saw(key, frequency);
        setOpen(true);
      }
    });
  }, [key, settings]);
  if (!hydrated) {
    return click ? (
      <details className="ui-panel">
        <summary>{text(trigger.text)}</summary>
        <div className="ui-panel__body">{children}</div>
      </details>
    ) : null;
  }
  const close = () => {
    setOpen(false);
  };
  return (
    <>
      {click && (
        <p className="ui-action">
          <Button
            aria-haspopup="dialog"
            onClick={() => {
              setOpen(true);
            }}
          >
            {text(trigger.text)}
          </Button>
        </p>
      )}
      <Dialog open={open} title={title} className="ui-popup" onClose={close} footer={<Button data-dismiss="" onClick={close}>{word("close")}</Button>}>
        {children}
      </Dialog>
    </>
  );
}

/** A strip across the page. Dismissing it needs scripts, so the button comes with them. */
export function BarView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const hydrated = useHydrated();
  const [gone, setGone] = useState(false);
  const key = `corlith-bar:${pluginId}:${text(node.id)}`;
  const dismissible = node.dismissible === true;
  const tone = node.tone === "surface" || node.tone === "plain" ? node.tone : "accent";
  if (gone || (hydrated && dismissible && !due(key, node.frequency))) {
    return null;
  }
  return (
    <div className={`ui-bar ui-bar--${tone}`}>
      <div className="ui-bar__body">{children}</div>
      {hydrated && dismissible && (
        <Button
          variant="ghost"
          data-dismiss=""
          onClick={() => {
            saw(key, node.frequency);
            setGone(true);
          }}
        >
          {word("dismiss")}
        </Button>
      )}
    </div>
  );
}
