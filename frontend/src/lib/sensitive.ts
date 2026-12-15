/**
 * Words that mark a plugin form field as asking for a secret. Mirrors `SENSITIVE_WORDS` in
 * `crates/corlith-admin/src/plugins.rs`, which refuses such documents on the server; the
 * renderer refuses them again so a plugin page can never phish for credentials.
 */
export const SENSITIVE_WORDS: readonly string[] = [
  "password",
  "passwd",
  "passphrase",
  "pass",
  "pwd",
  "secret",
  "token",
  "otp",
  "totp",
  "mfa",
  "2fa",
  "pin",
  "cvv",
  "cvc",
  "ssn",
  "credential",
  "credentials",
  "apikey",
  "api_key",
  "private_key",
  "csrf",
  "xsrf",
  "session",
  "cookie",
  "card_number",
  "iban",
  // The same in other languages a label may use.
  "passwort",
  "kennwort",
  "contraseña",
  "senha",
  "wachtwoord",
  "parola",
  "hasło",
  "пароль",
  "密码",
  "パスワード",
  "motdepasse",
];

// Invisible formatting characters: zero-width spaces and joiners, soft hyphen, bidi marks.
const INVISIBLE = /\u034F|[\u00AD\u061C\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF]/gu;

/**
 * A label as the check sees it, and as the page shows it: invisible formatting removed,
 * compatibility forms normalized (NFKC) and case-folded — the server's `normalize_label`.
 */
export function normalizeLabel(text: string): string {
  return text.replace(INVISIBLE, "").normalize("NFKC").toLowerCase().toUpperCase().toLowerCase().normalize("NFKC");
}

/** A label to display: invisible formatting removed, so it reads as it was checked. */
export function visibleLabel(text: string): string {
  return text.replace(INVISIBLE, "").normalize("NFKC");
}

/** Whether a field `name` (its `_`-separated parts) or `label` (its words) asks for a secret. */
export function isSensitiveField(name: string, label: string): boolean {
  const lowerName = normalizeLabel(name);
  const lowerLabel = normalizeLabel(label);
  if (SENSITIVE_WORDS.includes(lowerLabel.split(/\s+/).join(""))) {
    return true;
  }
  const words = [
    ...lowerName.split("_"),
    lowerName,
    ...lowerLabel.split(/[^\p{L}\p{N}]+/u).filter((word) => word !== ""),
    lowerLabel.split(/\s+/).filter((word) => word !== "").join("_"),
  ];
  return words.some((word) => SENSITIVE_WORDS.includes(word));
}
