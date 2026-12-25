import type { FormDataConvertible } from "@inertiajs/core";
import { router, usePoll } from "@inertiajs/react";
import { useEffect, useId, useRef, useState, type SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { ConfirmAction } from "../../components/Dialog";
import { Badge, Notice, Time } from "../../components/display";
import { CheckboxField, Field, FieldErrors } from "../../components/Field";
import { NumberInput, TextArea } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT, type Translate } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { errorList } from "../../lib/errors";
import { messageId } from "../../lib/messages";
import {
  SITE_ASSISTANT_ASK_URL,
  SITE_ASSISTANT_CLEAR_URL,
  SITE_ASSISTANT_EDIT_URL,
  SITE_ASSISTANT_MOVE_URL,
  SITE_ASSISTANT_REMOVE_URL,
  SITE_ASSISTANT_RUN_URL,
} from "../../lib/routes";
import { StreamError, postStream } from "../../lib/stream";
import type { SiteAssistantEdit, SiteAssistantEvent, SiteAssistantFact, SiteAssistantProps, SiteAssistantStep, SiteConversation } from "../../types/contract";

/** How often the page asks how far a plan is that runs. */
export const RUN_POLL_MS = 2000;

const ONLY_CONVERSATION = { only: ["conversation"] };

const CHECK = {
  ready: { label: messageId("admin-site-assistant-check-ready"), tone: "success" },
  again: { label: messageId("admin-site-assistant-check-again"), tone: "warning" },
  later: { label: messageId("admin-site-assistant-check-later"), tone: "warning" },
  refused: { label: messageId("admin-site-assistant-check-refused"), tone: "danger" },
} as const;

const PROGRESS = {
  running: { label: messageId("admin-site-assistant-progress-running"), tone: "warning" },
  done: { label: messageId("admin-site-assistant-progress-done"), tone: "success" },
  failed: { label: messageId("admin-site-assistant-progress-failed"), tone: "danger" },
  not_run: { label: messageId("admin-site-assistant-progress-not-run"), tone: "neutral" },
  unknown: { label: messageId("admin-site-assistant-progress-unknown"), tone: "danger" },
} as const;

const ENDED = {
  done: { level: "success", title: messageId("admin-site-assistant-ended-done"), body: messageId("admin-site-assistant-ended-done-body") },
  failed: { level: "error", title: messageId("admin-site-assistant-ended-failed"), body: messageId("admin-site-assistant-ended-failed-body") },
  stopped: { level: "warning", title: messageId("admin-site-assistant-ended-stopped"), body: messageId("admin-site-assistant-ended-stopped-body") },
  unknown: { level: "error", title: messageId("admin-site-assistant-ended-unknown"), body: messageId("admin-site-assistant-ended-unknown-body") },
} as const;

const WITHHELD = {
  configuration: "admin-site-assistant-withheld-configuration",
  published_content: "admin-site-assistant-withheld-published",
  unpublished_content: "admin-site-assistant-withheld-unpublished",
  personal_data: "admin-site-assistant-withheld-personal",
} as const;

function isEvent(value: unknown): value is SiteAssistantEvent {
  return typeof value === "object" && value !== null && typeof (value as { type?: unknown }).type === "string";
}

/** What an event of the model's work is, in a sentence. */
export function activity(event: SiteAssistantEvent, t: Translate): string | null {
  switch (event.type) {
    case "asking":
      return t("admin-site-assistant-thinking");
    case "reading":
      return t("admin-site-assistant-reading", { tool: event.tool });
    case "drafted":
      return t(event.accepted ? "admin-site-assistant-drafted" : "admin-site-assistant-drafted-refused", { tool: event.tool });
    default:
      return null;
  }
}

/** What the person did to the plan last. */
interface Change {
  what: "moved" | "edited";
  number: number;
}

/** The number of steps that are done. */
function done(steps: SiteAssistantStep[]): number {
  return steps.filter((step) => step.progress === "done").length;
}

/** How the conversation stands, for whoever does not see it change. */
export function standing(conversation: SiteConversation, t: Translate): string {
  const { state, steps, ended } = conversation;
  const count = steps.length;
  if (state === "thinking") {
    return t("admin-site-assistant-busy-elsewhere");
  }
  if (state === "running" || state === "stopping") {
    return t(state === "running" ? "admin-site-assistant-running" : "admin-site-assistant-stopping", { done: done(steps), count });
  }
  if (ended !== null) {
    return t(ENDED[ended].title);
  }
  if (count > 0) {
    return t("admin-site-assistant-plan-ready", { count });
  }
  return conversation.said.length > 0 ? t("admin-site-assistant-no-plan") : "";
}

function Facts({ title, facts }: { title: string; facts: SiteAssistantFact[] }) {
  if (facts.length === 0) {
    return null;
  }
  return (
    <>
      <h4>{title}</h4>
      <dl className="key-value">
        {facts.map(({ name, value }, at) => (
          <div key={`${String(at)}-${name}`} className="key-value__item">
            <dt>{name}</dt>
            <dd className="prewrap">{value}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}

function Lines({ title, lines }: { title: string; lines: string[] }) {
  if (lines.length === 0) {
    return null;
  }
  return (
    <>
      <h4>{title}</h4>
      <ul>
        {lines.map((line, at) => (
          <li key={`${String(at)}-${line}`} className="prewrap">
            {line}
          </li>
        ))}
      </ul>
    </>
  );
}

type Value = SiteAssistantEdit["value"];

/** What the person can do with a step while the plan waits. */
interface StepActions {
  count: number;
  remove: () => void;
  move: (to: number, control: string) => void;
  edit: (values: Record<string, Value>) => void;
  /** The person confirmed this step by itself. */
  confirmed: boolean;
  confirm: (confirmed: boolean) => void;
}

/** The control for one value, of the kind that the value has. */
function ValueField({ id, edit, value, onChange }: { id: string; edit: SiteAssistantEdit; value: Value | null; onChange: (value: Value | null) => void }) {
  if (typeof edit.value === "boolean") {
    return <CheckboxField id={id} label={edit.name} checked={value === true} onCheckedChange={onChange} />;
  }
  const long = typeof edit.value === "string" && (edit.value.length > 80 || edit.value.includes("\n"));
  return (
    <Field id={id} label={edit.name}>
      {(control) =>
        typeof edit.value === "number" ? (
          <NumberInput {...control} required integer={Number.isInteger(edit.value)} value={typeof value === "number" ? value : null} onValueChange={onChange} />
        ) : (
          <TextArea {...control} rows={long ? 6 : 1} value={typeof value === "string" ? value : ""} onValueChange={onChange} />
        )
      }
    </Field>
  );
}

/** The values of a step to change: only what is another one now is sent. */
function EditStep({ step, number, onSave, onCancel }: { step: SiteAssistantStep; number: number; onSave: (values: Record<string, Value>) => void; onCancel: () => void }) {
  const t = useT();
  const id = useId();
  const { errors } = useShared();
  const refused = errorList(errors, "values");
  const [values, setValues] = useState<(Value | null)[]>(() => step.edits.map((edit) => edit.value));
  const submit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const changed: [string, Value][] = [];
    step.edits.forEach((edit, at) => {
      const value = values[at] ?? null;
      if (value !== null && value !== edit.value) {
        changed.push([edit.place, value]);
      }
    });
    if (changed.length === 0) {
      onCancel();
    } else {
      onSave(Object.fromEntries(changed));
    }
  };
  return (
    <form className="form" aria-label={t("admin-site-assistant-edit-form", { number })} aria-describedby={`${id}-help`} onSubmit={submit}>
      <p id={`${id}-help`}>{t("admin-site-assistant-edit-help")}</p>
      {refused.length > 0 && (
        <div role="alert">
          <FieldErrors id={`${id}-errors`} errors={refused} />
        </div>
      )}
      {step.edits.map((edit, at) => (
        <ValueField
          key={edit.place}
          id={`${id}-${String(at)}`}
          edit={edit}
          value={values[at] ?? null}
          onChange={(value) => {
            setValues((all) => all.map((one, index) => (index === at ? value : one)));
          }}
        />
      ))}
      <div className="form__actions">
        <Button type="submit" variant="primary">
          {t("admin-site-assistant-edit-save")}
        </Button>
        <Button onClick={onCancel}>{t("common-cancel")}</Button>
      </div>
    </form>
  );
}

/** Move, change and remove one step. */
function StepControls({ step, number, actions }: { step: SiteAssistantStep; number: number; actions: StepActions }) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const named = { number, step: step.sentence };
  return (
    <>
      <div className="form__actions">
        <Button
          id={`step-${String(number)}-up`}
          aria-label={t("admin-site-assistant-up-label", named)}
          disabled={number === 1}
          onClick={() => {
            actions.move(number - 1, "up");
          }}
        >
          {t("admin-site-assistant-up")}
        </Button>
        <Button
          id={`step-${String(number)}-down`}
          aria-label={t("admin-site-assistant-down-label", named)}
          disabled={number === actions.count}
          onClick={() => {
            actions.move(number + 1, "down");
          }}
        >
          {t("admin-site-assistant-down")}
        </Button>
        {step.edits.length > 0 && (
          <Button
            id={`step-${String(number)}-edit`}
            aria-label={t("admin-site-assistant-edit-label", named)}
            aria-expanded={editing}
            onClick={() => {
              setEditing(!editing);
            }}
          >
            {t("admin-site-assistant-edit")}
          </Button>
        )}
        <Button aria-label={t("admin-site-assistant-remove-label", named)} onClick={actions.remove}>
          {t("admin-site-assistant-remove")}
        </Button>
      </div>
      {editing && (
        <EditStep
          step={step}
          number={number}
          onSave={actions.edit}
          onCancel={() => {
            setEditing(false);
            document.getElementById(`step-${String(number)}-edit`)?.focus();
          }}
        />
      )}
    </>
  );
}

function Step({ step, number, actions }: { step: SiteAssistantStep; number: number; actions: StepActions | null }) {
  const t = useT();
  const badge = step.progress === "waiting" ? CHECK[step.check] : PROGRESS[step.progress];
  const begun = step.progress !== "waiting";
  return (
    <li>
      <h3>
        {step.sentence} <Badge tone={badge.tone}>{t(badge.label)}</Badge>
      </h3>
      {step.destroys !== null && (
        <Notice level="warning" title={t("admin-site-assistant-destroys-title")}>
          <p>{step.destroys}</p>
          {actions !== null && step.check !== "refused" && (
            <CheckboxField
              id={`step-${String(number)}-confirm`}
              label={t("admin-site-assistant-destroys-confirm", { number })}
              checked={actions.confirmed}
              onCheckedChange={actions.confirm}
            />
          )}
        </Notice>
      )}
      <Facts title={t("admin-site-assistant-step-values")} facts={step.input} />
      <Facts title={t("admin-site-assistant-step-about")} facts={step.about} />
      {!begun && step.check === "again" && <p>{t("admin-site-assistant-check-again-body")}</p>}
      {!begun && step.check === "later" && <p>{t("admin-site-assistant-check-later-body")}</p>}
      {!begun && <Lines title={t(step.check === "refused" ? "admin-site-assistant-step-refused" : "admin-site-assistant-step-found")} lines={step.lines} />}
      <Lines title={t(step.progress === "failed" ? "admin-site-assistant-step-failed" : "admin-site-assistant-step-result")} lines={step.result} />
      <p>
        <code>{step.tool}</code>
      </p>
      {actions !== null && <StepControls step={step} number={number} actions={actions} />}
    </li>
  );
}

/**
 * Keys that stay with a step when it is moved, and change when it is changed: a form that is open
 * for a step never becomes that of another.
 */
export function stepKeys(steps: SiteAssistantStep[]): string[] {
  const seen = new Map<string, number>();
  return steps.map((step) => {
    const own = JSON.stringify([step.tool, step.input]);
    const before = seen.get(own) ?? 0;
    seen.set(own, before + 1);
    return `${own}-${String(before)}`;
  });
}

/** The plan as the site describes it: a region of its own, so that it is never taken for the model's words. */
function Plan({ conversation, busy, onChanged }: { conversation: SiteConversation; busy: boolean; onChanged: (told: Change | null) => void }) {
  const t = useT();
  const { steps, digest, ended, state } = conversation;
  const refused = steps.some((step) => step.check === "refused");
  const changeable = state === "ready" && ended === null && !busy;
  // A plan with a refused step cannot be carried out, so it has no digest to send; what is left
  // of it is reached by removing steps, which names the plan by the one that was stored.
  const plan = digest ?? conversation.plan;
  // Confirmed is a step of the plan that is shown: of another plan it says nothing.
  const [agreed, setAgreed] = useState<{ plan: string | null; steps: number[] }>({ plan: null, steps: [] });
  const confirmed = agreed.plan === digest ? agreed.steps : [];
  const destroying = steps.flatMap((step, at) => (step.destroys === null ? [] : [at + 1]));
  const unconfirmed = destroying.some((number) => !confirmed.includes(number));
  // The control that was used, in its new place, once the plan is there again.
  const { errors } = useShared();
  const focusNext = useRef<string[]>([]);
  useEffect(() => {
    const wanted = focusNext.current;
    focusNext.current = [];
    if (errorList(errors, "values").length > 0) {
      return;
    }
    const controls = wanted.map((id) => document.getElementById(id));
    controls.find((control) => control !== null && !control.hasAttribute("disabled"))?.focus();
  }, [conversation, errors]);
  const change = (url: string, data: Record<string, FormDataConvertible>, told: Change | null) => {
    router.post(
      url,
      { plan, ...data },
      {
        preserveScroll: true,
        onSuccess: () => {
          onChanged(told);
        },
      },
    );
  };
  const actionsOf = (number: number): StepActions => ({
    count: steps.length,
    remove: () => {
      change(SITE_ASSISTANT_REMOVE_URL, { step: number }, null);
    },
    move: (to, control) => {
      focusNext.current = [control, "up", "down"].map((name) => `step-${String(to)}-${name}`);
      change(SITE_ASSISTANT_MOVE_URL, { step: number, to }, { what: "moved", number: to });
    },
    edit: (values) => {
      focusNext.current = [`step-${String(number)}-edit`];
      change(SITE_ASSISTANT_EDIT_URL, { step: number, values }, { what: "edited", number });
    },
    confirmed: confirmed.includes(number),
    confirm: (yes) => {
      setAgreed({ plan: digest, steps: yes ? [...confirmed, number] : confirmed.filter((one) => one !== number) });
    },
  });
  const keys = stepKeys(steps);
  const refusedRun = errorList(errors, "confirm");
  return (
    <section aria-labelledby="plan-heading">
      <h2 id="plan-heading">{t("admin-site-assistant-plan")}</h2>
      <p>{t("admin-site-assistant-plan-body")}</p>
      {changeable && refused && (
        <Notice level="warning" title={t("admin-site-assistant-refused-title")}>
          <p>{t("admin-site-assistant-refused-body")}</p>
        </Notice>
      )}
      <ol>
        {steps.map((step, at) => (
          <Step
            key={keys[at]}
            step={step}
            number={at + 1}
            actions={changeable && plan !== null ? actionsOf(at + 1) : null}
          />
        ))}
      </ol>
      {refusedRun.length > 0 && (
        <Notice level="error" title={t("admin-site-assistant-failed-title")}>
          <p>{refusedRun.join(" ")}</p>
        </Notice>
      )}
      {changeable && digest !== null && unconfirmed && <p>{t("admin-site-assistant-destroys-first")}</p>}
      {changeable && digest !== null && (
        <p>
          <ConfirmAction
            variant="primary"
            label={t("admin-site-assistant-run")}
            disabled={unconfirmed}
            title={t("admin-site-assistant-run-title", { count: steps.length })}
            message={t("admin-site-assistant-run-message")}
            onConfirm={() => {
              router.post(SITE_ASSISTANT_RUN_URL, { plan: digest, confirmed }, { preserveScroll: true });
            }}
          />
        </p>
      )}
    </section>
  );
}

/** What was said: the model's words are marked as such, and shown as text only. */
function Conversation({ conversation }: { conversation: SiteConversation }) {
  const t = useT();
  if (conversation.said.length === 0) {
    return null;
  }
  return (
    <section aria-labelledby="said-heading">
      <h2 id="said-heading">{t("admin-site-assistant-said")}</h2>
      <ol className="list--plain">
        {conversation.said.map(({ who, text }, at) => (
          <li key={at}>
            <h3>{t(who === "person" ? "admin-site-assistant-you" : "admin-site-assistant-model")}</h3>
            <p className="prewrap">{text}</p>
          </li>
        ))}
      </ol>
      <p>{t("admin-site-assistant-model-note")}</p>
    </section>
  );
}

/** Asks how far it is for as long as `active`. */
function usePollWhile(active: boolean) {
  const { start, stop } = usePoll(RUN_POLL_MS, ONLY_CONVERSATION, { autoStart: false });
  const poll = useRef({ start, stop });
  useEffect(() => {
    poll.current = { start, stop };
  });
  useEffect(() => {
    if (!active) {
      return;
    }
    poll.current.start();
    return () => {
      poll.current.stop();
    };
  }, [active]);
}

function Assistant({ conversation, max }: { conversation: SiteConversation; max: number }) {
  const t = useT();
  const form = useAppForm<{ message: string }>({ message: "" });
  // What the model is at, while this window waits for it.
  const [working, setWorking] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<Record<string, string[]>>({});
  const controller = useRef<AbortController | null>(null);
  const [changed, setChanged] = useState<Change | null>(null);
  const asking = working !== null;
  const { state, steps, ended } = conversation;
  const running = state === "running" || state === "stopping";
  usePollWhile(!asking && state !== "ready");

  // Leaving the page stops the model (the server ends the turn when we disconnect).
  useEffect(
    () => () => {
      controller.current?.abort();
    },
    [],
  );

  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const abort = new AbortController();
    controller.current = abort;
    setFieldErrors({});
    setFailure(null);
    setChanged(null);
    setWorking(t("admin-site-assistant-thinking"));
    let finished = false;
    const onEvent = (value: unknown) => {
      if (!isEvent(value) || abort.signal.aborted) {
        return;
      }
      if (value.type === "error") {
        finished = true;
        setFieldErrors(value.fields);
        setFailure(value.message);
      } else if (value.type === "done") {
        finished = true;
        form.set("message", "");
      } else {
        setWorking(activity(value, t));
      }
    };
    postStream(SITE_ASSISTANT_ASK_URL, form.data, onEvent, abort.signal)
      .then(() => {
        if (!finished && !abort.signal.aborted) {
          setFailure(t("admin-site-assistant-connection"));
        }
      })
      .catch((error: unknown) => {
        if (abort.signal.aborted) {
          return;
        }
        if (error instanceof StreamError) {
          setFieldErrors(error.fields);
          setFailure(error.message);
        } else {
          setFailure(t("admin-site-assistant-connection"));
        }
      })
      .finally(() => {
        if (controller.current === abort) {
          controller.current = null;
          setWorking(null);
          router.reload(ONLY_CONVERSATION);
        }
      });
  };

  const changedStep = changed !== null && state === "ready" && ended === null ? steps[changed.number - 1] : undefined;
  const told =
    changed !== null && changedStep !== undefined
      ? t(changed.what === "moved" ? "admin-site-assistant-moved" : "admin-site-assistant-edited", { number: changed.number, step: changedStep.sentence })
      : standing(conversation, t);

  const clear = () => {
    setChanged(null);
    router.post(SITE_ASSISTANT_CLEAR_URL, {}, { preserveScroll: true });
  };

  return (
    <>
      {conversation.withheld.length > 0 && (
        <Notice level="info" title={t("admin-site-assistant-withheld-title")}>
          <ul>
            {conversation.withheld.map((data) => (
              <li key={data}>{t(WITHHELD[data])}</li>
            ))}
          </ul>
        </Notice>
      )}
      <Conversation conversation={conversation} />
      {conversation.note !== null && (
        <Notice level="warning">
          <p>{conversation.note}</p>
        </Notice>
      )}
      {/* Always there, so that what changes in it is read out. */}
      <p role="status">{working ?? told}</p>
      {ended !== null && (
        <Notice level={ENDED[ended].level} title={t(ENDED[ended].title)}>
          <p>{t(ENDED[ended].body, { done: done(steps), count: steps.length })}</p>
        </Notice>
      )}
      {steps.length > 0 && <Plan conversation={conversation} busy={asking} onChanged={setChanged} />}
      {failure !== null && (
        <Notice level="error" title={t("admin-site-assistant-failed-title")}>
          <p>{failure}</p>
        </Notice>
      )}
      <form className="form" aria-label={t("admin-site-assistant-title")} onSubmit={onSubmit}>
        <Field
          id="message"
          label={t(conversation.said.length === 0 ? "admin-site-assistant-message" : "admin-site-assistant-message-more")}
          description={t("admin-site-assistant-message-help")}
          errors={fieldErrors.message}
          required
        >
          {(control) => (
            <TextArea
              {...control}
              rows={5}
              maxLength={max}
              readOnly={asking}
              value={form.data.message}
              onValueChange={(value) => {
                form.set("message", value);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          {!asking && (
            <Button type="submit" variant="primary" disabled={state !== "ready" || conversation.messages_left === 0}>
              {t("admin-site-assistant-send")}
            </Button>
          )}
          {asking && (
            <Button
              onClick={() => {
                controller.current?.abort();
              }}
            >
              {t("common-cancel")}
            </Button>
          )}
          {!asking && state !== "ready" && (
            <Button onClick={clear} disabled={state === "stopping"}>
              {t(running ? "admin-site-assistant-stop" : "admin-site-assistant-stop-other")}
            </Button>
          )}
          {!asking && state === "ready" && conversation.said.length > 0 && (
            <ConfirmAction
              label={t("admin-site-assistant-clear")}
              title={t("admin-site-assistant-clear-title")}
              message={t("admin-site-assistant-clear-message")}
              onConfirm={clear}
            />
          )}
        </div>
      </form>
      {conversation.messages_left === 0 && <p>{t("admin-site-assistant-full")}</p>}
      {conversation.expires_at !== null && conversation.said.length > 0 && (
        <p>
          {t("admin-site-assistant-expires")} <Time value={conversation.expires_at} />
        </p>
      )}
    </>
  );
}

/** Say what the site should have, read the plan, change it, carry it out. */
export default function SiteAssistantPage({ conversation, max_message }: SiteAssistantProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-site-assistant-title")} description={t("admin-site-assistant-description")} />
      {conversation === null ? (
        <Notice level="info" title={t("admin-site-assistant-off-title")}>
          <p>{t("admin-site-assistant-off-body")}</p>
        </Notice>
      ) : (
        <Assistant conversation={conversation} max={max_message} />
      )}
    </>
  );
}
