import { Link, router } from "@inertiajs/react";
import { useState } from "react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { ConsentDialog, PluginStatusBadge, TrustBadge, TrustWarning } from "../../../components/plugins";
import { pluginAdminUrl, themeAdminUrl } from "../../../lib/routes";
import type { ActivatePluginPayload, ApprovePluginPayload, EnablePluginPayload, ThemeRow, ThemesIndexProps } from "../../../types/contract";
import { UploadForm, type UploadText } from "../Plugins/Index";
import { StagedUpdate, Versions } from "../Plugins/Show";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";

/** What the upload form says for a theme package (message ids). */
const THEME_UPLOAD: UploadText = {
  heading: messageId("admin-themes-install-heading"),
  label: messageId("admin-themes-package-label"),
  description: messageId("admin-themes-package-help"),
};

function ThemeCard({ row, canManage }: { row: ThemeRow; canManage: boolean }) {
  const t = useT();
  const theme = row.package;
  const [consenting, setConsenting] = useState(false);
  const [reviewingUpdate, setReviewingUpdate] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const callbacks = {
    preserveScroll: true,
    onStart: () => {
      setProblem(null);
    },
    onError: (errors: Record<string, string>) => {
      setProblem(errors.theme ?? errors.plugin ?? errors.version ?? errors.password ?? errors.capabilities ?? null);
    },
  };
  const enabled = theme.status === "enabled";
  const candidate = theme.candidate;
  const enable = (capabilities: string[], consentSha256: string, password: string, acknowledged: string[]) => {
    setConsenting(false);
    const payload: EnablePluginPayload = { capabilities, consent_sha256: consentSha256, password, acknowledge_removed: acknowledged };
    router.post(pluginAdminUrl(theme.id, "enable"), { ...payload }, callbacks);
  };
  const approve = (capabilities: string[], consentSha256: string, password: string, acknowledged: string[]) => {
    setReviewingUpdate(false);
    if (candidate === null) {
      return;
    }
    const payload: ApprovePluginPayload = {
      version: candidate.version,
      capabilities,
      consent_sha256: consentSha256,
      password,
      acknowledge_removed: acknowledged,
    };
    router.post(pluginAdminUrl(theme.id, "approve"), { ...payload }, callbacks);
  };
  const switchVersion = (action: "activate" | "rollback", version: string) => {
    const payload: ActivatePluginPayload | Record<string, never> = action === "activate" ? { version } : {};
    router.post(pluginAdminUrl(theme.id, action), { ...payload }, callbacks);
  };
  return (
    <article className="card plugin" aria-labelledby={`theme-${theme.id}`}>
      <header className="plugin__header">
        <h2 id={`theme-${theme.id}`}>
          {theme.name} <span className="plugin__version">{theme.version}</span>
        </h2>
        <div className="plugin__badges">
          <PluginStatusBadge status={theme.status} />
          <TrustBadge trust={theme.trust} />
          {row.used && <Badge tone="success">{t("admin-themes-used")}</Badge>}
          {row.previewing && <Badge tone="info">{t("admin-themes-previewing")}</Badge>}
        </div>
      </header>
      <p>{theme.description}</p>
      <p className="plugin__meta">
        <code>{theme.id}</code> {t("admin-themes-author", { author: theme.author })}
      </p>
      <p className="plugin__meta">
        {t("admin-themes-meta", { zones: row.zones.join(", "), item: row.arrangements.item })}
      </p>
      {problem !== null && (
        <Notice level="error" title={t("admin-plugins-failed")}>
          <p>{problem}</p>
        </Notice>
      )}
      {row.problems.length > 0 && (
        <Notice level="error" title={t("admin-themes-cannot-use")}>
          <ul>
            {row.problems.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        </Notice>
      )}
      {candidate !== null && canManage && (
        <StagedUpdate
          plugin={theme}
          candidate={candidate}
          onReview={() => {
            setReviewingUpdate(true);
          }}
          onDiscard={() => {
            router.post(pluginAdminUrl(theme.id, "reject"), {}, callbacks);
          }}
        />
      )}
      {!enabled && <TrustWarning trust={theme.trust} />}
      {canManage && <Versions plugin={theme} onSwitch={switchVersion} />}
      <div className="plugin__actions">
        {row.usable && !row.used && (
          <Button
            variant="primary"
            onClick={() => {
              router.put(themeAdminUrl("site"), { theme: theme.id }, callbacks);
            }}
          >
            {t("admin-themes-use")}
          </Button>
        )}
        {row.usable && !row.previewing && (
          <Button
            onClick={() => {
              router.post(themeAdminUrl(theme.id, "preview"), {}, callbacks);
            }}
          >
            {t("admin-themes-preview")}
          </Button>
        )}
        {row.usable && <Link href={themeAdminUrl(theme.id, "settings")}>{t("common-settings")}</Link>}
        {canManage && !enabled && (
          <Button
            variant={row.used ? "primary" : "secondary"}
            aria-haspopup="dialog"
            onClick={() => {
              setConsenting(true);
            }}
          >
            {t("admin-plugins-review-enable")}
          </Button>
        )}
        {canManage && enabled && (
          <Button
            onClick={() => {
              router.post(pluginAdminUrl(theme.id, "disable"), { confirm_restrictions: [] }, callbacks);
            }}
          >
            {t("admin-plugins-disable")}
          </Button>
        )}
        {canManage && (
          <ConfirmAction
            label={t("admin-plugins-uninstall")}
            ariaLabel={t("admin-plugins-uninstall-aria", { name: theme.name })}
            title={t("admin-plugins-uninstall-title", { name: theme.name })}
            message={t("admin-themes-uninstall-message")}
            onConfirm={() => {
              router.delete(pluginAdminUrl(theme.id), { ...callbacks, data: { confirm_restrictions: [] } });
            }}
          />
        )}
      </div>
      {canManage && (
        <ConsentDialog
          plugin={theme}
          open={consenting}
          title={t("admin-plugins-enable-title", { name: theme.name })}
          confirmLabel={t("admin-themes-enable-theme")}
          onEnable={enable}
          onCancel={() => {
            setConsenting(false);
          }}
        />
      )}
      {canManage && candidate !== null && (
        <ConsentDialog
          plugin={candidate}
          open={reviewingUpdate}
          reasons={candidate.reasons}
          title={t("admin-plugins-update-title", { name: theme.name, version: candidate.version })}
          confirmLabel={t("admin-plugins-approve-update")}
          onEnable={approve}
          onCancel={() => {
            setReviewingUpdate(false);
          }}
        />
      )}
    </article>
  );
}

export default function ThemesIndex({ themes, site_theme, previewing, can_manage_packages, allow_unsigned, max_upload_bytes }: ThemesIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-themes-title")} description={t("admin-themes-description")} />
      {previewing !== null && (
        <Notice level="info" title={t("admin-themes-previewing-title", { name: previewing })}>
          <Button
            onClick={() => {
              router.delete(themeAdminUrl("preview"));
            }}
          >
            {t("admin-themes-end-preview")}
          </Button>
        </Notice>
      )}
      {site_theme === null ? (
        <p>{t("admin-themes-built-in")}</p>
      ) : (
        <p>
          <Button
            onClick={() => {
              router.put(themeAdminUrl("site"), { theme: null });
            }}
          >
            {t("admin-themes-use-built-in")}
          </Button>
        </p>
      )}
      {allow_unsigned && (
        <Notice level="warning" title={t("admin-plugins-unsigned-title")}>
          {t("admin-themes-unsigned-body")}
        </Notice>
      )}
      {can_manage_packages ? <UploadForm maxBytes={max_upload_bytes} text={THEME_UPLOAD} /> : <p className="plugin__meta">{t("admin-themes-no-packages")}</p>}
      {themes.length === 0 ? (
        <p className="empty-state">{t("admin-themes-none")}</p>
      ) : (
        <div className="plugin-list">
          {themes.map((row) => (
            <ThemeCard key={row.package.id} row={row} canManage={can_manage_packages} />
          ))}
        </div>
      )}
    </>
  );
}
