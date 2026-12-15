import { Link, router } from "@inertiajs/react";
import { useState } from "react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { ConsentDialog, PluginStatusBadge, TrustBadge, TrustWarning } from "../../../components/plugins";
import { pluginAdminUrl, themeAdminUrl } from "../../../lib/routes";
import type { ActivatePluginPayload, ApprovePluginPayload, EnablePluginPayload, ThemeRow, ThemesIndexProps } from "../../../types/contract";
import { StagedUpdate, UploadForm, Versions } from "../Plugins/Index";

/** User-visible text of the page, in one place. */
export const THEMES_TEXT = {
  title: "Themes",
  description:
    "How the public pages look. A theme is a signed package of stylesheets, images and fonts that Corlith checks and serves itself: it cannot run code, reach data or style the administration or the sign-in form.",
  upload: {
    heading: "Install a theme",
    label: "Theme package",
    description: (limit: string) => `A .tar.gz package containing plugin.toml (kind = "theme"), its assets/ and its signature, at most ${limit}.`,
  },
  none: "No theme is installed. The site uses the built-in look.",
  builtIn: "The site uses the built-in look.",
  useBuiltIn: "Use the built-in look",
  used: "Used by the site",
  previewing: "Previewing",
  endPreview: "End preview",
  use: "Use on the site",
  preview: "Preview",
  settings: "Settings",
  enable: "Review and enable",
  enableTheme: "Enable theme",
  disable: "Disable",
  uninstall: "Uninstall",
  uninstallMessage: "The theme's package is removed. If the site uses it, the built-in look takes its place.",
  cannotUse: "This theme cannot be used",
  zones: "Zones",
  arrangement: "Item pages",
  failed: "That did not work",
  noPackages: "Installing, enabling and removing theme packages needs the plugin administration permission.",
};

function ThemeCard({ row, canManage }: { row: ThemeRow; canManage: boolean }) {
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
          {row.used && <Badge tone="success">{THEMES_TEXT.used}</Badge>}
          {row.previewing && <Badge tone="info">{THEMES_TEXT.previewing}</Badge>}
        </div>
      </header>
      <p>{theme.description}</p>
      <p className="plugin__meta">
        <code>{theme.id}</code> · by {theme.author}
      </p>
      <p className="plugin__meta">
        {THEMES_TEXT.zones}: {row.zones.join(", ")} · {THEMES_TEXT.arrangement}: {row.arrangements.item}
      </p>
      {problem !== null && (
        <Notice level="error" title={THEMES_TEXT.failed}>
          <p>{problem}</p>
        </Notice>
      )}
      {row.problems.length > 0 && (
        <Notice level="error" title={THEMES_TEXT.cannotUse}>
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
            {THEMES_TEXT.use}
          </Button>
        )}
        {row.usable && !row.previewing && (
          <Button
            onClick={() => {
              router.post(themeAdminUrl(theme.id, "preview"), {}, callbacks);
            }}
          >
            {THEMES_TEXT.preview}
          </Button>
        )}
        {row.usable && <Link href={themeAdminUrl(theme.id, "settings")}>{THEMES_TEXT.settings}</Link>}
        {canManage && !enabled && (
          <Button
            variant={row.used ? "primary" : "secondary"}
            aria-haspopup="dialog"
            onClick={() => {
              setConsenting(true);
            }}
          >
            {THEMES_TEXT.enable}
          </Button>
        )}
        {canManage && enabled && (
          <Button
            onClick={() => {
              router.post(pluginAdminUrl(theme.id, "disable"), { confirm_restrictions: [] }, callbacks);
            }}
          >
            {THEMES_TEXT.disable}
          </Button>
        )}
        {canManage && (
          <ConfirmAction
            label={THEMES_TEXT.uninstall}
            ariaLabel={`${THEMES_TEXT.uninstall} ${theme.name}`}
            title={`${THEMES_TEXT.uninstall} ${theme.name}?`}
            message={THEMES_TEXT.uninstallMessage}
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
          title={`Enable ${theme.name}?`}
          confirmLabel={THEMES_TEXT.enableTheme}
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
          title={`Update ${theme.name} to ${candidate.version}?`}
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

export default function ThemesIndex({ themes, site_theme, previewing, can_manage_packages, allow_unsigned, max_upload_bytes }: ThemesIndexProps) {
  return (
    <>
      <PageHeader title={THEMES_TEXT.title} description={THEMES_TEXT.description} />
      {previewing !== null && (
        <Notice level="info" title={`${THEMES_TEXT.previewing}: ${previewing}`}>
          <Button
            onClick={() => {
              router.delete(themeAdminUrl("preview"));
            }}
          >
            {THEMES_TEXT.endPreview}
          </Button>
        </Notice>
      )}
      {site_theme === null ? (
        <p>{THEMES_TEXT.builtIn}</p>
      ) : (
        <p>
          <Button
            onClick={() => {
              router.put(themeAdminUrl("site"), { theme: null });
            }}
          >
            {THEMES_TEXT.useBuiltIn}
          </Button>
        </p>
      )}
      {allow_unsigned && (
        <Notice level="warning" title="Unsigned packages are allowed">
          This site accepts unsigned and untrusted packages. Use this only for development.
        </Notice>
      )}
      {can_manage_packages ? <UploadForm maxBytes={max_upload_bytes} text={THEMES_TEXT.upload} /> : <p className="plugin__meta">{THEMES_TEXT.noPackages}</p>}
      {themes.length === 0 ? (
        <p className="empty-state">{THEMES_TEXT.none}</p>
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
