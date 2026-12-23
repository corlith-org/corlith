import { router } from "@inertiajs/react";
import { useEffect, useRef, useState, useSyncExternalStore, type SubmitEvent } from "react";
import { useT } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import { errorList } from "../lib/errors";
import { STEP_UP_URL } from "../lib/routes";
import { forgetInterrupted, goOn, hasInterrupted, subscribeInterrupted } from "../lib/stepUp";
import type { ValidationErrors } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field } from "./Field";
import { TextInput } from "./inputs";

/**
 * Asks the signed-in account to confirm it is itself when the server refused a privileged change
 * for want of it (the `step_up` error): its password again and, if it uses two-step sign-in, a
 * code. For a few minutes after, the session may make such changes; the change itself is then
 * made again by hand, or by itself where its form left word how (`lib/stepUp`). A refused confirmation comes back keyed `step_up_password` and
 * `step_up_otp`, and the dialog stays open. Its fields are its own state, never the page's
 * previous input.
 */
export function StepUpDialog() {
  const t = useT();
  const { errors } = useShared();
  const [dismissed, setDismissed] = useState<ValidationErrors | null>(null);
  const [password, setPassword] = useState("");
  const [otp, setOtp] = useState("");
  const [processing, setProcessing] = useState(false);
  const message = errors.step_up ?? "";
  const goesOn = useSyncExternalStore(subscribeInterrupted, hasInterrupted, () => false);
  const close = () => {
    forgetInterrupted();
    setDismissed(errors);
    setPassword("");
    setOtp("");
  };
  const submit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.post(
      STEP_UP_URL,
      { password, otp: otp === "" ? null : otp },
      {
        // The page behind keeps what the user typed, so the change can be made again as it was.
        preserveState: true,
        preserveScroll: true,
        onStart: () => {
          setProcessing(true);
        },
        // Only a confirmation the server accepted gets here: a refused one comes back with errors.
        onSuccess: goOn,
        onFinish: () => {
          setProcessing(false);
          setPassword("");
          setOtp("");
        },
      },
    );
  };
  const open = message !== "" && dismissed !== errors;
  // The control that sent the refused change (pressing Enter in a field clicks the form's
  // button too). It is usually disabled while the change is sent, so the dialog cannot
  // remember it as it opens; focus goes back to it when the dialog closes.
  const returnTo = useRef<HTMLElement | null>(null);
  useEffect(() => {
    const remember = (event: MouseEvent) => {
      const control = event.target instanceof Element ? event.target.closest<HTMLElement>("button, a, input, select") : null;
      if (control && !control.closest("dialog[open]")) {
        returnTo.current = control;
      }
    };
    document.addEventListener("click", remember, true);
    return () => {
      document.removeEventListener("click", remember, true);
    };
  }, []);
  const wasOpen = useRef(false);
  useEffect(() => {
    if (wasOpen.current && !open) {
      const control = returnTo.current;
      const target = control?.isConnected && !control.closest("dialog") ? control : document.getElementById("main");
      target?.focus();
    }
    wasOpen.current = open;
  }, [open]);
  // Its form exists only while it is open: a hidden password field on every admin page would
  // be offered to password managers and found beside the page's own fields.
  return (
    <Dialog
      open={open}
      title={t("admin-step-up-title")}
      onClose={close}
      describedBy="step-up-message"
      footer={
        open && (
          <>
            <Button onClick={close}>{t("common-cancel")}</Button>
            <Button
              type="submit"
              form="step-up-form"
              variant="primary"
              disabled={processing || password === ""}
            >
              {t("admin-step-up-confirm")}
            </Button>
          </>
        )
      }
    >
      {open && (
        <form id="step-up-form" className="form" onSubmit={submit}>
          <p id="step-up-message">{t(goesOn ? "admin-step-up-goes-on" : "admin-step-up-then", { message })}</p>
          <Field
            id="step-up-password"
            label={t("admin-account-your-password")}
            errors={errorList(errors, "step_up_password")}
            required
          >
            {(control) => (
              <TextInput
                {...control}
                type="password"
                autoComplete="current-password"
                value={password}
                onValueChange={setPassword}
              />
            )}
          </Field>
          <Field
            id="step-up-otp"
            label={t("admin-step-up-code")}
            description={t("admin-step-up-code-description")}
            errors={errorList(errors, "step_up_otp")}
          >
            {(control) => (
              <TextInput
                {...control}
                autoComplete="one-time-code"
                autoCapitalize="characters"
                spellCheck={false}
                value={otp}
                onValueChange={setOtp}
              />
            )}
          </Field>
        </form>
      )}
    </Dialog>
  );
}
