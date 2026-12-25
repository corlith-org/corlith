/**
 * Words that mark a plugin form field as asking for a secret. Mirrors `SENSITIVE_WORDS` in
 * `crates/corlith-kernel/src/plugin_public/secrets.rs`, which takes such forms out on the server;
 * the renderer refuses them again so a plugin page can never phish for credentials.
 */
export const SENSITIVE_WORDS: readonly string[] = [
  "password",
  "passwd",
  "passphrase",
  "passcode",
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
  "csrf",
  "xsrf",
  "cookie",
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

/** The same of several words, one after another. */
const SENSITIVE_PHRASES: readonly (readonly string[])[] = [
  ["api", "key"],
  ["private", "key"],
  ["card", "number"],
  ["credit", "card"],
  ["security", "code"],
  ["mot", "de", "passe"],
];

/** A session is a secret at most `NEAR` words from one of these: `SESSION_BESIDE` in `secrets.rs`. */
const SESSION_BESIDE: readonly (readonly string[])[] = [
  ["cookie"],
  ["id"],
  ["key"],
  ["token"],
  ["code"],
  ["login"],
  ["log", "in"],
  ["signin"],
  ["sign", "in"],
];
const NEAR = 3;

// What Unicode has pages show nothing for: zero-width characters, soft hyphen, bidi marks and the like.
const INVISIBLE = /\p{Default_Ignorable_Code_Point}/gu;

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

/** Words a field that only offers choices may use: `CHOSEN_FREELY` in the kernel's `secrets.rs`. */
const CHOSEN_FREELY: readonly string[] = ["cookie", "session", "credit"];
/** Words a description under a visible label may use: `DESCRIBED_FREELY` there. */
const DESCRIBED_FREELY: readonly string[] = ["pass", "api"];
/** The same in the administration: `DESCRIBED_TO_ADMINISTRATORS`. */
const DESCRIBED_TO_ADMINISTRATORS: readonly string[] = ["cookie", "session", "token", "pass", "api"];

/** What is judged of a field. */
export interface Judged {
  kind: string;
  name: string;
  label: string;
  placeholder?: string;
  description?: string;
  layout?: { labelHidden: boolean };
}

/** Whether a field asks for a secret, by what it is and what is said of it: the server's `asks_for_secret`. */
export function asksForSecret(field: Judged, admin = false): boolean {
  if (field.kind === "password") {
    return true;
  }
  // Neither takes anything a visitor knows.
  if (field.kind === "hidden" || field.kind === "checkbox") {
    return false;
  }
  const free = ["select", "radio", "checkboxes"].includes(field.kind) ? CHOSEN_FREELY : [];
  const described = field.layout?.labelHidden === true ? free : [...free, ...(admin ? DESCRIBED_TO_ADMINISTRATORS : DESCRIBED_FREELY)];
  const asks = (text: string | undefined, allowed: readonly string[]): boolean => sensitiveWords(text ?? "").some((word) => !allowed.includes(word));
  return asks(field.name, free) || asks(field.label, free) || asks(field.placeholder, free) || asks(field.description, described);
}

/** Whether a field `name` or `label` asks for a secret. */
export function isSensitiveField(name: string, label: string): boolean {
  return sensitiveWords(name).length > 0 || sensitiveWords(label).length > 0;
}

function sensitiveWords(text: string): string[] {
  const words = normalizeLabel(text)
    .split(/[^\p{Alphabetic}\p{N}]+/u)
    .filter((word) => word !== "");
  const squeezed = words.join("");
  const is = (used: string | undefined, word: string): boolean => {
    const one = used?.replace(/[0-9]+$/, "");
    return used === word || one === word || one === `${word}s`;
  };
  // Where a phrase begins, each time it is there.
  const begins = (phrase: readonly string[]): number[] =>
    words.flatMap((_, at) => (phrase.every((word, next) => is(words[at + next], word)) ? [at] : []));
  const phrases = SENSITIVE_PHRASES.filter((phrase) => begins(phrase).length > 0);
  // As far as from the nearest word of what stands beside it.
  const session = begins(["session"]).some((at) =>
    SESSION_BESIDE.some((beside) => begins(beside).some((from) => from <= at + NEAR && at < from + beside.length + NEAR)),
  );
  return [
    ...SENSITIVE_WORDS.filter((word) => is(squeezed, word) || words.some((used) => is(used, word))),
    ...phrases.flatMap((phrase) => phrase.slice(0, 1)),
    ...(session ? ["session"] : []),
  ];
}
