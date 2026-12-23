import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode, type SubmitEvent } from "react";
import { useMessages } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { cx } from "../../lib/cx";
import { errorList } from "../../lib/errors";
import { lookClasses } from "../../lib/formLook";
import { isSensitiveField } from "../../lib/sensitive";
import { Button } from "../Button";
import { Notice, useHydrated } from "../display";
import { fieldSpecs, initialPairs, inUse, money, readPairs, shown, totalOf, type Earlier, type FieldSpec, type Pair } from "./answers";
import { useDocument, useWord } from "./context";
import { ANSWER_FIELD, ChallengeField } from "./ChallengeField";
import { PluginLink } from "./PluginLink";
import { FieldView, inRows, Placed, type FormState } from "./fields";
import { sendThroughApp } from "./send";
import { isRecord, list, number, records, sitePath, submission, text, type Untrusted } from "./values";

/**
 * `FORM_ERROR_FIELD` of the host: a plugin's rejection of submitted input (its `invalid`
 * error) arrives under this key and is shown on the form.
 */
export const FORM_ERROR_FIELD = "form";
/** The names the host adds to a form (`plugin_public/tickets.rs`, `forms.rs`). */
const TICKET_FIELD = "_ticket";
const TRAP_FIELD = "contact-website";
const BACK_FIELD = "_back";
const FORM_KEY = "_form";

const secret = (field: FieldSpec): boolean =>
  // Hidden fields are not typed by the visitor, so they cannot collect a secret.
  field.kind === "password" || (field.kind !== "hidden" && isSensitiveField(field.name, field.label)) || field.fields.some(secret);

/** A plugin's form, or why it is not shown. */
export function FormView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { pluginId } = useDocument();
  const action = submission(pluginId, node.action, node.method === "GET");
  if (action === null) {
    return <Notice level="warning">{word("form-blocked")}</Notice>;
  }
  const fields = fieldSpecs(node.fields);
  if (fields.some(secret)) {
    return (
      <Notice level="error" title={word("secret-title")}>
        {word("secret-body")}
      </Notice>
    );
  }
  return <Fields node={node} action={action} fields={fields} />;
}

interface Step {
  title: string;
  fields: FieldSpec[];
}

function stepsOf(node: Untrusted, fields: FieldSpec[]): Step[] {
  const steps = records(node.steps).map((step) => {
    const names = list(step.fields);
    return { title: text(step.title), fields: fields.filter((field) => names.includes(field.name)) };
  });
  const placed = new Set(steps.flatMap((step) => step.fields));
  const rest = fields.filter((field) => !placed.has(field));
  const last = steps.at(-1);
  if (last === undefined) {
    return [{ title: "", fields: rest }];
  }
  last.fields.push(...rest);
  return steps;
}

function Totals({ totals, pairs, hydrated }: { totals: Untrusted[]; pairs: readonly Pair[]; hydrated: boolean }) {
  const word = useWord();
  const { lang } = useMessages();
  if (totals.length === 0) {
    return null;
  }
  return (
    <dl className="ui-totals">
      {totals.map((total, index) => {
        const sum = totalOf(total, pairs);
        return (
          <div key={index} className="ui-totals__item">
            <dt>{text(total.label)}</dt>
            <dd>
              {hydrated ? <output>{sum === null ? word("total-unknown") : money(sum, text(total.currency), lang)}</output> : word("total-later")}
            </dd>
          </div>
        );
      })}
    </dl>
  );
}

function Fields({ node, action, fields }: { node: Untrusted; action: string; fields: FieldSpec[] }) {
  const word = useWord();
  const { admin, inPlace } = useDocument();
  const { errors: all, old } = useShared();
  const hydrated = useHydrated();
  const id = `ui${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const ref = useRef<HTMLFormElement>(null);
  const summary = useRef<HTMLDivElement>(null);
  const get = node.method === "GET";
  // What was sent before, and what was wrong with it, belong to the form with that key.
  const sentKey = isRecord(old) ? old[FORM_KEY] : undefined;
  // Buttons may have the same one, under every entry of a list: theirs is the one with those values.
  const pressed = (field: FieldSpec) => field.kind !== "hidden" || (isRecord(old) && old[field.name] === text(field.input.value));
  const button = fields.every((field) => field.kind === "hidden");
  const mine = typeof sentKey !== "string" || (sentKey === node.key && (!button || fields.every(pressed)));
  const earlier: Earlier = mine && typeof sentKey === "string" && isRecord(old) ? old : null;
  const errors = useMemo(() => (mine ? all : {}), [mine, all]);
  const [pairs, setPairs] = useState<readonly Pair[]>(() => initialPairs(fields, earlier));
  const refresh = useCallback(() => {
    if (ref.current !== null) {
      setPairs(readPairs(ref.current));
    }
  }, []);
  // What was typed, or put back by the browser, before the scripts were there.
  useEffect(refresh, [refresh]);
  const { names, pairs: counted } = shown(fields, pairs);
  const steps = stepsOf(node, fields);
  const wrong = (field: FieldSpec) => Object.keys(errors).some((key) => key === field.name || key.startsWith(`${field.name}.`));
  const [step, setStep] = useState(() => Math.max(0, steps.findIndex((each) => each.fields.some(wrong))));
  const one = hydrated && steps.length > 1;
  const last = !one || step >= steps.length - 1;
  const invalid = fields.filter((field) => field.kind !== "hidden" && wrong(field));
  // A field that happens to be named like the form-level key shows the message itself.
  const formErrors = fields.some((field) => field.name === FORM_ERROR_FIELD) ? [] : errorList(errors, FORM_ERROR_FIELD);
  const answer = isRecord(node.challenge) ? errorList(errors, ANSWER_FIELD) : [];
  const problems = formErrors.length + invalid.length + answer.length;
  useEffect(() => {
    if (problems > 0) {
      summary.current?.focus();
    }
  }, [problems, errors]);

  const state: FormState = { hintBelow: inRows(fields), id, earlier, errors, hydrated, pairs, refresh };
  const go = (to: number) => {
    setStep(to);
    // The step's heading, once it is shown.
    requestAnimationFrame(() => {
      ref.current?.querySelector<HTMLElement>(`[data-step="${String(to)}"] legend`)?.focus();
    });
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    if (!last) {
      event.preventDefault();
      go(step + 1);
    } else if (admin && inPlace !== true) {
      const read = fields.flatMap((field) => field.conditions.map((condition) => condition.field));
      const boxes = fields.filter((field) => field.kind === "checkbox" && !field.required && field.conditions.length === 0 && !read.includes(field.name));
      sendThroughApp(
        event,
        action,
        get,
        boxes.map((field) => field.name),
      );
    }
  };
  const draw = (field: FieldSpec): ReactNode => <FieldView key={field.name} field={field} name={field.name} state={state} visible={names.has(field.name)} />;
  const isShown = (field: FieldSpec) => !hydrated || names.has(field.name);
  const ticket = text(node.ticket);
  const compact = get && node.compact === true;
  // Those behind "More filters". Hidden fields take no room, so they do not count.
  const visible = fields.filter((field) => field.kind !== "hidden");
  const behind = compact ? visible.slice(number(node.more_after) ?? visible.length) : [];
  return (
    <form
      ref={ref}
      className={cx("form ui-form", compact ? "ui-form--compact" : lookClasses(node.look))}
      action={action}
      method={get ? "get" : "post"}
      encType={fields.some((field) => field.kind === "file") ? "multipart/form-data" : undefined}
      onInput={refresh}
      onChange={refresh}
      onSubmit={onSubmit}
    >
      {problems > 0 && (
        <div ref={summary} tabIndex={-1} className="ui-form__summary">
          {formErrors.length > 0 && (
            <Notice level="error">
              {formErrors.map((message) => (
                <p key={message}>{message}</p>
              ))}
            </Notice>
          )}
          {invalid.length + answer.length > 0 && (
            <div className="notice notice--error">
              <p className="notice__title">{word("problem")}</p>
              <ul>
                {invalid.map((field) => (
                  <li key={field.name}>
                    <a
                      href={`#${id}-${field.name}`}
                      onClick={() => {
                        setStep(Math.max(0, steps.findIndex((each) => each.fields.includes(field))));
                      }}
                    >
                      {field.label}
                    </a>
                  </li>
                ))}
                {answer.length > 0 && isRecord(node.challenge) && (
                  <li>
                    <a href={`#${id}-answer`}>{text(node.challenge.question)}</a>
                  </li>
                )}
              </ul>
            </div>
          )}
        </div>
      )}
      {!get && ticket !== "" && <input type="hidden" name={TICKET_FIELD} value={ticket} />}
      {!get && !admin && (
        // For programs that fill in everything: people neither see nor reach it.
        <div className="ui-trap" aria-hidden="true">
          <label>
            {word("trap")}
            <input type="text" name={TRAP_FIELD} tabIndex={-1} autoComplete="off" />
          </label>
        </div>
      )}
      {compact ? (
        <div className="ui-filters">
          {fields.filter((field) => !behind.includes(field)).map(draw)}
          {behind.length > 0 && (
            <details className="ui-filters__more" open={behind.some((field) => inUse(field, earlier) || wrong(field))}>
              <summary>{word("more-filters")}</summary>
              <div className="ui-filters">{behind.map(draw)}</div>
            </details>
          )}
          <Button type="submit">{text(node.submit_label) || word("submit")}</Button>
        </div>
      ) : steps.length === 1 && steps[0]?.title === "" ? (
        <Placed fields={fields} shown={isShown} draw={draw} />
      ) : (
        steps.map((each, index) => (
            <fieldset key={index} data-step={index} className="fieldset fieldset--plain ui-step" hidden={one && index !== step} disabled={one && index > step}>
              <legend tabIndex={-1}>
                <span className="ui-step__place">{word("step", { step: index + 1, steps: steps.length })}</span> {each.title}
              </legend>
              <Placed fields={each.fields} shown={isShown} draw={draw} />
            </fieldset>
          ))
      )}
      {isRecord(node.challenge) && <ChallengeField challenge={node.challenge} id={id} errors={errorList(errors, ANSWER_FIELD)} hidden={!last} />}
      {last && <Totals totals={records(node.totals)} pairs={counted} hydrated={hydrated} />}
      {!compact && (
        <div className="form__actions">
          {one && step > 0 && (
            <Button
              onClick={() => {
                go(step - 1);
              }}
            >
              {word("previous")}
            </Button>
          )}
          <Button type="submit" variant={node.quiet === true ? "secondary" : "primary"}>
            {last ? text(node.submit_label) || word("submit") : word("next")}
          </Button>
        </div>
      )}
    </form>
  );
}

/** The host's question before an action is done: sent again with the answer. */
export function ConfirmView({ node }: { node: Untrusted }) {
  const word = useWord();
  const { admin, inPlace, pluginId } = useDocument();
  const id = useId();
  const action = submission(pluginId, node.action, false);
  if (action === null) {
    return <Notice level="warning">{word("form-blocked")}</Notice>;
  }
  const back = sitePath(node.back);
  return (
    <form
      className="form ui-form ui-confirm"
      action={action}
      method="post"
      onSubmit={
        admin && inPlace !== true
          ? (event) => {
              sendThroughApp(event, action, false);
            }
          : undefined
      }
    >
      {text(node.text) !== "" && <p>{text(node.text)}</p>}
      {isRecord(node.challenge) && <ChallengeField challenge={node.challenge} id={id} errors={[]} />}
      <input type="hidden" name={TICKET_FIELD} value={text(node.ticket)} />
      <input type="hidden" name="_confirmed" value="true" />
      {back !== null && <input type="hidden" name={BACK_FIELD} value={back} />}
      {list(node.values).map((pair, index) => {
        const [name, value] = list(pair).map(text);
        return name === undefined || value === undefined ? null : <input key={index} type="hidden" name={name} value={value} />;
      })}
      <div className="form__actions">
        {/* First, so that the keyboard comes to it before what cannot be taken back. */}
        {back !== null && (
          <PluginLink href={back} className="btn btn--secondary">
            {word("cancel")}
          </PluginLink>
        )}
        <Button type="submit" variant={node.danger === true ? "danger" : "primary"}>
          {text(node.label) || word("submit")}
        </Button>
      </div>
    </form>
  );
}
