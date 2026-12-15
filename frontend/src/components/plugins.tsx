import { useId, useState } from "react";
import type { PluginConsentSubject, PluginStatus, PluginTrust, RecoverableVersion, RecoverPluginPayload } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice, type Tone } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";

const TRUST: Record<PluginTrust, { label: string; tone: Tone }> = {
  trusted: { label: "Signed by a trusted key", tone: "success" },
  untrusted_key: { label: "Signed by an unknown key", tone: "warning" },
  unsigned: { label: "Unsigned", tone: "danger" },
  modified: { label: "Locally modified", tone: "danger" },
};

export function TrustBadge({ trust }: { trust: PluginTrust }) {
  return <Badge tone={TRUST[trust].tone}>{TRUST[trust].label}</Badge>;
}

/** The warning shown wherever an unsigned or untrusted package could be enabled. */
export function TrustWarning({ trust }: { trust: PluginTrust }) {
  if (trust === "trusted") {
    return null;
  }
  if (trust === "modified") {
    return (
      <Notice level="error" title="Installed files were modified">
        This plugin's files changed on the server after they were installed and verified, so they no longer match what
        was signed. They will not run. Install a fresh copy of the package.
      </Notice>
    );
  }
  return (
    <Notice level="warning" title={trust === "unsigned" ? "This package is not signed" : "This package's signing key is not trusted"}>
      Nobody this site trusts vouches for its code. Enable it only if you know where it came from and have reviewed it.
    </Notice>
  );
}

const STATUS: Record<PluginStatus, { label: string; tone: Tone }> = {
  installed: { label: "Installed", tone: "neutral" },
  enabled: { label: "Enabled", tone: "success" },
  disabled: { label: "Disabled", tone: "neutral" },
  needs_review: { label: "Needs review", tone: "warning" },
};

export function PluginStatusBadge({ status }: { status: PluginStatus }) {
  return <Badge tone={STATUS[status].tone}>{STATUS[status].label}</Badge>;
}

export function SecurityCriticalBadge() {
  return <Badge tone="warning">Security-critical</Badge>;
}

/** What "security-critical" means, shown where such a plugin is reviewed. */
export function SecurityCriticalNotice() {
  return (
    <Notice level="warning" title="Security-critical plugin">
      It restricts who may access, list, save or delete site data. Once enabled, disabling or uninstalling it lifts those
      restrictions, so that asks you to confirm each one.
    </Notice>
  );
}

/** A set of ticked ids, as the confirmation dialogs keep it. */
function useTicks() {
  const [ticked, setTicked] = useState<ReadonlySet<string>>(new Set());
  const toggle = (id: string, on: boolean) => {
    const next = new Set(ticked);
    if (on) {
      next.add(id);
    } else {
      next.delete(id);
    }
    setTicked(next);
  };
  const reset = () => {
    setTicked(new Set());
  };
  return { ticked, toggle, reset };
}

export interface RemovalDialogProps {
  open: boolean;
  /** `Disable <name>?` or `Uninstall <name>?`. */
  title: string;
  confirmLabel: string;
  /** The server's sentence about what this lifts. */
  warning: string | null;
  /** Each restriction removed; every one must be ticked. */
  items: string[];
  /** Unique within the page (prefixes the checkbox ids). */
  idPrefix: string;
  /** The version and consent digest the confirmation is bound to (shown with the items). */
  version?: string;
  consentSha256?: string;
  /** The ticked restrictions and the administrator's current password. */
  onConfirm: (confirmed: string[], password: string) => void;
  onCancel: () => void;
}

/**
 * Confirms disabling or uninstalling a security-critical plugin: each restriction it lifts
 * is its own checkbox, and the action is enabled only once every one is ticked and the
 * administrator's password is given (removing a restriction takes what adding one takes).
 */
export function RemovalDialog({
  open,
  title,
  confirmLabel,
  warning,
  items,
  idPrefix,
  version,
  consentSha256,
  onConfirm,
  onCancel,
}: RemovalDialogProps) {
  const { ticked, toggle, reset: resetTicks } = useTicks();
  const [password, setPassword] = useState("");
  const passwordId = useId();
  const reset = () => {
    resetTicks();
    setPassword("");
  };
  const allTicked = items.every((item) => ticked.has(item));
  const close = () => {
    reset();
    onCancel();
  };
  return (
    <Dialog
      open={open}
      title={title}
      onClose={close}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            variant="danger"
            disabled={!allTicked || password === ""}
            onClick={() => {
              onConfirm(
                items.filter((item) => ticked.has(item)),
                password,
              );
              reset();
            }}
          >
            {confirmLabel}
          </Button>
        </>
      }
    >
      <Notice level="warning" title="This lifts security restrictions">
        {warning ?? "This plugin is security-critical: its restrictions stop applying."}
      </Notice>
      <fieldset className="consent">
        <legend>These restrictions stop applying:</legend>
        {version !== undefined && (
          <p className="field__description">
            This is version <strong>{version}</strong>
            {consentSha256 !== undefined && (
              <>
                {" "}
                (consent digest <code className="consent__digest">{consentSha256.slice(0, 16)}…</code>)
              </>
            )}
            : if the plugin changes before you confirm, the request is refused.
          </p>
        )}
        <p className="field__description">Tick each one to confirm. All are required.</p>
        <ul className="consent__list">
          {items.map((item, index) => {
            const id = `${idPrefix}-${String(index)}`;
            return (
              <li key={item} className="consent__item">
                <input
                  id={id}
                  type="checkbox"
                  checked={ticked.has(item)}
                  onChange={(event) => {
                    toggle(item, event.target.checked);
                  }}
                />
                <label htmlFor={id}>{item}</label>
              </li>
            );
          })}
        </ul>
      </fieldset>
      <Field
        id={passwordId}
        label="Your current password"
        description="Removing a restriction takes the same authority as adding one; confirm it is you."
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
    </Dialog>
  );
}

export interface ConsentDialogProps {
  /** The plugin's own version, or an update staged beside it. */
  plugin: PluginConsentSubject;
  open: boolean;
  onCancel: () => void;
  /**
   * Called with the ids of the granted capabilities (all of them; each ticked explicitly) and
   * the consent digest (package and signer) of what the dialog showed, and the
   * administrator's current password (granting capabilities is an authority change), and the
   * restrictions the change removes, each acknowledged (`plugin.removed_restrictions`).
   */
  onEnable: (capabilities: string[], consentSha256: string, password: string, acknowledgedRemoved: string[]) => void;
  /** Why it needs review (a staged update), shown first. */
  reasons?: string[];
  /** The dialog's title and confirm label; default "Enable <name>?" / "Enable plugin". */
  title?: string;
  confirmLabel?: string;
}

/**
 * The restrictions a change removes, shown before anything else on a consent or switch
 * dialog. Nothing is rendered when it removes none.
 */
export function RemovedRestrictions({ items }: { items: string[] }) {
  if (items.length === 0) {
    return null;
  }
  return (
    <Notice level="error" title="This change removes security restrictions">
      <p>
        <strong>This change removes these restrictions:</strong> {items.join(", ")}.
      </p>
      <p>The plugin that enforced them will no longer apply them once this goes ahead.</p>
    </Notice>
  );
}

/** What else the administrator consents to: hooks, routes, permissions, settings, SBOM. */
export function ReviewDetails({ plugin }: { plugin: PluginConsentSubject }) {
  const required = plugin.settings.filter((setting) => setting.required);
  return (
    <div className="consent__review">
      {plugin.hooks.length > 0 && (
        <section aria-label="Hooks">
          <h3>Hooks it receives</h3>
          <ul>
            {plugin.hooks.map((hook) => (
              <li key={hook.name}>
                <code>{hook.name}</code> {hook.description}
                {!hook.influences && hook.problem === null && " (read only)"}
                {hook.problem !== null && <span className="text-danger"> Refused: {hook.problem}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}
      {plugin.declared_routes.length > 0 && (
        <section aria-label="Pages">
          <h3>Pages it serves</h3>
          <ul>
            {plugin.declared_routes.map((route) => (
              <li key={`${route.method} ${route.path}`}>
                <code>
                  {route.method} {route.path}
                </code>{" "}
                for holders of <code>{route.permission}</code>
              </li>
            ))}
          </ul>
        </section>
      )}
      {plugin.permissions.length > 0 && (
        <section aria-label="Permissions">
          <h3>Permissions it declares</h3>
          <ul>
            {plugin.permissions.map((permission) => (
              <li key={permission.id}>
                <code>{permission.id}</code> {permission.title}
                {permission.restricted && " (restricted)"}
              </li>
            ))}
          </ul>
        </section>
      )}
      {required.length > 0 && (
        <section aria-label="Required settings">
          <h3>Required settings</h3>
          <ul>
            {required.map((setting) => (
              <li key={setting.name}>
                <code>{setting.name}</code> {setting.title} {setting.set ? "(set)" : "(not set: it will not start)"}
              </li>
            ))}
          </ul>
        </section>
      )}
      <p className="field__description">
        {plugin.sbom_components === null
          ? "The package carries no software bill of materials."
          : `Software bill of materials: ${plugin.sbom_components} components.`}{" "}
        Consent digest <code className="consent__digest">{plugin.consent_sha256.slice(0, 16)}…</code> (the package and
        its signer; manifest <code>{plugin.manifest_sha256.slice(0, 16)}…</code>)
      </p>
    </div>
  );
}

/** Lists each capability a plugin requests and enables it only once every one is ticked. */
export function ConsentDialog({
  plugin,
  open,
  onCancel,
  onEnable,
  reasons = [],
  title,
  confirmLabel = "Enable plugin",
}: ConsentDialogProps) {
  const { ticked, toggle, reset: resetTicks } = useTicks();
  const acknowledged = useTicks();
  const [password, setPassword] = useState("");
  const passwordId = useId();
  const reset = () => {
    resetTicks();
    acknowledged.reset();
    setPassword("");
  };
  const removed = plugin.removed_restrictions;
  const allTicked =
    plugin.capabilities.every((capability) => ticked.has(capability.id)) &&
    removed.every((item) => acknowledged.ticked.has(item));
  const close = () => {
    reset();
    onCancel();
  };
  return (
    <Dialog
      open={open}
      title={title ?? `Enable ${plugin.name}?`}
      onClose={close}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!allTicked || password === ""}
            onClick={() => {
              onEnable(
                plugin.capabilities.map((capability) => capability.id),
                plugin.consent_sha256,
                password,
                removed.filter((item) => acknowledged.ticked.has(item)),
              );
              reset();
            }}
          >
            {confirmLabel}
          </Button>
        </>
      }
    >
      <RemovedRestrictions items={removed} />
      {reasons.length > 0 && (
        <Notice level="info" title="Why this needs review">
          <ul>
            {reasons.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        </Notice>
      )}
      {plugin.security_critical && <SecurityCriticalNotice />}
      <TrustWarning trust={plugin.trust} />
      {plugin.publisher_change !== null && (
        <Notice level="warning" title="The publisher's signing key changed">
          <p>
            This version is signed by a different key than the version it replaced, so it inherited nothing. Make sure the
            new key really belongs to the same publisher.
          </p>
          <dl className="key-value">
            <div className="key-value__item">
              <dt>Previous key</dt>
              <dd>
                <code>{plugin.publisher_change.previous ?? "unsigned"}</code>
              </dd>
            </div>
            <div className="key-value__item">
              <dt>New key</dt>
              <dd>
                <code>{plugin.publisher_change.current ?? "unsigned"}</code>
              </dd>
            </div>
          </dl>
        </Notice>
      )}
      <ReviewDetails plugin={plugin} />
      {removed.length > 0 && (
        <fieldset className="consent">
          <legend>Restrictions this change removes:</legend>
          <p className="field__description">Tick each one to acknowledge it. All are required.</p>
          <ul className="consent__list">
            {removed.map((item, index) => {
              const id = `acknowledge-${plugin.id}-${plugin.version}-${String(index)}`;
              return (
                <li key={item} className="consent__item">
                  <input
                    id={id}
                    type="checkbox"
                    checked={acknowledged.ticked.has(item)}
                    onChange={(event) => {
                      acknowledged.toggle(item, event.target.checked);
                    }}
                  />
                  <label htmlFor={id}>
                    <code>{item}</code>
                  </label>
                </li>
              );
            })}
          </ul>
        </fieldset>
      )}
      {plugin.capabilities.length === 0 ? (
        <p>This plugin requests no capabilities: it can only respond to the hooks and routes it declares.</p>
      ) : (
        <fieldset className="consent">
          <legend>This plugin asks to:</legend>
          <p className="field__description">Tick each capability to grant it. All are required to enable the plugin.</p>
          <ul className="consent__list">
            {plugin.capabilities.map((capability) => {
              const id = `consent-${plugin.id}-${plugin.version}-${capability.id}`;
              return (
                <li key={capability.id} className="consent__item">
                  <input
                    id={id}
                    type="checkbox"
                    checked={ticked.has(capability.id)}
                    onChange={(event) => {
                      toggle(capability.id, event.target.checked);
                    }}
                  />
                  <label htmlFor={id}>
                    <code>{capability.id}</code>{" "}
                    {capability.sensitive && <Badge tone="warning">Sensitive</Badge>}{" "}
                    <span className="consent__description">{capability.description}</span>
                  </label>
                </li>
              );
            })}
          </ul>
        </fieldset>
      )}
      <Field
        id={passwordId}
        label="Your current password"
        description="Granting capabilities gives this plugin authority on the site; confirm it is you."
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
    </Dialog>
  );
}

export interface RecoverDialogProps {
  open: boolean;
  plugin: { id: string; name: string };
  /** The versions the server lists as recoverable. */
  versions: RecoverableVersion[];
  /** Validation errors of the last attempt (`plugin`, `version`, `reason`, `password`). */
  errors: { plugin?: string; version?: string; reason?: string; password?: string };
  processing: boolean;
  onRecover: (payload: RecoverPluginPayload) => void;
  onCancel: () => void;
}

/**
 * Recovery after a bad release whose publisher key was revoked: the administrator picks an
 * earlier installed version (named by its recorded contents digest), acknowledges each
 * restriction running it removes, says why and re-enters their password.
 */
export function RecoverDialog({ open, plugin, versions, errors, processing, onRecover, onCancel }: RecoverDialogProps) {
  const first = versions.find((version) => !version.current) ?? versions[0];
  const [chosen, setChosen] = useState<string | null>(null);
  const acknowledged = useTicks();
  const [reason, setReason] = useState("");
  const [password, setPassword] = useState("");
  const reasonId = useId();
  const passwordId = useId();
  const selected = versions.find((version) => version.version === (chosen ?? first?.version)) ?? null;
  const close = () => {
    setChosen(null);
    acknowledged.reset();
    setReason("");
    setPassword("");
    onCancel();
  };
  const allAcknowledged = selected !== null && selected.removes.every((item) => acknowledged.ticked.has(item));
  const problem = errors.plugin ?? errors.version ?? null;
  return (
    <Dialog
      open={open}
      title={`Recover ${plugin.name}`}
      onClose={close}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            variant="danger"
            disabled={processing || selected === null || !allAcknowledged || reason.trim() === "" || password === ""}
            onClick={() => {
              if (selected === null) {
                return;
              }
              onRecover({
                version: selected.version,
                contents_sha256: selected.contents_sha256,
                accept_removed: selected.removes.filter((item) => acknowledged.ticked.has(item)),
                reason,
                password,
              });
              setPassword("");
            }}
          >
            Recover this version
          </Button>
        </>
      }
    >
      <Notice level="warning" title="This runs a version signed by a revoked key">
        <p>
          Its key was revoked, so this site refuses it. Recovering it is your decision for exactly this version, named by the
          contents digest below; nothing else that key signed runs. The decision is recorded in the audit log.
        </p>
      </Notice>
      {problem !== null && (
        <Notice level="error" title="That did not work">
          <p>{problem}</p>
        </Notice>
      )}
      <fieldset className="consent">
        <legend>Choose the version to run again:</legend>
        <ul className="consent__list">
          {versions.map((version) => {
            const id = `recover-${plugin.id}-${version.version}`;
            return (
              <li key={version.version} className="consent__item">
                <input
                  id={id}
                  type="radio"
                  name={`recover-${plugin.id}`}
                  checked={selected?.version === version.version}
                  onChange={() => {
                    setChosen(version.version);
                    acknowledged.reset();
                  }}
                />
                <label htmlFor={id}>
                  <strong>{version.version}</strong>
                  {version.current && " (the version held now)"} · contents digest{" "}
                  <code className="consent__digest">{version.contents_sha256}</code>
                  <br />
                  Restrictions: {version.restrictions.length === 0 ? "none" : version.restrictions.join(", ")}
                </label>
              </li>
            );
          })}
        </ul>
      </fieldset>
      {selected !== null && <RemovedRestrictions items={selected.removes} />}
      {selected !== null && selected.removes.length > 0 && (
        <fieldset className="consent">
          <legend>Restrictions running {selected.version} removes:</legend>
          <p className="field__description">Tick each one to accept it. All are required.</p>
          <ul className="consent__list">
            {selected.removes.map((item, index) => {
              const id = `recover-accept-${plugin.id}-${String(index)}`;
              return (
                <li key={item} className="consent__item">
                  <input
                    id={id}
                    type="checkbox"
                    checked={acknowledged.ticked.has(item)}
                    onChange={(event) => {
                      acknowledged.toggle(item, event.target.checked);
                    }}
                  />
                  <label htmlFor={id}>
                    <code>{item}</code>
                  </label>
                </li>
              );
            })}
          </ul>
        </fieldset>
      )}
      <Field id={reasonId} label="Reason" description="Recorded in the audit log." errors={errors.reason ? [errors.reason] : []} required>
        {(control) => <TextInput {...control} value={reason} onValueChange={setReason} />}
      </Field>
      <Field
        id={passwordId}
        label="Your current password"
        description="Recovering a version changes what runs on the site; confirm it is you."
        errors={errors.password ? [errors.password] : []}
        required
      >
        {(control) => (
          <TextInput {...control} type="password" autoComplete="current-password" value={password} onValueChange={setPassword} />
        )}
      </Field>
    </Dialog>
  );
}
