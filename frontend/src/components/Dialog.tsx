import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { cx } from "../lib/cx";
import { Button, type ButtonVariant } from "./Button";

export interface DialogProps {
  open: boolean;
  title: string;
  /** Called when the dialog closes (Escape, or a footer action). */
  onClose: () => void;
  children: ReactNode;
  footer: ReactNode;
  className?: string;
  /** Id of the element in `children` that explains the dialog, read out with its title. */
  describedBy?: string;
}

/**
 * A modal built on the native `<dialog>`: the browser provides the focus trap, Escape to
 * close, the inert background and focus return.
 */
export function Dialog({ open, title, onClose, children, footer, className, describedBy }: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) {
      return;
    }
    if (open && !dialog.open) {
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);
  return (
    <dialog
      ref={ref}
      className={cx("dialog", className)}
      aria-labelledby={titleId}
      aria-describedby={describedBy}
      onClose={(event) => {
        // React tells the dialogs around one that closed of it too.
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <h2 id={titleId} className="dialog__title">
        {title}
      </h2>
      <div className="dialog__body">{children}</div>
      <div className="dialog__footer">{footer}</div>
    </dialog>
  );
}

export interface ConfirmDialogProps {
  open: boolean;
  title: string;
  message: ReactNode;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  tone?: "danger" | "primary";
}

/** Asks before a destructive action. Cancel comes first, so it receives initial focus. */
export function ConfirmDialog({ open, title, message, confirmLabel, onConfirm, onCancel, tone = "danger" }: ConfirmDialogProps) {
  const t = useT();
  return (
    <Dialog
      open={open}
      title={title}
      onClose={onCancel}
      footer={
        <>
          <Button onClick={onCancel}>{t("common-cancel")}</Button>
          <Button variant={tone} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <p>{message}</p>
    </Dialog>
  );
}

export interface ConfirmActionProps {
  /** Text of the button that opens the dialog. */
  label: string;
  /** Accessible name of that button, when `label` alone is ambiguous (e.g. in a table row). */
  ariaLabel?: string;
  title: string;
  message: ReactNode;
  confirmLabel?: string;
  onConfirm: () => void;
  variant?: ButtonVariant;
  disabled?: boolean;
}

/** A button that runs `onConfirm` only after the user confirms in a {@link ConfirmDialog}. */
export function ConfirmAction({
  label,
  ariaLabel,
  title,
  message,
  confirmLabel = label,
  onConfirm,
  variant = "danger",
  disabled,
}: ConfirmActionProps) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        variant={variant}
        aria-label={ariaLabel}
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={() => {
          setOpen(true);
        }}
      >
        {label}
      </Button>
      <ConfirmDialog
        open={open}
        title={title}
        message={message}
        confirmLabel={confirmLabel}
        tone={variant === "danger" ? "danger" : "primary"}
        onCancel={() => {
          setOpen(false);
        }}
        onConfirm={() => {
          setOpen(false);
          onConfirm();
        }}
      />
    </>
  );
}
