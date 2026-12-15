import { useState } from "react";
import { Button } from "./Button";
import { Notice } from "./display";

/** Recovery codes, shown the one time they exist, with a way to copy them all. */
export function RecoveryCodes({ codes }: { codes: readonly string[] }) {
  const [copied, setCopied] = useState(false);
  return (
    <Notice level="success" title="Your recovery codes">
      <p>
        Keep these somewhere safe, such as a password manager. They are shown only this once. Each works once, in place of an
        authenticator code, if you lose your device.
      </p>
      <ul className="recovery-codes" aria-label="Recovery codes">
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
        {copied ? "Copied" : "Copy all"}
      </Button>
    </Notice>
  );
}
