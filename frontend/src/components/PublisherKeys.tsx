import { useState, type SubmitEvent } from "react";
import { useAppForm, type AppForm } from "../hooks/useAppForm";
import { useShared } from "../hooks/useShared";
import { PLUGIN_KEY_REVOKE_URL } from "../lib/routes";
import type { PublisherKey, RevokeKeyPayload } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";

const HEX_KEY = /^[0-9a-f]{64}$/;

/** `text` as a publisher key (trimmed, lowercase), or `null` when it is not 64 hex digits. */
export function parseKey(text: string): string | null {
  const key = text.trim().toLowerCase();
  return HEX_KEY.test(key) ? key : null;
}

function KeyState({ entry }: { entry: PublisherKey }) {
  if (entry.revoked !== null) {
    return <Badge tone="danger">Revoked</Badge>;
  }
  return entry.trusted ? <Badge tone="success">Trusted</Badge> : <Badge>Not trusted</Badge>;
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
  return (
    <Dialog
      open={open}
      title="Revoke this publisher key?"
      onClose={onCancel}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={onCancel}>Cancel</Button>
          <Button
            variant="danger"
            disabled={form.processing || form.data.reason.trim() === "" || form.data.password === ""}
            onClick={onRevoke}
          >
            Revoke permanently
          </Button>
        </>
      }
    >
      <Notice level="warning" title="This cannot be undone">
        <ul>
          <li>Nothing this key signed installs or runs on this site again.</li>
          <li>Every plugin it signed stops now.</li>
          <li>
            Security-critical plugins it signed are held: their restrictions keep denying until you disable or uninstall
            them.
          </li>
        </ul>
      </Notice>
      <Field id="revoke-key" label="Publisher key" errors={form.error("key")}>
        {(control) => <input {...control} className="input publisher-key__hex" value={form.data.key} readOnly />}
      </Field>
      <Field
        id="revoke-reason"
        label="Reason"
        description="Recorded in the audit log and shown beside the key."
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
        label="Your current password"
        description="Revoking a key stops plugins site-wide; confirm it is you."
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
      <h2 id="publisher-keys-heading">Publisher keys</h2>
      <p className="field__description">
        Packages signed by a trusted key install as trusted. A revoked key is refused for good: nothing it signed installs
        or runs.
      </p>
      {keys.length === 0 ? (
        <p className="empty-state">No publisher keys are trusted or revoked.</p>
      ) : (
        <ul className="publisher-keys__list">
          {keys.map((entry) => (
            <li key={entry.key} className="publisher-key">
              <div className="publisher-key__header">
                <strong>{entry.fingerprint}</strong> <KeyState entry={entry} />
                {auth.is_admin && entry.revoked === null && (
                  <Button
                    aria-label={`Revoke key ${entry.fingerprint}`}
                    aria-haspopup="dialog"
                    variant="danger"
                    onClick={() => {
                      start(entry.key);
                    }}
                  >
                    Revoke
                  </Button>
                )}
              </div>
              <code className="publisher-key__hex">{entry.key}</code>
              {entry.trusted && (
                <p className="plugin__meta">
                  {entry.scope === null ? "Trusted for any plugin." : `Trusted for plugins: ${entry.scope}.`}
                </p>
              )}
              {entry.revoked !== null && <p className="plugin__meta">Revoked: {entry.revoked}</p>}
            </li>
          ))}
        </ul>
      )}
      {auth.is_admin && (
        <>
          <form className="form" onSubmit={onSubmit} aria-labelledby="revoke-any-heading">
            <h3 id="revoke-any-heading">Revoke a key</h3>
            <Field
              id="revoke-hex"
              label="Key to revoke"
              description="The publisher's public key: 64 hexadecimal digits. It need not be listed above."
              errors={hex.trim() !== "" && typed === null ? ["Enter 64 hexadecimal digits."] : []}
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
                Revoke this key
              </Button>
            </div>
          </form>
          <RevokeDialog open={open} form={form} onCancel={cancel} onRevoke={revoke} />
        </>
      )}
    </section>
  );
}
