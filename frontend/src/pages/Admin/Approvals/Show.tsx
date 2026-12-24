import { router } from "@inertiajs/react";
import { Fragment, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { approvalUrl } from "../../../lib/routes";
import type { ApprovalDescription, ApprovalShowProps } from "../../../types/contract";
import { Asker } from "./Asker";
import { STATE_LABEL, STATE_TONE } from "./states";

function RefuseForm({ id }: { id: string }) {
  const t = useT();
  const form = useAppForm<{ note: string }>({ note: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", approvalUrl(id, "refuse"), { preserveState: "errors" });
  };
  return (
    <form className="form" aria-label={t("admin-approvals-refuse")} onSubmit={onSubmit}>
      <Field
        id="refuse-note"
        label={t("admin-approvals-refuse-note")}
        description={t("admin-approvals-refuse-note-description")}
        errors={form.error("note")}
      >
        {(control) => (
          <TextInput
            {...control}
            value={form.data.note}
            maxLength={500}
            onValueChange={(note) => {
              form.set("note", note);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" disabled={form.processing}>
          {t("admin-approvals-refuse")}
        </Button>
      </div>
    </form>
  );
}

function Lines({ title, lines }: { title: string; lines: string[] }) {
  if (lines.length === 0) {
    return null;
  }
  return (
    <>
      <h3>{title}</h3>
      <ul>
        {lines.map((line, position) => (
          <li key={`${String(position)}-${line}`}>{line}</li>
        ))}
      </ul>
    </>
  );
}

/** What the site itself says: a region of its own, so that it is never taken for the asker's words. */
function SiteSays({ site, refuses }: { site: ApprovalDescription | null; refuses: string | null }) {
  const t = useT();
  if (site === null && refuses === null) {
    return null;
  }
  return (
    <section aria-labelledby="approval-site">
      <h2 id="approval-site">{t("admin-approvals-site-title")}</h2>
      {refuses !== null && (
        <Notice level="warning" title={t("admin-approvals-site-refuses")}>
          <p>{refuses}</p>
        </Notice>
      )}
      {site !== null && (
        <>
          <dl className="key-value">
            {site.facts.map(({ name, value }) => (
              <Fragment key={name}>
                <dt>{name}</dt>
                <dd>{value}</dd>
              </Fragment>
            ))}
          </dl>
          <Lines title={t("admin-approvals-site-removes")} lines={site.removes} />
          <Lines title={t("admin-approvals-site-changes")} lines={site.changes} />
          <Lines title={t("admin-approvals-site-unseen")} lines={site.unseen} />
          {site.unseen.length > 0 && <p>{t("admin-approvals-site-unseen-message")}</p>}
        </>
      )}
    </section>
  );
}

/**
 * One request: what the site says it is about, then what whoever asks wrote, each in a region with
 * a name of its own. Both are shown as text only.
 */
export default function ApprovalShow({ request, readable, input, reason, about, refused_now, changed, plan, note }: ApprovalShowProps) {
  const t = useT();
  const { id, tool } = request;
  const waiting = request.state === "waiting";
  return (
    <>
      <PageHeader title={tool} />
      <dl className="key-value">
        <dt>{t("admin-approvals-state")}</dt>
        <dd>
          <Badge tone={STATE_TONE[request.state]}>{t(STATE_LABEL[request.state])}</Badge>
        </dd>
        <dt>{t("admin-approvals-asker")}</dt>
        <dd>
          <Asker request={request} />
        </dd>
        <dt>{t("admin-approvals-asked")}</dt>
        <dd>
          <Time value={request.created_at} />
        </dd>
        <dt>{t("admin-approvals-ends")}</dt>
        <dd>
          <Time value={request.ended_at ?? request.expires_at} />
        </dd>
        {request.decided_by !== null && (
          <>
            <dt>{t("admin-approvals-decided-by")}</dt>
            <dd>{request.decided_by}</dd>
          </>
        )}
        {note !== null && (
          <>
            <dt>{t("admin-approvals-note")}</dt>
            <dd>{note}</dd>
          </>
        )}
      </dl>
      {readable ? (
        <>
          {changed && (
            <Notice level="info" title={t("admin-approvals-changed-title")}>
              <p>{t("admin-approvals-changed-message")}</p>
            </Notice>
          )}
          <SiteSays site={about} refuses={refused_now} />
          <section aria-labelledby="approval-asker">
            <h2 id="approval-asker">{t("admin-approvals-outside-title")}</h2>
            <p>{t("admin-approvals-outside-message")}</p>
            <h3>{t("admin-approvals-reason")}</h3>
            <p>{reason === "" ? t("admin-approvals-no-reason") : reason}</p>
            <h3>{t("admin-approvals-input")}</h3>
            <pre className="audit__summary">{JSON.stringify(input, null, 2)}</pre>
          </section>
        </>
      ) : (
        <Notice level="info" title={t("admin-approvals-hidden-title")}>
          <p>{t("admin-approvals-hidden-message")}</p>
        </Notice>
      )}
      {waiting && (
        <>
          <h2>{t("admin-approvals-decide")}</h2>
          {readable && plan !== null && about !== null && about.unseen.length === 0 && (
            <p>
              <ConfirmAction
                label={t("admin-approvals-approve")}
                title={t("admin-approvals-approve-title", { tool })}
                message={t("admin-approvals-approve-message")}
                onConfirm={() => {
                  router.post(approvalUrl(id, "approve"), { plan });
                }}
              />
            </p>
          )}
          <RefuseForm id={id} />
        </>
      )}
    </>
  );
}
