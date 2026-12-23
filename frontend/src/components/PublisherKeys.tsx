import { useState, type SubmitEvent } from "react";
import { useAppForm, type AppForm } from "../hooks/useAppForm";
import { useShared } from "../hooks/useShared";
import { PLUGIN_KEY_REVOKE_URL } from "../lib/routes";
import type { PublisherKey, RevokeKeyPayload } from "../types/contract";
import { useT } from "../hooks/useMessages";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";

/** The setting that leaves out the key that came with Corlith. */
const TRUST_OFFICIAL_OFF = "plugins.trust_official_publisher = false";
const HEX_KEY = /^[0-9a-f]{64}$/;

/** `text` as a publisher key (trimmed, lowercase), or `null` when it is not 64 hex digits. */
export function parseKey(text: string): string | null {
  const key = text.trim().toLowerCase();
  return HEX_KEY.test(key) ? key : null;
}

/** Whose key it is when it came with Corlith, and how to leave it out. */
function OfficialKey({ entry }: { entry: PublisherKey }) {
  const t = useT();
  return entry.official === true ? (
    <p className="field__description">
      {t("browse-key-official")} <code>{TRUST_OFFICIAL_OFF}</code>
    </p>
  ) : null;
}

function KeyState({ entry }: { entry: PublisherKey }) {
  const t = useT();
  if (entry.revoked !== null) {
    return <Badge tone="danger">{t("admin-plugins-key-revoked")}</Badge>;
  }
  return entry.trusted ? <Badge tone="success">{t("admin-plugins-key-trusted")}</Badge> : <Badge>{t("admin-plugins-key-not-trusted")}</Badge>;
}

const EMPTY: RevokeKeyPayload = { key: "", reason: "", password: "" };

/** Asks for the reason and the current password before revoking `form.data.key`. */
function RevokeDialog({
  open,
  form,
  onCancel,
  onRevoke,
}: {
  open: boolean;
  form: AppForm<RevokeKeyPayload>;
  onCancel: () => void;
  onRevoke: () => void;
}) {
  const t = useT();
  return (
    <Dialog
      open={open}
      title={t("admin-plugins-revoke-title")}
      onClose={onCancel}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={onCancel}>{t("common-cancel")}</Button>
          <Button
            variant="danger"
            disabled={form.processing || form.data.reason.trim() === "" || form.data.password === ""}
            onClick={onRevoke}
          >
            {t("admin-plugins-revoke-confirm")}
          </Button>
        </>
      }
    >
      <Notice level="warning" title={t("admin-plugins-revoke-warning-title")}>
        <ul>
          <li>{t("admin-plugins-revoke-1")}</li>
          <li>{t("admin-plugins-revoke-2")}</li>
          <li>{t("admin-plugins-revoke-3")}</li>
        </ul>
      </Notice>
      <Field id="revoke-key" label={t("admin-plugins-revoke-key-label")} errors={form.error("key")}>
        {(control) => <input {...control} className="input publisher-key__hex" value={form.data.key} readOnly />}
      </Field>
      <Field
        id="revoke-reason"
        label={t("admin-plugins-reason-label")}
        description={t("admin-plugins-revoke-reason-help")}
        errors={form.error("reason")}
        required
      >
        {(control) => (
          <TextInput
            {...control}
            value={form.data.reason}
            onValueChange={(reason) => {
              form.set("reason", reason);
            }}
          />
        )}
      </Field>
      <Field
        id="revoke-password"
        label={t("admin-plugins-password-label")}
        description={t("admin-plugins-revoke-password-help")}
        errors={form.error("password")}
        required
      >
        {(control) => (
          <TextInput
            {...control}
            type="password"
            autoComplete="current-password"
            value={form.data.password}
            onValueChange={(password) => {
              form.set("password", password);
            }}
          />
        )}
      </Field>
    </Dialog>
  );
}

/**
 * The site's publisher keys: trusted ones and revoked ones (with the reason). An
 * administrator may revoke a listed key, or any key by its hex digits.
 */
export function PublisherKeys({ keys }: { keys: PublisherKey[] }) {
  const t = useT();
  const { auth } = useShared();
  const form = useAppForm<RevokeKeyPayload>(EMPTY);
  const [open, setOpen] = useState(false);
  const [hex, setHex] = useState("");
  const typed = parseKey(hex);
  const start = (key: string) => {
    form.update(() => ({ ...EMPTY, key }));
    setOpen(true);
  };
  const cancel = () => {
    setOpen(false);
    form.update(() => EMPTY);
  };
  const revoke = () => {
    form.submit("post", PLUGIN_KEY_REVOKE_URL, {
      // A refused revocation (wrong password, no reason) keeps the dialog open with the error.
      preserveState: true,
      onError: () => {
        form.set("password", "");
      },
      onSuccess: () => {
        setOpen(false);
        setHex("");
        form.update(() => EMPTY);
      },
    });
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (typed !== null) {
      start(typed);
    }
  };
  return (
    <section className="card publisher-keys" aria-labelledby="publisher-keys-heading">
      <h2 id="publisher-keys-heading">{t("admin-plugins-keys-heading")}</h2>
      <details className="fold">
        <summary>{t("admin-plugins-keys-fold", { count: keys.length })}</summary>
      <p className="field__description">{t("admin-plugins-keys-description")}</p>
      {keys.length === 0 ? (
        <p className="empty-state">{t("admin-plugins-keys-empty")}</p>
      ) : (
        <ul className="publisher-keys__list">
          {keys.map((entry) => (
            <li key={entry.key} className="publisher-key">
              <div className="publisher-key__header">
                <strong>{entry.fingerprint}</strong> <KeyState entry={entry} />
                {auth.is_admin && entry.revoked === null && (
                  <Button
                    aria-label={t("admin-plugins-key-revoke-aria", { fingerprint: entry.fingerprint })}
                    aria-haspopup="dialog"
                    variant="danger"
                    onClick={() => {
                      start(entry.key);
                    }}
                  >
                    {t("admin-plugins-key-revoke")}
                  </Button>
                )}
              </div>
              <code className="publisher-key__hex">{entry.key}</code>
              {entry.trusted && (
                <p className="plugin__meta">
                  {entry.scope === null ? t("admin-plugins-key-scope-any") : t("admin-plugins-key-scope", { scope: entry.scope })}
                </p>
              )}
              <OfficialKey entry={entry} />
              {entry.revoked !== null && <p className="plugin__meta">{t("admin-plugins-key-revoked-reason", { reason: entry.revoked })}</p>}
            </li>
          ))}
        </ul>
      )}
      {auth.is_admin && (
        <>
          <form className="form" onSubmit={onSubmit} aria-labelledby="revoke-any-heading">
            <h3 id="revoke-any-heading">{t("admin-plugins-key-revoke-any")}</h3>
            <Field
              id="revoke-hex"
              label={t("admin-plugins-key-hex-label")}
              description={t("admin-plugins-key-hex-help")}
              errors={hex.trim() !== "" && typed === null ? [t("admin-plugins-key-hex-invalid")] : []}
            >
              {(control) => (
                <TextInput
                  {...control}
                  className="publisher-key__hex"
                  spellCheck={false}
                  autoComplete="off"
                  value={hex}
                  onValueChange={setHex}
                />
              )}
            </Field>
            <div className="form__actions">
              <Button type="submit" variant="danger" aria-haspopup="dialog" disabled={typed === null}>
                {t("admin-plugins-key-revoke-this")}
              </Button>
            </div>
          </form>
        </>
      )}
      </details>
      {auth.is_admin && <RevokeDialog open={open} form={form} onCancel={cancel} onRevoke={revoke} />}
    </section>
  );
}
