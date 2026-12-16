import { useEffect, useRef, useState, type SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Notice } from "../../components/display";
import { Field } from "../../components/Field";
import { TextArea, TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT, type Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import { MACHINE_NAME_PATTERN } from "../../lib/format";
import { StreamError, postStream } from "../../lib/stream";
import type { AssistantEvent, AssistantPayload, AssistantProps, PluginDraft } from "../../types/contract";

function FileViewer({ files }: { files: PluginDraft["files"] }) {
  const t = useT();
  const [selected, setSelected] = useState(0);
  const file = files[selected] ?? files[0];
  if (!file) {
    return <p className="empty-state">{t("admin-assistant-no-files")}</p>;
  }
  return (
    <div className="file-viewer">
      <ul className="file-viewer__list" aria-label={t("admin-assistant-files")}>
        {files.map((entry, index) => (
          <li key={entry.path}>
            <button
              type="button"
              className="file-viewer__file"
              aria-pressed={entry === file}
              onClick={() => {
                setSelected(index);
              }}
            >
              {entry.path}
            </button>
          </li>
        ))}
      </ul>
      <figure className="file-viewer__content">
        <figcaption>
          <code>{file.path}</code>
        </figcaption>
        <pre className="code-block">
          <code>{file.content}</code>
        </pre>
      </figure>
    </div>
  );
}

/** How a customisation's capabilities differ from the original package's. */
function CapabilityChanges({ changes }: { changes: NonNullable<PluginDraft["capability_changes"]> }) {
  const t = useT();
  const rows: [string, string[]][] = [
    [messageId("admin-assistant-kept"), changes.kept],
    [messageId("admin-assistant-removed"), changes.removed],
    [messageId("admin-assistant-added"), changes.added],
  ];
  return (
    <>
      <h3>{t("admin-assistant-changes")}</h3>
      <dl className="key-value">
        {rows.map(([label, items]) => (
          <div key={label} className="key-value__item">
            <dt>{t(label)}</dt>
            <dd>{items.length === 0 ? t("common-none") : items.map((item) => <code key={item}>{item} </code>)}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}

function Draft({ draft }: { draft: PluginDraft }) {
  const t = useT();
  return (
    <section aria-labelledby="draft-heading" className="draft">
      <h2 id="draft-heading">{t("admin-assistant-draft")}</h2>
      <p className="prewrap">{draft.summary}</p>
      {draft.warnings.length > 0 && (
        <Notice level="warning" title={t("admin-assistant-warnings")}>
          <ul>
            {draft.warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Notice>
      )}
      <h3>{t("admin-assistant-requested")}</h3>
      {draft.requested_capabilities.length === 0 ? (
        <p>{t("admin-assistant-none")}</p>
      ) : (
        <dl className="key-value">
          {draft.requested_capabilities.map((request) => (
            <div key={request.capability} className="key-value__item">
              <dt>
                <code>{request.capability}</code>
              </dt>
              <dd>{request.reason}</dd>
            </div>
          ))}
        </dl>
      )}
      {draft.capability_changes !== null && <CapabilityChanges changes={draft.capability_changes} />}
      <h3>{t("admin-assistant-dependencies")}</h3>
      {draft.dependencies.length === 0 ? (
        <p>{t("admin-assistant-sdk-only")}</p>
      ) : (
        <ul>
          {draft.dependencies.map((dependency) => (
            <li key={dependency.name}>
              <code>{dependency.name}</code>
              {dependency.features.length > 0 && <> {t("admin-assistant-features", { list: dependency.features.join(", ") })}</>}
            </li>
          ))}
        </ul>
      )}
      <h3>{t("admin-assistant-files")}</h3>
      <FileViewer files={draft.files} />
    </section>
  );
}

/** Most characters of the model's running text kept on screen. */
export const MAX_PROGRESS_TEXT = 20_000;

/** A generation in progress. */
export interface Running {
  state: "running";
  round: number;
  text: string;
  activity: string;
  rejections: number;
}

/** Where a generation stands. */
export type Generation =
  | { state: "idle" }
  | Running
  | { state: "done"; draft: PluginDraft }
  | { state: "failed"; message: string }
  | { state: "cancelled" };

/** The state of a generation that has just been requested. */
function starting(t: Translate): Running {
  return { state: "running", round: 0, text: "", activity: t("admin-assistant-sending"), rejections: 0 };
}

function isEvent(value: unknown): value is AssistantEvent {
  return typeof value === "object" && value !== null && typeof (value as { type?: unknown }).type === "string";
}

/** The generation after `event`. */
export function advance(generation: Generation, event: AssistantEvent, t: Translate): Generation {
  if (event.type === "draft") {
    return { state: "done", draft: event.draft };
  }
  if (event.type === "error") {
    return { state: "failed", message: event.message };
  }
  const running: Running = generation.state === "running" ? generation : starting(t);
  switch (event.type) {
    case "round":
      return {
        ...running,
        round: event.round,
        activity: event.round === 1 ? t("admin-assistant-working") : t("admin-assistant-revising", { round: event.round }),
      };
    case "text":
      return { ...running, text: (running.text + event.text).slice(-MAX_PROGRESS_TEXT) };
    case "tool":
      return { ...running, activity: t("admin-assistant-submitting") };
    case "rejected":
      return {
        ...running,
        rejections: running.rejections + 1,
        activity: t("admin-assistant-rejected", { round: event.round, problems: event.problems }),
      };
  }
}

function Progress({ generation, onCancel }: { generation: Running; onCancel: () => void }) {
  const t = useT();
  return (
    <section aria-labelledby="progress-heading" className="draft-progress">
      <h2 id="progress-heading">{t("admin-assistant-progress")}</h2>
      <p role="status" aria-live="polite">
        {generation.activity}
      </p>
      {generation.text !== "" && (
        <pre className="code-block prewrap" aria-label={t("admin-assistant-output")}>
          {generation.text}
        </pre>
      )}
      <div className="form__actions">
        <Button variant="secondary" onClick={onCancel}>
          {t("common-cancel")}
        </Button>
      </div>
    </section>
  );
}

export default function Assistant({ configured, draft }: AssistantProps) {
  const t = useT();
  const form = useAppForm<AssistantPayload>({ instructions: "", plugin_id: "" });
  const [generation, setGeneration] = useState<Generation>({ state: "idle" });
  const [fieldErrors, setFieldErrors] = useState<Record<string, string[]>>({});
  const controller = useRef<AbortController | null>(null);

  // Leaving the page cancels a running generation (the server stops when we disconnect).
  useEffect(
    () => () => {
      controller.current?.abort();
    },
    [],
  );

  const cancel = () => {
    controller.current?.abort();
  };

  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    controller.current?.abort();
    const abort = new AbortController();
    controller.current = abort;
    setFieldErrors({});
    const initial = starting(t);
    setGeneration(initial);
    let current: Generation = initial;
    const onEvent = (value: unknown) => {
      if (isEvent(value) && !abort.signal.aborted) {
        current = advance(current, value, t);
        if (value.type === "error") {
          setFieldErrors(value.fields);
        }
        setGeneration(current);
      }
    };
    postStream("/admin/assistant/stream", form.data, onEvent, abort.signal)
      .then(() => {
        if (current.state === "running" && !abort.signal.aborted) {
          setGeneration({ state: "failed", message: t("admin-assistant-connection-ended") });
        }
      })
      .catch((error: unknown) => {
        if (abort.signal.aborted) {
          setGeneration({ state: "cancelled" });
        } else if (error instanceof StreamError) {
          setFieldErrors(error.fields);
          setGeneration({ state: "failed", message: error.message });
        } else {
          setGeneration({ state: "failed", message: t("admin-assistant-connection-failed") });
        }
      })
      .finally(() => {
        if (controller.current === abort) {
          controller.current = null;
        }
      });
  };

  const errorsFor = (key: string) => fieldErrors[key] ?? form.error(key);
  const running = generation.state === "running";
  const shown = generation.state === "done" ? generation.draft : generation.state === "idle" ? draft : null;
  return (
    <>
      <PageHeader
        title={t("admin-assistant-title")}
        description={t("admin-assistant-description")}
      />
      {!configured && (
        <Notice level="info" title={t("admin-assistant-not-configured-title")}>
          {t("admin-assistant-not-configured-body")}
        </Notice>
      )}
      <form className="form" onSubmit={onSubmit}>
        <fieldset disabled={!configured || running} className="fieldset--plain">
          <legend className="visually-hidden">{t("admin-assistant-request-legend")}</legend>
          <Field
            id="plugin_id"
            label={t("admin-assistant-plugin-id")}
            description={t("admin-assistant-plugin-id-help")}
            errors={errorsFor("plugin_id")}
            required
          >
            {(control) => (
              <TextInput
                {...control}
                className="input--code"
                pattern={MACHINE_NAME_PATTERN}
                value={form.data.plugin_id}
                onValueChange={(value) => {
                  form.set("plugin_id", value);
                }}
              />
            )}
          </Field>
          <Field id="instructions" label={t("admin-assistant-instructions")} errors={errorsFor("instructions")} required>
            {(control) => (
              <TextArea
                {...control}
                rows={8}
                value={form.data.instructions}
                onValueChange={(value) => {
                  form.set("instructions", value);
                }}
              />
            )}
          </Field>
          <div className="form__actions">
            <Button type="submit" variant="primary">
              {running ? t("admin-assistant-generating-button") : t("admin-assistant-generate")}
            </Button>
          </div>
        </fieldset>
      </form>
      {generation.state === "running" && <Progress generation={generation} onCancel={cancel} />}
      {generation.state === "failed" && (
        <Notice level="error" title={t("admin-assistant-failed-title")}>
          {generation.message}
        </Notice>
      )}
      {generation.state === "cancelled" && (
        <Notice level="info" title={t("admin-assistant-cancelled-title")}>
          {t("admin-assistant-cancelled-body")}
        </Notice>
      )}
      {shown && <Draft draft={shown} />}
    </>
  );
}
