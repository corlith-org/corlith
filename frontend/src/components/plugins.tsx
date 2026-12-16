import { useId, useState } from "react";
import type { PluginConsentSubject, PluginStatus, PluginTrust, RecoverableVersion, RecoverPluginPayload } from "../types/contract";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Badge, Notice, type Tone } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";

const TRUST: Record<PluginTrust, { label: string; tone: Tone }> = {
  trusted: { label: messageId("admin-plugins-trust-trusted"), tone: "success" },
  untrusted_key: { label: messageId("admin-plugins-trust-untrusted-key"), tone: "warning" },
  unsigned: { label: messageId("admin-plugins-trust-unsigned"), tone: "danger" },
  modified: { label: messageId("admin-plugins-trust-modified"), tone: "danger" },
};

export function TrustBadge({ trust }: { trust: PluginTrust }) {
  const t = useT();
  return <Badge tone={TRUST[trust].tone}>{t(TRUST[trust].label)}</Badge>;
}

/** The warning shown wherever an unsigned or untrusted package could be enabled. */
export function TrustWarning({ trust }: { trust: PluginTrust }) {
  const t = useT();
  if (trust === "trusted") {
    return null;
  }
  if (trust === "modified") {
    return (
      <Notice level="error" title={t("admin-plugins-trust-modified-title")}>
        {t("admin-plugins-trust-modified-body")}
      </Notice>
    );
  }
  return (
    <Notice
      level="warning"
      title={trust === "unsigned" ? t("admin-plugins-trust-unsigned-title") : t("admin-plugins-trust-untrusted-title")}
    >
      {t("admin-plugins-trust-warning-body")}
    </Notice>
  );
}

const STATUS: Record<PluginStatus, { label: string; tone: Tone }> = {
  installed: { label: messageId("admin-plugins-status-installed"), tone: "neutral" },
  enabled: { label: messageId("admin-plugins-status-enabled"), tone: "success" },
  disabled: { label: messageId("admin-plugins-status-disabled"), tone: "neutral" },
  needs_review: { label: messageId("admin-plugins-status-needs-review"), tone: "warning" },
};

export function PluginStatusBadge({ status }: { status: PluginStatus }) {
  const t = useT();
  return <Badge tone={STATUS[status].tone}>{t(STATUS[status].label)}</Badge>;
}

export function SecurityCriticalBadge() {
  const t = useT();
  return <Badge tone="warning">{t("admin-plugins-security-critical")}</Badge>;
}

/** What "security-critical" means, shown where such a plugin is reviewed. */
export function SecurityCriticalNotice() {
  const t = useT();
  return (
    <Notice level="warning" title={t("admin-plugins-security-critical-title")}>
      {t("admin-plugins-security-critical-body")}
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
  const t = useT();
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
          <Button onClick={close}>{t("common-cancel")}</Button>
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
      <Notice level="warning" title={t("admin-plugins-lifts-title")}>
        {warning ?? t("admin-plugins-lifts-default")}
      </Notice>
      <fieldset className="consent">
        <legend>{t("admin-plugins-lifts-legend")}</legend>
        {version !== undefined && (
          <p className="field__description">
            {t("admin-plugins-removal-version")} <strong>{version}</strong>
            {consentSha256 !== undefined && (
              <>
                {" "}
                {t("admin-plugins-removal-digest")} <code className="consent__digest">{consentSha256.slice(0, 16)}…</code>)
              </>
            )}
            {t("admin-plugins-removal-bound")}
          </p>
        )}
        <p className="field__description">{t("admin-plugins-tick-confirm")}</p>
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
        label={t("admin-plugins-password-label")}
        description={t("admin-plugins-removal-password-help")}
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
  const t = useT();
  if (items.length === 0) {
    return null;
  }
  return (
    <Notice level="error" title={t("admin-plugins-removed-title")}>
      <p>
        <strong>{t("admin-plugins-removed-label")}</strong> {items.join(", ")}.
      </p>
      <p>{t("admin-plugins-removed-note")}</p>
    </Notice>
  );
}

/** What else the administrator consents to: hooks, routes, permissions, settings, SBOM. */
export function ReviewDetails({ plugin }: { plugin: PluginConsentSubject }) {
  const t = useT();
  const required = plugin.settings.filter((setting) => setting.required);
  return (
    <div className="consent__review">
      {plugin.hooks.length > 0 && (
        <section aria-label={t("admin-plugins-review-hooks")}>
          <h3>{t("admin-plugins-review-hooks-heading")}</h3>
          <ul>
            {plugin.hooks.map((hook) => (
              <li key={hook.name}>
                <code>{hook.name}</code> {hook.description}
                {!hook.influences && hook.problem === null && ` ${t("admin-plugins-review-read-only")}`}
                {hook.problem !== null && <span className="text-danger"> {t("admin-plugins-review-refused", { problem: hook.problem })}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}
      {plugin.declared_routes.length > 0 && (
        <section aria-label={t("admin-plugins-review-pages")}>
          <h3>{t("admin-plugins-review-pages-heading")}</h3>
          <ul>
            {plugin.declared_routes.map((route) => (
              <li key={`${route.method} ${route.path}`}>
                <code>
                  {route.method} {route.path}
                </code>{" "}
                {t("admin-plugins-review-holders")} <code>{route.permission}</code>
              </li>
            ))}
          </ul>
        </section>
      )}
      {plugin.permissions.length > 0 && (
        <section aria-label={t("admin-plugins-review-permissions")}>
          <h3>{t("admin-plugins-review-permissions-heading")}</h3>
          <ul>
            {plugin.permissions.map((permission) => (
              <li key={permission.id}>
                <code>{permission.id}</code> {permission.title}
                {permission.restricted && ` ${t("admin-plugins-review-restricted")}`}
              </li>
            ))}
          </ul>
        </section>
      )}
      {required.length > 0 && (
        <section aria-label={t("admin-plugins-review-settings")}>
          <h3>{t("admin-plugins-review-settings")}</h3>
          <ul>
            {required.map((setting) => (
              <li key={setting.name}>
                <code>{setting.name}</code> {setting.title} {setting.set ? t("admin-plugins-review-setting-set") : t("admin-plugins-review-setting-unset")}
              </li>
            ))}
          </ul>
        </section>
      )}
      <p className="field__description">
        {plugin.sbom_components === null
          ? t("admin-plugins-review-no-sbom")
          : t("admin-plugins-review-sbom", { count: plugin.sbom_components })}{" "}
        {t("admin-plugins-review-digest")} <code className="consent__digest">{plugin.consent_sha256.slice(0, 16)}…</code>{" "}
        {t("admin-plugins-review-digest-package")} <code>{plugin.manifest_sha256.slice(0, 16)}…</code>)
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
  confirmLabel,
}: ConsentDialogProps) {
  const t = useT();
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
      title={title ?? t("admin-plugins-enable-title", { name: plugin.name })}
      onClose={close}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={close}>{t("common-cancel")}</Button>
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
            {confirmLabel ?? t("admin-plugins-enable-plugin")}
          </Button>
        </>
      }
    >
      <RemovedRestrictions items={removed} />
      {reasons.length > 0 && (
        <Notice level="info" title={t("admin-plugins-why-review")}>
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
        <Notice level="warning" title={t("admin-plugins-key-changed-title")}>
          <p>{t("admin-plugins-key-changed-body")}</p>
          <dl className="key-value">
            <div className="key-value__item">
              <dt>{t("admin-plugins-key-previous")}</dt>
              <dd>
                <code>{plugin.publisher_change.previous ?? t("admin-plugins-key-unsigned")}</code>
              </dd>
            </div>
            <div className="key-value__item">
              <dt>{t("admin-plugins-key-new")}</dt>
              <dd>
                <code>{plugin.publisher_change.current ?? t("admin-plugins-key-unsigned")}</code>
              </dd>
            </div>
          </dl>
        </Notice>
      )}
      <ReviewDetails plugin={plugin} />
      {removed.length > 0 && (
        <fieldset className="consent">
          <legend>{t("admin-plugins-acknowledge-legend")}</legend>
          <p className="field__description">{t("admin-plugins-acknowledge-help")}</p>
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
        <p>{t("admin-plugins-no-capabilities")}</p>
      ) : (
        <fieldset className="consent">
          <legend>{t("admin-plugins-asks-legend")}</legend>
          <p className="field__description">{t("admin-plugins-asks-help")}</p>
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
                    {capability.sensitive && <Badge tone="warning">{t("admin-plugins-sensitive")}</Badge>}{" "}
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
        label={t("admin-plugins-password-label")}
        description={t("admin-plugins-consent-password-help")}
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
  const t = useT();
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
      title={t("admin-plugins-recover-title", { name: plugin.name })}
      onClose={close}
      className="dialog--wide"
      footer={
        <>
          <Button onClick={close}>{t("common-cancel")}</Button>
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
            {t("admin-plugins-recover-confirm")}
          </Button>
        </>
      }
    >
      <Notice level="warning" title={t("admin-plugins-recover-warning-title")}>
        <p>{t("admin-plugins-recover-warning-body")}</p>
      </Notice>
      {problem !== null && (
        <Notice level="error" title={t("admin-plugins-failed")}>
          <p>{problem}</p>
        </Notice>
      )}
      <fieldset className="consent">
        <legend>{t("admin-plugins-recover-choose")}</legend>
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
                  {version.current && ` ${t("admin-plugins-recover-current")}`} {t("admin-plugins-recover-digest")}{" "}
                  <code className="consent__digest">{version.contents_sha256}</code>
                  <br />
                  {version.restrictions.length === 0
                    ? t("admin-plugins-recover-restrictions-none")
                    : t("admin-plugins-recover-restrictions", { list: version.restrictions.join(", ") })}
                </label>
              </li>
            );
          })}
        </ul>
      </fieldset>
      {selected !== null && <RemovedRestrictions items={selected.removes} />}
      {selected !== null && selected.removes.length > 0 && (
        <fieldset className="consent">
          <legend>{t("admin-plugins-recover-accept-legend", { version: selected.version })}</legend>
          <p className="field__description">{t("admin-plugins-recover-accept-help")}</p>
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
      <Field
        id={reasonId}
        label={t("admin-plugins-reason-label")}
        description={t("admin-plugins-recover-reason-help")}
        errors={errors.reason ? [errors.reason] : []}
        required
      >
        {(control) => <TextInput {...control} value={reason} onValueChange={setReason} />}
      </Field>
      <Field
        id={passwordId}
        label={t("admin-plugins-password-label")}
        description={t("admin-plugins-recover-password-help")}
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
