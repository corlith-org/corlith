import { describe, expect, it } from "vitest";
import { asksForSecret, isSensitiveField, normalizeLabel, visibleLabel } from "./sensitive";

describe("isSensitiveField", () => {
  it("flags names and labels asking for secrets", () => {
    for (const [name, label] of [
      ["password", "x"],
      ["new_password", "New"],
      ["api_key", "Key"],
      ["x", "One-time PIN"],
      ["x", "Card number"],
      ["x", "Enter your passphrase"],
      ["x", "Your card number"],
      ["x", "Your passwords"],
      ["x", "Both PINs"],
      ["x", "Your credit card"],
      ["x", "Session ID"],
      ["x", "The key of your session"],
      ["x", "Session code"],
      ["x", "Your login session"],
      ["x", "Sign-in session"],
      ["x", "Log-in of the session"],
      ["x", "Session of your log-in"],
      ["session_id", "x"],
      ["x", "Credit card number, please"],
      ["credit_card_number", "x"],
      ["x", "Security code"],
      ["x", "Passcode"],
      ["x", "CVV2"],
      ["password1", "x"],
      ["x", "pass\uFE0Fword"],
    ]) {
      expect(isSensitiveField(name!, label!), `${name} / ${label}`).toBe(true);
    }
  });

  it("reads disguised labels as they display (second review L1)", () => {
    for (const label of [
      "Passwort",
      "pa\u200Bssword",
      "pass\u00ADword",
      "\uFF30\uFF21\uFF33\uFF33\uFF37\uFF2F\uFF32\uFF24",
      "Mot de passe",
      "Contrase\u00F1a",
    ]) {
      expect(isSensitiveField("field", label), label).toBe(true);
    }
    expect(normalizeLabel("A\u2060B")).toBe("ab");
    expect(visibleLabel("Na\u200Bme")).toBe("Name");
  });

  it("leaves ordinary fields alone", () => {
    for (const [name, label] of [
      ["name", "Who should we greet?"],
      ["session", "Which session do you want to attend?"],
      ["session", "Sessions"],
      ["session", "Session you want to join, by its key"],
      ["email", "Email"],
      ["count", "How many?"],
      ["", ""],
    ]) {
      expect(isSensitiveField(name!, label!), `${name} / ${label}`).toBe(false);
    }
  });
});

describe("asksForSecret", () => {
  it("judges a field by what it is", () => {
    for (const [kind, label, asks] of [
      ["checkbox", "Import the cookie notice", false],
      ["select", "Cookie banner", false],
      ["radio", "End the session after", false],
      ["select", "First digit of your PIN", true],
      ["text", "Session cookie", true],
      ["password", "City", true],
      ["hidden", "Token", false],
    ] as const) {
      expect(asksForSecret({ kind, name: "x", label }), `${kind} / ${label}`).toBe(asks);
    }
  });

  it("reads what stands in the field and under it", () => {
    const field = { kind: "text", name: "x", label: "Answer" };
    expect(asksForSecret({ ...field, placeholder: "Your password" })).toBe(true);
    expect(asksForSecret({ ...field, description: "Enter your PIN." })).toBe(true);
    expect(asksForSecret({ ...field, description: "Your token", layout: { labelHidden: true } })).toBe(true);
    expect(asksForSecret({ ...field, description: "Of the cookie, or of the service." }, true)).toBe(false);
    expect(asksForSecret({ ...field, description: "Paste your session cookie" })).toBe(true);
    expect(asksForSecret({ ...field, description: "Such as X-Api-Key." })).toBe(false);
  });
});
