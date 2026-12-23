import { Field } from "../Field";
import { text, type Untrusted } from "./values";

/** The names of `plugin_visitors/challenge.rs`. */
export const TOKEN_FIELD = "_challenge";
export const ANSWER_FIELD = "_answer";
const WORK_FIELD = "_work";

/**
 * The question the host asks with a form: ordinary text anyone can read, hear and answer from the
 * keyboard. A script may do the work instead: it finds the salt and the bits on the hidden field,
 * and puts what it found into it.
 */
export function ChallengeField({ challenge, id, errors, hidden = false }: { challenge: Untrusted; id: string; errors: string[]; hidden?: boolean }) {
  const work = typeof challenge.work === "object" && challenge.work !== null ? (challenge.work as Untrusted) : {};
  return (
    <div className="ui-challenge" hidden={hidden}>
      <input type="hidden" name={TOKEN_FIELD} value={text(challenge.token)} />
      <input type="hidden" name={WORK_FIELD} data-salt={text(work.salt)} data-bits={typeof work.bits === "number" ? work.bits : undefined} />
      <Field id={`${id}-answer`} label={text(challenge.question)} description={text(challenge.hint) || undefined} errors={errors} required>
        {(control) => <input {...control} type="text" name={ANSWER_FIELD} className="input ui-short" autoComplete="off" disabled={hidden} />}
      </Field>
    </div>
  );
}
