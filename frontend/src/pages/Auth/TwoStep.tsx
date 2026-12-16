import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { TWO_STEP_CANCEL_URL, TWO_STEP_URL } from "../../lib/routes";
import type { TwoStepPayload } from "../../types/contract";

/** The second step of signing in: a code from the authenticator app, or a recovery code. */
export default function TwoStep() {
  const t = useT();
  const form = useAppForm<TwoStepPayload>({ otp: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", TWO_STEP_URL, {
      onError: () => {
        form.set("otp", "");
      },
    });
  };
  return (
    <>
      <PageHeader title={t("auth-twostep-title")} description={t("auth-twostep-description")} />
      <form className="form" onSubmit={onSubmit}>
        <Field
          id="otp"
          label={t("auth-code")}
          description={t("auth-twostep-code-description")}
          errors={form.error("otp")}
          required
        >
          {(control) => (
            <TextInput
              {...control}
              autoComplete="one-time-code"
              inputMode="text"
              autoCapitalize="characters"
              spellCheck={false}
              value={form.data.otp}
              onValueChange={(otp) => {
                form.set("otp", otp);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-continue")}
          </Button>
          <Button
            onClick={() => {
              router.post(TWO_STEP_CANCEL_URL);
            }}
          >
            {t("auth-cancel-start-over")}
          </Button>
        </div>
      </form>
    </>
  );
}
