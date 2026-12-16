import { useState } from "react";
import { useT } from "../hooks/useMessages";
import { Button } from "./Button";
import { Notice } from "./display";

/** Recovery codes, shown the one time they exist, with a way to copy them all. */
export function RecoveryCodes({ codes }: { codes: readonly string[] }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <Notice level="success" title={t("ui-recovery-title")}>
      <p>{t("ui-recovery-intro")}</p>
      <ul className="recovery-codes" aria-label={t("ui-recovery-list")}>
        {codes.map((code) => (
          <li key={code}>
            <code>{code}</code>
          </li>
        ))}
      </ul>
      <Button
        onClick={() => {
          void navigator.clipboard.writeText(codes.join("\n")).then(() => {
            setCopied(true);
          });
        }}
      >
        {copied ? t("ui-recovery-copied") : t("ui-recovery-copy")}
      </Button>
    </Notice>
  );
}
