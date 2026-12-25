import { router, usePoll } from "@inertiajs/react";
import { useEffect, useRef, useState, type SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { ConfirmAction } from "../../components/Dialog";
import { Badge, Notice, Time } from "../../components/display";
import { Field } from "../../components/Field";
import { TextArea } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT, type Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { SITE_ASSISTANT_ASK_URL, SITE_ASSISTANT_CLEAR_URL, SITE_ASSISTANT_REMOVE_URL, SITE_ASSISTANT_RUN_URL } from "../../lib/routes";
import { StreamError, postStream } from "../../lib/stream";
import type { SiteAssistantEvent, SiteAssistantFact, SiteAssistantProps, SiteAssistantStep, SiteConversation } from "../../types/contract";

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

function Step({ step, number, onRemove }: { step: SiteAssistantStep; number: number; onRemove: (() => void) | null }) {
  const t = useT();
  const badge = step.progress === "waiting" ? CHECK[step.check] : PROGRESS[step.progress];
  const begun = step.progress !== "waiting";
  return (
    <li>
      <h3>
        {step.sentence} <Badge tone={badge.tone}>{t(badge.label)}</Badge>
      </h3>
      <Facts title={t("admin-site-assistant-step-values")} facts={step.input} />
      <Facts title={t("admin-site-assistant-step-about")} facts={step.about} />
      {!begun && step.check === "again" && <p>{t("admin-site-assistant-check-again-body")}</p>}
      {!begun && step.check === "later" && <p>{t("admin-site-assistant-check-later-body")}</p>}
      {!begun && <Lines title={t(step.check === "refused" ? "admin-site-assistant-step-refused" : "admin-site-assistant-step-found")} lines={step.lines} />}
      <Lines title={t(step.progress === "failed" ? "admin-site-assistant-step-failed" : "admin-site-assistant-step-result")} lines={step.result} />
      <p>
        <code>{step.tool}</code>
      </p>
      {onRemove !== null && (
        <Button aria-label={t("admin-site-assistant-remove-label", { number, step: step.sentence })} onClick={onRemove}>
          {t("admin-site-assistant-remove")}
        </Button>
      )}
    </li>
  );
}

/** The plan as the site describes it: a region of its own, so that it is never taken for the model's words. */
function Plan({ conversation, busy }: { conversation: SiteConversation; busy: boolean }) {
  const t = useT();
  const { steps, digest, ended, state } = conversation;
  const refused = steps.some((step) => step.check === "refused");
  const changeable = state === "ready" && ended === null && !busy;
  // A plan with a refused step cannot be carried out, so it has no digest to send; what is left
  // of it is reached by removing steps, which names the plan by the one that was stored.
  const plan = digest ?? conversation.plan;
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
            key={`${String(at)}-${step.sentence}`}
            step={step}
            number={at + 1}
            onRemove={
              changeable && plan !== null
                ? () => {
                    router.post(SITE_ASSISTANT_REMOVE_URL, { plan, step: at + 1 }, { preserveScroll: true });
                  }
                : null
            }
          />
        ))}
      </ol>
      {changeable && digest !== null && (
        <p>
          <ConfirmAction
            variant="primary"
            label={t("admin-site-assistant-run")}
            title={t("admin-site-assistant-run-title", { count: steps.length })}
            message={t("admin-site-assistant-run-message")}
            onConfirm={() => {
              router.post(SITE_ASSISTANT_RUN_URL, { plan: digest }, { preserveScroll: true });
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

  const clear = () => {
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
      <p role="status">{working ?? standing(conversation, t)}</p>
      {ended !== null && (
        <Notice level={ENDED[ended].level} title={t(ENDED[ended].title)}>
          <p>{t(ENDED[ended].body, { done: done(steps), count: steps.length })}</p>
        </Notice>
      )}
      {steps.length > 0 && <Plan conversation={conversation} busy={asking} />}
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
