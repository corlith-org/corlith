import { useT } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import { configTranslationUrl } from "../lib/routes";
import { ButtonLink } from "./Button";

/** Whether `permission` lets its holder translate configuration into some language. */
export function translatesConfiguration(permission: string): boolean {
  return /^language\.[a-z0-9_]+\.translate_configuration$/.test(permission);
}

/**
 * "Translate": a link from a configuration page to the translation of its document (labels, titles,
 * help texts) into the site's other languages, shown to those who may translate configuration into
 * one. This only hides the link; the translation page checks every request.
 */
export function TranslateLink({ document }: { document: string }) {
  const t = useT();
  const { auth } = useShared();
  if (!auth.is_admin && !auth.permissions.some(translatesConfiguration)) {
    return null;
  }
  return <ButtonLink href={configTranslationUrl(document)}>{t("admin-config-translation-translate")}</ButtonLink>;
}
