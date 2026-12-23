import { router } from "@inertiajs/react";
import { useT } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import { pluginConnectionUrl } from "../lib/routes";
import type { PluginConnection, PluginInfo } from "../types/contract";
import { Button } from "./Button";
import { ConfirmAction } from "./Dialog";

/** The site's accounts at other services a package asks for: sign in there, or end it. */
export function PluginConnections({ plugin, connections }: { plugin: PluginInfo; connections: readonly PluginConnection[] }) {
  const t = useT();
  const { errors } = useShared();
  const states = {
    none: t("admin-parts-connection-none"),
    connected: t("admin-parts-connection-connected"),
    ended: t("admin-parts-connection-ended"),
  };
  return (
    <section className="plugin__settings" aria-label={t("admin-parts-connections-aria", { name: plugin.name })}>
      <h3>{t("admin-parts-connections")}</h3>
      {errors.connection !== undefined && <p role="alert">{errors.connection}</p>}
      {connections.map((connection) => {
        const url = pluginConnectionUrl(plugin.id, connection.name);
        return (
          <div key={connection.name}>
            <h4>{connection.title}</h4>
            <p>{states[connection.state]}</p>
            <p className="field__description">{t("admin-parts-connection-hosts", { hosts: connection.hosts.join(", ") })}</p>
            <p className="field__description">
              {t("admin-parts-connection-answers")} <code>{connection.answers_at}</code>
            </p>
            <Button
              aria-label={`${t("admin-parts-connection-connect")}: ${connection.title}`}
              onClick={() => {
                router.post(url, {}, { preserveScroll: true });
              }}
            >
              {t("admin-parts-connection-connect")}
            </Button>
            {connection.state !== "none" && (
              <ConfirmAction
                label={t("admin-parts-connection-end")}
                ariaLabel={`${t("admin-parts-connection-end")}: ${connection.title}`}
                title={t("admin-parts-connection-end")}
                message={t("admin-parts-connection-end-message")}
                onConfirm={() => {
                  router.delete(url, { preserveScroll: true });
                }}
              />
            )}
          </div>
        );
      })}
    </section>
  );
}
