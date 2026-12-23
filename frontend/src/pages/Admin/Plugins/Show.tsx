import { Link, router, usePage } from "@inertiajs/react";
import { useState } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { PluginConnections } from "../../../components/PluginConnections";
import { PluginSettingsForm } from "../../../components/PluginSettingsForm";
import { PluginTextFormat } from "../../../components/PluginTextFormat";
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
import { useMessages, useT, type Translate } from "../../../hooks/useMessages";
import { useShared, useZone } from "../../../hooks/useShared";
import { formatBytes, formatDateTime, UTC } from "../../../lib/format";
import { pluginAdminUrl } from "../../../lib/routes";
import { resolvePluginHref } from "../../../lib/url";
import type {
  ActivatePluginPayload,
  ApprovePluginPayload,
  EnablePluginPayload,
  PluginCandidate,
  PluginInfo,
  PluginRequirement,
  PluginShowProps,
  RecoverPluginPayload,
  RemovePluginPayload,
} from "../../../types/contract";

function requirementState(requirement: PluginRequirement, t: Translate): string {
  if (requirement.satisfied) {
    return t("admin-plugins-requirement-met");
  }
  if (requirement.installed === null) {
    return t("admin-plugins-requirement-missing");
  }
  return requirement.enabled
    ? t("admin-plugins-requirement-out-of-range", { version: requirement.installed })
    : t("admin-plugins-requirement-not-enabled", { version: requirement.installed });
}

/** What the page returned after a request shows `id` waiting for: the review of its own
 * version, of an update staged beside it, or nothing. */
export function waitingReview(props: Record<string, unknown>, id: string): "plugin" | "update" | null {
  const listed = Array.isArray(props.plugins) ? (props.plugins as PluginInfo[]) : [];
  const found = [...listed, ...(props.plugin === undefined ? [] : [props.plugin as PluginInfo])].find((p) => p.id === id);
  if (found === undefined) {
    return null;
  }
  if (found.candidate) {
    return "update";
  }
  return found.status === "needs_review" ? "plugin" : null;
}

export function Versions({ plugin, onSwitch }: { plugin: PluginInfo; onSwitch: (action: "activate" | "rollback", version: string) => void }) {
  const t = useT();
  if (plugin.versions.length < 2) {
    return null;
  }
  return (
    <section aria-labelledby={`plugin-${plugin.id}-versions`}>
      <h3 id={`plugin-${plugin.id}-versions`}>{t("admin-plugins-versions")}</h3>
      <ul className="plugin__versions">
        {plugin.versions.map((version) => (
          <li key={version.version}>
            <span className="plugin__version">{version.version}</span> {version.current && <Badge tone="success">{t("admin-plugins-active")}</Badge>}{" "}
            {version.trust !== "trusted" && <TrustBadge trust={version.trust} />}{" "}
            {!version.current && version.removes.length === 0 && (
              <Button
                onClick={() => {
                  onSwitch(version.previous ? "rollback" : "activate", version.version);
                }}
                aria-label={t(version.previous ? "admin-plugins-rollback-aria" : "admin-plugins-activate-aria", {
                  name: plugin.name,
                  version: version.version,
                })}
              >
                {version.previous ? t("admin-plugins-rollback") : t("admin-plugins-activate")}
              </Button>
            )}
            {!version.current && version.removes.length > 0 && (
              <>
                <strong className="text-danger">{t("admin-plugins-removes-list", { items: version.removes.join(", ") })}</strong>{" "}
                <ConfirmAction
                  label={version.previous ? t("admin-plugins-rollback") : t("admin-plugins-activate")}
                  ariaLabel={t(version.previous ? "admin-plugins-rollback-aria" : "admin-plugins-activate-aria", {
                    name: plugin.name,
                    version: version.version,
                  })}
                  title={t(version.previous ? "admin-plugins-rollback-title" : "admin-plugins-activate-title", {
                    name: plugin.name,
                    version: version.version,
                  })}
                  message={t("admin-plugins-removes-confirm", { items: version.removes.join(", "), name: plugin.name })}
                  onConfirm={() => {
                    onSwitch(version.previous ? "rollback" : "activate", version.version);
                  }}
                />
              </>
            )}
          </li>
        ))}
      </ul>
      <p className="field__description">{t("admin-plugins-versions-help")}</p>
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
  const t = useT();
  const { lang } = useMessages();
  const zone = useZone();
  return (
    <section className="plugin__candidate" aria-label={t("admin-plugins-update-aria", { name: plugin.name, version: candidate.version })}>
      <Notice level="warning" title={t("admin-plugins-update-waits", { version: candidate.version })}>
        <p>{t("admin-plugins-update-keeps-running", { name: plugin.name, version: plugin.version })}</p>
        <ul>
          {candidate.reasons.map((reason) => (
            <li key={reason}>{reason}</li>
          ))}
        </ul>
        {candidate.publisher_change !== null && <p>{t("admin-plugins-update-other-key")}</p>}
      </Notice>
      {candidate.soak_until !== null && (
        <Notice level="info" title={t("admin-plugins-soak-title")}>
          <p>
            {t("admin-plugins-soak-1")} <time dateTime={candidate.soak_until}>{formatDateTime(candidate.soak_until, lang, zone ?? UTC)}</time>
            {t("admin-plugins-soak-2")}
          </p>
        </Notice>
      )}
      {candidate.rolled_back !== null && (
        <Notice level="error" title={t("admin-plugins-rolled-back-title")}>
          <p>{t("admin-plugins-rolled-back", { reason: candidate.rolled_back })}</p>
        </Notice>
      )}
      <RemovedRestrictions items={candidate.removed_restrictions} />
      <TrustWarning trust={candidate.trust} />
      <div className="plugin__actions">
        <Button variant="primary" aria-haspopup="dialog" onClick={onReview}>
          {t("admin-plugins-review-update")}
        </Button>
        <ConfirmAction
          label={t("admin-plugins-discard-update")}
          ariaLabel={t("admin-plugins-discard-aria", { name: plugin.name, version: candidate.version })}
          title={t("admin-plugins-discard-title", { name: plugin.name, version: candidate.version })}
          message={t("admin-plugins-discard-message", { name: plugin.name, version: plugin.version })}
          onConfirm={onDiscard}
        />
      </div>
    </section>
  );
}

/** Whether a link asks for the review (`?review`). Its dialog opens and nothing more: every
 * capability is still ticked by hand, and the password asked for. */
function asksReview(url: string): boolean {
  const at = url.indexOf("?");
  return at >= 0 && new URLSearchParams(url.slice(at)).has("review");
}

/** Everything about one plugin: what it may do, its settings, and what can be done with it. */
export default function PluginShow({ plugin, text_formats: formats = [], chosen_format: chosen, connections = [] }: PluginShowProps) {
  const t = useT();
  const asked = asksReview(usePage().url);
  const uninstallMessage = t("admin-plugins-uninstall-message");
  const [consenting, setConsenting] = useState(asked && plugin.candidate === null && plugin.status !== "enabled");
  const [reviewingUpdate, setReviewingUpdate] = useState(asked && plugin.candidate !== null);
  // It was enabled just now, on this page.
  const [started, setStarted] = useState(false);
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
  // Its own first page, the way on once it runs.
  const home = enabled && plugin.active ? (routes.find((route) => route.href === `/plugins/${plugin.id}/`) ?? routes[0]) : undefined;
  // Without these it will not start, so they are not folded away before it is enabled.
  const needsSettings = plugin.settings.some((setting) => setting.required && !setting.set);
  const capabilities = (
    <ul className="plugin__capabilities">
      {plugin.capabilities.map((capability) => (
        <li key={capability.id}>
          {capability.description} <code>{capability.id}</code>{" "}
          {capability.granted ? (
            <span className="text-success">{t("admin-plugins-granted")}</span>
          ) : (
            <span>{t("admin-plugins-not-granted")}</span>
          )}
        </li>
      ))}
    </ul>
  );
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
    router.post(pluginAdminUrl(plugin.id, "enable"), { ...payload }, {
      ...callbacks,
      onSuccess: () => {
        setStarted(true);
      },
    });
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
    <>
      <PageHeader title={plugin.name} description={plugin.description} actions={<ButtonLink href={pluginAdminUrl()}>{t("admin-plugins-all")}</ButtonLink>} />
      <article className="card plugin" aria-label={plugin.name}>
      <header className="plugin__header">
        <h2>{t("admin-plugins-version", { version: plugin.version })}</h2>
        <div className="plugin__badges">
          <PluginStatusBadge status={plugin.status} />
          {plugin.security_critical && <SecurityCriticalBadge />}
          <TrustBadge trust={plugin.trust} />
        </div>
      </header>
      <p className="plugin__meta">
        <code>{plugin.id}</code> {t("admin-plugins-meta", { author: plugin.author, version: plugin.api_version })}
      </p>
      {problem !== null && (
        <Notice level="error" title={t("admin-plugins-failed")}>
          <p>{problem}</p>
          {plugin.dependents.length > 0 && (
            <p>
              {t("admin-plugins-disable-first")} <strong>{plugin.dependents.join(", ")}</strong>.
            </p>
          )}
        </Notice>
      )}
      {plugin.suspended && (
        <Notice level="warning" title={t("admin-plugins-suspended-title")}>
          {t("admin-plugins-suspended-body")}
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
        <Notice level="warning" title={t("admin-plugins-review-required-title")}>
          {t("admin-plugins-review-required-body")}
        </Notice>
      )}
      {plugin.held !== null && (
        <Notice level="warning" title={t("admin-plugins-held-title")}>
          <p>{plugin.held}</p>
          <p>{t("admin-plugins-held-body")}</p>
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
                {t("admin-plugins-recover-open")}
              </Button>
            </div>
          )}
        </Notice>
      )}
      {enabled && !plugin.active && plugin.held === null && plugin.trust !== "modified" && (
        <Notice level="warning" title={t("admin-plugins-not-running-title")}>
          {t("admin-plugins-not-running-body")}
        </Notice>
      )}
      {(!enabled || plugin.trust === "modified") && <TrustWarning trust={plugin.trust} />}
      {plugin.deprecations.length > 0 && (
        <Notice level="info" title={t("admin-plugins-deprecated")}>
          <ul>
            {plugin.deprecations.map((notice) => (
              <li key={notice}>{notice}</li>
            ))}
          </ul>
        </Notice>
      )}
      {started && enabled && plugin.active && (
        <Notice level="success" title={t("admin-plugins-started-title", { name: plugin.name })}>
          {home !== undefined
            ? t("admin-plugins-started-page", { label: home.label })
            : t(plugin.settings.length > 0 ? "admin-plugins-started-settings" : "admin-plugins-started-nothing")}
        </Notice>
      )}
      {locked && (
        <p className="plugin__meta">{t("admin-plugins-locked")}</p>
      )}
      <div className="plugin__actions">
        {home !== undefined && (
          <ButtonLink variant="primary" href={home.href}>
            {t("admin-plugins-open", { label: home.label })}
          </ButtonLink>
        )}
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
            {t("admin-plugins-disable")}
          </Button>
        ) : (
          <Button
            variant="primary"
            aria-haspopup="dialog"
            onClick={() => {
              setConsenting(true);
            }}
          >
            {plugin.status === "needs_review" ? t("admin-plugins-review-enable") : t("admin-plugins-enable")}
          </Button>
        )}
        {itemised ? (
          <Button
            variant="danger"
            aria-label={t("admin-plugins-uninstall-aria", { name: plugin.name })}
            aria-haspopup="dialog"
            disabled={locked}
            onClick={() => {
              setRemoving("uninstall");
            }}
          >
            {t("admin-plugins-uninstall")}
          </Button>
        ) : (
          <ConfirmAction
            label={t("admin-plugins-uninstall")}
            ariaLabel={t("admin-plugins-uninstall-aria", { name: plugin.name })}
            title={t("admin-plugins-uninstall-title", { name: plugin.name })}
            message={uninstallMessage}
            onConfirm={() => {
              remove("uninstall", []);
            }}
          />
        )}
      </div>
      {enabled && routes.length > 0 && (
        <nav aria-label={t("admin-plugins-pages-aria", { name: plugin.name })}>
          <ul className="plugin__routes">
            {routes.map((route) => (
              <li key={route.href}>
                <Link href={route.href}>{route.label}</Link>
              </li>
            ))}
          </ul>
        </nav>
      )}
      {plugin.settings.length > 0 &&
        (enabled || needsSettings ? (
          <PluginSettingsForm plugin={plugin} />
        ) : (
          <details className="fold">
            <summary>{t("admin-plugins-settings-fold", { count: plugin.settings.length })}</summary>
            <PluginSettingsForm plugin={plugin} />
          </details>
        ))}
      {connections.length > 0 && <PluginConnections plugin={plugin} connections={connections} />}
      {chosen !== undefined && <PluginTextFormat plugin={plugin} chosen={chosen} formats={formats} />}
      {plugin.capabilities.length > 0 &&
        (enabled ? (
          <details className="fold">
            <summary>
              {t("admin-plugins-capabilities-fold", {
                count: plugin.capabilities.length,
                sensitive: plugin.capabilities.filter((capability) => capability.sensitive).length,
              })}
            </summary>
            {capabilities}
          </details>
        ) : (
          <>
            <h3>{t("admin-plugins-capabilities")}</h3>
            {capabilities}
          </>
        ))}
      {plugin.requires.length > 0 && (
        <>
          <h3>{t("admin-plugins-requires")}</h3>
          <ul className="plugin__requires">
            {plugin.requires.map((requirement) => (
              <li key={requirement.id}>
                <code>{requirement.id}</code> {requirement.requirement}{" "}
                <span className={requirement.satisfied ? "text-success" : undefined}>({requirementState(requirement, t)})</span>
              </li>
            ))}
          </ul>
        </>
      )}
      {plugin.storage !== null && (
        <p className="plugin__meta">
          {t("admin-plugins-storage", {
            keys: plugin.storage.keys,
            maxKeys: plugin.storage.max_keys,
            bytes: formatBytes(plugin.storage.bytes, t),
            maxBytes: formatBytes(plugin.storage.max_bytes, t),
          })}
        </p>
      )}
      {plugin.dependents.length > 0 && (
        <p className="plugin__meta">
          {t("admin-plugins-required-by")} <strong>{plugin.dependents.join(", ")}</strong>
        </p>
      )}
      <Versions plugin={plugin} onSwitch={switchVersion} />
      {itemised && (
        <RemovalDialog
          open={removing !== null}
          title={
            removing === "uninstall"
              ? t("admin-plugins-uninstall-title", { name: plugin.name })
              : t("admin-plugins-disable-title", { name: plugin.name })
          }
          confirmLabel={removing === "uninstall" ? t("admin-plugins-uninstall") : t("admin-plugins-disable")}
          warning={
            removing === "uninstall"
              ? `${plugin.disable_warning ?? ""} ${uninstallMessage}`.trim()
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
          title={t("admin-plugins-update-title", { name: plugin.name, version: candidate.version })}
          confirmLabel={t("admin-plugins-approve-update")}
          onEnable={approve}
          onCancel={() => {
            setReviewingUpdate(false);
          }}
        />
      )}
      </article>
    </>
  );
}
