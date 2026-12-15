import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { PluginSettingsForm } from "../../../components/PluginSettingsForm";
import {
  ConsentDialog,
  PluginStatusBadge,
  RecoverDialog,
  RemovalDialog,
  RemovedRestrictions,
  SecurityCriticalBadge,
  TrustBadge,
  TrustWarning,
} from "../../../components/plugins";
import { PublisherKeys } from "../../../components/PublisherKeys";
import { useAppForm } from "../../../hooks/useAppForm";
import { useShared } from "../../../hooks/useShared";
import { formatBytes, formatDateTimeUtc, tooLargeMessage } from "../../../lib/format";
import { pluginAdminUrl } from "../../../lib/routes";
import { resolvePluginHref } from "../../../lib/url";
import type {
  ActivatePluginPayload,
  ApprovePluginPayload,
  EnablePluginPayload,
  PluginCandidate,
  PluginInfo,
  PluginRequirement,
  PluginsIndexProps,
  RecoverPluginPayload,
  RemovePluginPayload,
} from "../../../types/contract";

/** What the upload form says (the themes page installs theme packages through it too). */
export interface UploadText {
  heading: string;
  label: string;
  description: (limit: string) => string;
}

const PLUGIN_UPLOAD: UploadText = {
  heading: "Install a plugin",
  label: "Plugin package",
  description: (limit) => `A .tar.gz package containing plugin.toml, plugin.wasm and its signature, at most ${limit}.`,
};

export function UploadForm({ maxBytes, text = PLUGIN_UPLOAD }: { maxBytes: number; text?: UploadText }) {
  const form = useAppForm<{ package: File | null }>({ package: null });
  const [inputKey, setInputKey] = useState(0);
  const tooLarge = tooLargeMessage(form.data.package, maxBytes);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (tooLarge !== null) {
      return;
    }
    form.submit("post", pluginAdminUrl(), {
      forceFormData: true,
      onSuccess: () => {
        form.set("package", null);
        setInputKey(inputKey + 1);
      },
    });
  };
  return (
    <form className="form card" onSubmit={onSubmit} aria-labelledby="upload-heading">
      <h2 id="upload-heading">{text.heading}</h2>
      <Field
        id="package"
        label={text.label}
        description={text.description(formatBytes(maxBytes))}
        errors={tooLarge === null ? form.error("package") : [tooLarge]}
        required
      >
        {(control) => (
          <input
            {...control}
            key={inputKey}
            type="file"
            className="input"
            accept=".tar.gz,.tgz,application/gzip"
            onChange={(event) => {
              form.set("package", event.target.files?.[0] ?? null);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.package === null || tooLarge !== null}>
          Upload
        </Button>
      </div>
    </form>
  );
}

function requirementState(requirement: PluginRequirement): string {
  if (requirement.satisfied) {
    return "met";
  }
  if (requirement.installed === null) {
    return "not installed";
  }
  return requirement.enabled ? `${requirement.installed} installed, out of range` : `${requirement.installed} installed, not enabled`;
}

/** What the page returned after a request shows `id` waiting for: the review of its own
 * version, of an update staged beside it, or nothing. */
export function waitingReview(props: Record<string, unknown>, id: string): "plugin" | "update" | null {
  const plugins: PluginInfo[] = Array.isArray(props.plugins) ? (props.plugins as PluginInfo[]) : [];
  const found = plugins.find((p) => p.id === id);
  if (found === undefined) {
    return null;
  }
  if (found.candidate) {
    return "update";
  }
  return found.status === "needs_review" ? "plugin" : null;
}

export function Versions({ plugin, onSwitch }: { plugin: PluginInfo; onSwitch: (action: "activate" | "rollback", version: string) => void }) {
  if (plugin.versions.length < 2) {
    return null;
  }
  return (
    <section aria-labelledby={`plugin-${plugin.id}-versions`}>
      <h3 id={`plugin-${plugin.id}-versions`}>Installed versions</h3>
      <ul className="plugin__versions">
        {plugin.versions.map((version) => (
          <li key={version.version}>
            <span className="plugin__version">{version.version}</span> {version.current && <Badge tone="success">Active</Badge>}{" "}
            {version.trust !== "trusted" && <TrustBadge trust={version.trust} />}{" "}
            {!version.current && version.removes.length === 0 && (
              <Button
                onClick={() => {
                  onSwitch(version.previous ? "rollback" : "activate", version.version);
                }}
                aria-label={version.previous ? `Roll back ${plugin.name} to ${version.version}` : `Activate ${plugin.name} ${version.version}`}
              >
                {version.previous ? "Roll back" : "Activate"}
              </Button>
            )}
            {!version.current && version.removes.length > 0 && (
              <>
                <strong className="text-danger">This change removes these restrictions: {version.removes.join(", ")}.</strong>{" "}
                <ConfirmAction
                  label={version.previous ? "Roll back" : "Activate"}
                  ariaLabel={version.previous ? `Roll back ${plugin.name} to ${version.version}` : `Activate ${plugin.name} ${version.version}`}
                  title={`${version.previous ? "Roll back" : "Activate"} ${plugin.name} ${version.version}?`}
                  message={`This change removes these restrictions: ${version.removes.join(", ")}. ${plugin.name} stops applying them.`}
                  onConfirm={() => {
                    onSwitch(version.previous ? "rollback" : "activate", version.version);
                  }}
                />
              </>
            )}
          </li>
        ))}
      </ul>
      <p className="field__description">
        A version that would get back capabilities you no longer grant, or that adds hooks, routes or permissions, needs your
        review again before it runs.
      </p>
    </section>
  );
}

/** A version staged for review beside the running one, with its review and discard actions. */
export function StagedUpdate({
  plugin,
  candidate,
  onReview,
  onDiscard,
}: {
  plugin: PluginInfo;
  candidate: PluginCandidate;
  onReview: () => void;
  onDiscard: () => void;
}) {
  return (
    <section className="plugin__candidate" aria-label={`${plugin.name} ${candidate.version} update`}>
      <Notice level="warning" title={`Update ${candidate.version} waits for review`}>
        <p>
          {plugin.name} {plugin.version} keeps running until you approve or discard this update.
        </p>
        <ul>
          {candidate.reasons.map((reason) => (
            <li key={reason}>{reason}</li>
          ))}
        </ul>
        {candidate.publisher_change !== null && <p>It is signed by a different key than the running version.</p>}
      </Notice>
      {candidate.soak_until !== null && (
        <Notice level="info" title="Waiting to soak">
          <p>
            Waiting to soak until <time dateTime={candidate.soak_until}>{formatDateTimeUtc(candidate.soak_until)}</time>: the
            site only activates a release on its own once it is old enough, and then only if nothing else needs your review.
            You can approve it earlier.
          </p>
        </Notice>
      )}
      {candidate.rolled_back !== null && (
        <Notice level="error" title="Rolled back automatically">
          <p>Rolled back automatically: {candidate.rolled_back}</p>
        </Notice>
      )}
      <RemovedRestrictions items={candidate.removed_restrictions} />
      <TrustWarning trust={candidate.trust} />
      <div className="plugin__actions">
        <Button variant="primary" aria-haspopup="dialog" onClick={onReview}>
          Review update
        </Button>
        <ConfirmAction
          label="Discard update"
          ariaLabel={`Discard the ${plugin.name} ${candidate.version} update`}
          title={`Discard ${plugin.name} ${candidate.version}?`}
          message={`The update is removed; ${plugin.name} ${plugin.version} keeps running.`}
          onConfirm={onDiscard}
        />
      </div>
    </section>
  );
}

const UNINSTALL_MESSAGE = "The plugin and the data it stored are removed. This cannot be undone.";

function PluginCard({ plugin }: { plugin: PluginInfo }) {
  const [consenting, setConsenting] = useState(false);
  const [reviewingUpdate, setReviewingUpdate] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // Disabling or uninstalling a security-critical plugin confirms each restriction it lifts.
  const [removing, setRemoving] = useState<"disable" | "uninstall" | null>(null);
  const { auth } = useShared();
  const [recovering, setRecovering] = useState(false);
  const [recoverErrors, setRecoverErrors] = useState<Record<string, string>>({});
  const [recoverBusy, setRecoverBusy] = useState(false);
  const enabled = plugin.status === "enabled";
  const itemised = plugin.removal.length > 0;
  // Removing a restriction takes full administrator authority (and the password).
  const locked = itemised && !auth.is_admin;
  const routes = plugin.routes.flatMap((route) => {
    const href = resolvePluginHref(plugin.id, route.path);
    return href === null ? [] : [{ href, label: route.label }];
  });
  const callbacks = {
    preserveScroll: true,
    onStart: () => {
      setProblem(null);
    },
    onError: (errors: Record<string, string>) => {
      setProblem(
        errors.plugin ??
          errors.version ??
          errors.capabilities ??
          errors.acknowledge_removed ??
          errors.password ??
          errors.confirm_restrictions ??
          errors.confirm_version ??
          null,
      );
    },
  };
  const remove = (action: "disable" | "uninstall", confirmed: string[], password = "") => {
    setRemoving(null);
    // A security-critical plugin's confirmation is bound to the version and digest shown.
    const payload: RemovePluginPayload =
      plugin.removal.length > 0
        ? {
            confirm_restrictions: confirmed,
            confirm_version: plugin.removal_version,
            confirm_consent_sha256: plugin.removal_consent_sha256,
            password,
          }
        : { confirm_restrictions: confirmed };
    if (action === "disable") {
      router.post(pluginAdminUrl(plugin.id, "disable"), { ...payload }, callbacks);
    } else {
      router.delete(pluginAdminUrl(plugin.id), { ...callbacks, data: { ...payload } });
    }
  };
  const enable = (capabilities: string[], consentSha256: string, password: string, acknowledgedRemoved: string[]) => {
    setConsenting(false);
    const payload: EnablePluginPayload = {
      capabilities,
      consent_sha256: consentSha256,
      password,
      acknowledge_removed: acknowledgedRemoved,
    };
    router.post(pluginAdminUrl(plugin.id, "enable"), { ...payload }, callbacks);
  };
  const candidate = plugin.candidate;
  const approve = (capabilities: string[], consentSha256: string, password: string, acknowledgedRemoved: string[]) => {
    setReviewingUpdate(false);
    if (candidate === null) {
      return;
    }
    const payload: ApprovePluginPayload = {
      version: candidate.version,
      capabilities,
      consent_sha256: consentSha256,
      password,
      acknowledge_removed: acknowledgedRemoved,
    };
    router.post(pluginAdminUrl(plugin.id, "approve"), { ...payload }, callbacks);
  };
  const recover = (payload: RecoverPluginPayload) => {
    setRecoverBusy(true);
    router.post(pluginAdminUrl(plugin.id, "recover"), { ...payload }, {
      preserveScroll: true,
      // A refused recovery (wrong password, a list that is not the one shown) keeps the dialog open.
      preserveState: true,
      onError: (errors: Record<string, string>) => {
        setRecoverErrors(errors);
      },
      onSuccess: () => {
        setRecovering(false);
        setRecoverErrors({});
      },
      onFinish: () => {
        setRecoverBusy(false);
      },
    });
  };
  const switchVersion = (action: "activate" | "rollback", version: string) => {
    const payload: ActivatePluginPayload | Record<string, never> = action === "activate" ? { version } : {};
    router.post(pluginAdminUrl(plugin.id, action), { ...payload }, {
      ...callbacks,
      // A version that needs review goes straight to its consent dialog.
      onSuccess: (page) => {
        const waiting = waitingReview(page.props, plugin.id);
        if (waiting === "plugin") {
          setConsenting(true);
        } else if (waiting === "update") {
          setReviewingUpdate(true);
        }
      },
    });
  };
  return (
    <article className="card plugin" aria-labelledby={`plugin-${plugin.id}`}>
      <header className="plugin__header">
        <h2 id={`plugin-${plugin.id}`}>
          {plugin.name} <span className="plugin__version">{plugin.version}</span>
        </h2>
        <div className="plugin__badges">
          <PluginStatusBadge status={plugin.status} />
          {plugin.security_critical && <SecurityCriticalBadge />}
          <TrustBadge trust={plugin.trust} />
        </div>
      </header>
      <p>{plugin.description}</p>
      <p className="plugin__meta">
        <code>{plugin.id}</code> · by {plugin.author} · interface {plugin.api_version}
      </p>
      {problem !== null && (
        <Notice level="error" title="That did not work">
          <p>{problem}</p>
          {plugin.dependents.length > 0 && (
            <p>
              Disable these enabled plugins first: <strong>{plugin.dependents.join(", ")}</strong>.
            </p>
          )}
        </Notice>
      )}
      {plugin.suspended && (
        <Notice level="warning" title="Suspended">
          This plugin failed repeatedly and was paused; it is retried after a cool-down. The site log has the reason.
        </Notice>
      )}
      {candidate !== null && (
        <StagedUpdate
          plugin={plugin}
          candidate={candidate}
          onReview={() => {
            setReviewingUpdate(true);
          }}
          onDiscard={() => {
            router.post(pluginAdminUrl(plugin.id, "reject"), {}, callbacks);
          }}
        />
      )}
      {plugin.status === "needs_review" && (
        <Notice level="warning" title="Review required">
          This plugin changed what it asks for since it was last enabled. It stays off until you review and grant its
          capabilities again.
        </Notice>
      )}
      {plugin.held !== null && (
        <Notice level="warning" title="Held — still denying">
          <p>{plugin.held}</p>
          <p>
            It is not running, but its restrictions keep denying in its place until an administrator enables, disables or
            uninstalls it.
          </p>
          {auth.is_admin && plugin.recoverable.length > 0 && (
            <div className="plugin__actions">
              <Button
                variant="primary"
                aria-haspopup="dialog"
                onClick={() => {
                  setRecoverErrors({});
                  setRecovering(true);
                }}
              >
                Recover an earlier version
              </Button>
            </div>
          )}
        </Notice>
      )}
      {enabled && !plugin.active && plugin.held === null && plugin.trust !== "modified" && (
        <Notice level="warning" title="Not running">
          This plugin is enabled but could not be started on this server. The site log has the reason.
        </Notice>
      )}
      {(!enabled || plugin.trust === "modified") && <TrustWarning trust={plugin.trust} />}
      {plugin.deprecations.length > 0 && (
        <Notice level="info" title="Deprecated">
          <ul>
            {plugin.deprecations.map((notice) => (
              <li key={notice}>{notice}</li>
            ))}
          </ul>
        </Notice>
      )}
      {plugin.capabilities.length > 0 && (
        <>
          <h3>Capabilities</h3>
          <ul className="plugin__capabilities">
            {plugin.capabilities.map((capability) => (
              <li key={capability.id}>
                <code>{capability.id}</code> {capability.description}{" "}
                {capability.granted ? <span className="text-success">(granted)</span> : <span>(not granted)</span>}
              </li>
            ))}
          </ul>
        </>
      )}
      {plugin.requires.length > 0 && (
        <>
          <h3>Requires</h3>
          <ul className="plugin__requires">
            {plugin.requires.map((requirement) => (
              <li key={requirement.id}>
                <code>{requirement.id}</code> {requirement.requirement}{" "}
                <span className={requirement.satisfied ? "text-success" : undefined}>({requirementState(requirement)})</span>
              </li>
            ))}
          </ul>
        </>
      )}
      {plugin.storage !== null && (
        <p className="plugin__meta">
          Stored data: {plugin.storage.keys} of {plugin.storage.max_keys} keys, {formatBytes(plugin.storage.bytes)} of{" "}
          {formatBytes(plugin.storage.max_bytes)}
        </p>
      )}
      {plugin.dependents.length > 0 && (
        <p className="plugin__meta">
          Required by enabled plugins: <strong>{plugin.dependents.join(", ")}</strong>
        </p>
      )}
      <Versions plugin={plugin} onSwitch={switchVersion} />
      {plugin.settings.length > 0 && <PluginSettingsForm plugin={plugin} />}
      {enabled && routes.length > 0 && (
        <nav aria-label={`${plugin.name} pages`}>
          <ul className="plugin__routes">
            {routes.map((route) => (
              <li key={route.href}>
                <Link href={route.href}>{route.label}</Link>
              </li>
            ))}
          </ul>
        </nav>
      )}
      {locked && (
        <p className="plugin__meta">
          Only administrators can disable, uninstall or change the settings of a plugin that restricts access.
        </p>
      )}
      <div className="plugin__actions">
        {enabled ? (
          <Button
            aria-haspopup={itemised ? "dialog" : undefined}
            disabled={locked}
            onClick={() => {
              if (itemised) {
                setRemoving("disable");
              } else {
                remove("disable", []);
              }
            }}
          >
            Disable
          </Button>
        ) : (
          <Button
            variant="primary"
            aria-haspopup="dialog"
            onClick={() => {
              setConsenting(true);
            }}
          >
            {plugin.status === "needs_review" ? "Review and enable" : "Enable"}
          </Button>
        )}
        {itemised ? (
          <Button
            variant="danger"
            aria-label={`Uninstall ${plugin.name}`}
            aria-haspopup="dialog"
            disabled={locked}
            onClick={() => {
              setRemoving("uninstall");
            }}
          >
            Uninstall
          </Button>
        ) : (
          <ConfirmAction
            label="Uninstall"
            ariaLabel={`Uninstall ${plugin.name}`}
            title={`Uninstall ${plugin.name}?`}
            message={UNINSTALL_MESSAGE}
            onConfirm={() => {
              remove("uninstall", []);
            }}
          />
        )}
      </div>
      {itemised && (
        <RemovalDialog
          open={removing !== null}
          title={removing === "uninstall" ? `Uninstall ${plugin.name}?` : `Disable ${plugin.name}?`}
          confirmLabel={removing === "uninstall" ? "Uninstall" : "Disable"}
          warning={
            removing === "uninstall"
              ? `${plugin.disable_warning ?? ""} ${UNINSTALL_MESSAGE}`.trim()
              : plugin.disable_warning
          }
          items={plugin.removal}
          idPrefix={`removal-${plugin.id}`}
          version={plugin.removal_version}
          consentSha256={plugin.removal_consent_sha256}
          onConfirm={(confirmed, password) => {
            if (removing !== null) {
              remove(removing, confirmed, password);
            }
          }}
          onCancel={() => {
            setRemoving(null);
          }}
        />
      )}
      {auth.is_admin && plugin.recoverable.length > 0 && (
        <RecoverDialog
          open={recovering}
          plugin={plugin}
          versions={plugin.recoverable}
          errors={recoverErrors}
          processing={recoverBusy}
          onRecover={recover}
          onCancel={() => {
            setRecovering(false);
          }}
        />
      )}
      <ConsentDialog
        plugin={plugin}
        open={consenting}
        onEnable={enable}
        onCancel={() => {
          setConsenting(false);
        }}
      />
      {candidate !== null && (
        <ConsentDialog
          plugin={candidate}
          open={reviewingUpdate}
          reasons={candidate.reasons}
          title={`Update ${plugin.name} to ${candidate.version}?`}
          confirmLabel="Approve update"
          onEnable={approve}
          onCancel={() => {
            setReviewingUpdate(false);
          }}
        />
      )}
    </article>
  );
}

export default function PluginsIndex({ plugins, allow_unsigned, max_upload_bytes, publisher_keys, ledger_authenticated, ledger_adoption_pending }: PluginsIndexProps) {
  return (
    <>
      <PageHeader
        title="Plugins"
        description="Sandboxed extensions. A plugin reaches site data only through the capabilities you grant, receives only the hooks its grant covers, and serves pages only under /plugins/<id>/ to holders of its permissions."
      />
      {ledger_adoption_pending && (
        <Notice level="warning" title="The publisher ledger key waits for your decision">
          The ledger has entries beyond the head last exported outside the database, so the new <code>plugins.ledger_key</code> was not
          adopted and the plugins that depend on the ledger are held. An operator reviews those entries and decides on each with{" "}
          <code>corlith plugin ledger-adopt</code>.
        </Notice>
      )}
      {!ledger_authenticated && (
        <Notice level="warning" title="The publisher ledger is not authenticated">
          Nothing outside the database vouches for the record of which publisher keys are trusted for which plugins, so whoever can
          write to the database can inject a pin or an exemption. Set <code>plugins.ledger_key</code> in the settings
          (<code>corlith plugin ledger-key generate</code> makes one). If it is set and this still shows, the ledger was tampered with:
          affected plugins are held until an administrator reviews them.
        </Notice>
      )}
      {allow_unsigned && (
        <Notice level="warning" title="Unsigned packages are allowed">
          This site accepts unsigned and untrusted plugin packages. Use this only for development.
        </Notice>
      )}
      <UploadForm maxBytes={max_upload_bytes} />
      {plugins.length === 0 ? (
        <p className="empty-state">No plugins are installed.</p>
      ) : (
        <div className="plugin-list">
          {plugins.map((plugin) => (
            <PluginCard key={plugin.id} plugin={plugin} />
          ))}
        </div>
      )}
      <PublisherKeys keys={publisher_keys} />
    </>
  );
}
