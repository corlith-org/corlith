import { useT } from "../hooks/useMessages";
import type { LedgerKeyState } from "../types/browse";
import { Notice } from "./display";

const GENERATE = "corlith plugin ledger-key generate";
const GENERATE_FILE = "corlith plugin ledger-key generate --file";
const ADOPT = "corlith plugin ledger-adopt";
const KEY_FILE = ".ledger-key";
const SETTING = "CORLITH_PLUGINS__LEDGER_KEY=";

/** Why plugins are held or cannot be installed for want of the ledger's key, and what to do. */
export function LedgerKeyNotice({ state }: { state: LedgerKeyState | undefined }) {
  const t = useT();
  if (state === "missing") {
    return (
      <Notice level="error" title={t("browse-ledger-missing-title")}>
        <p>{t("browse-ledger-missing-1", { file: KEY_FILE })}</p>
        <p>{t("browse-ledger-missing-2")}</p>
        <pre className="code-block">{`${GENERATE_FILE}\n${ADOPT}`}</pre>
      </Notice>
    );
  }
  if (state === "unset") {
    return (
      <Notice level="warning" title={t("browse-ledger-unset-title")}>
        <p>{t("browse-ledger-unset-1")}</p>
        <pre className="code-block">{GENERATE}</pre>
        <p>{t("browse-ledger-unset-2")}</p>
        <pre className="code-block">{`${SETTING}${t("browse-ledger-unset-value")}`}</pre>
      </Notice>
    );
  }
  return null;
}
