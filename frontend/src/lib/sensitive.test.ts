import { describe, expect, it } from "vitest";
import { isSensitiveField, normalizeLabel, visibleLabel } from "./sensitive";

describe("isSensitiveField", () => {
  it("flags names and labels asking for secrets", () => {
    for (const [name, label] of [
      ["password", "x"],
      ["new_password", "New"],
      ["api_key", "Key"],
      ["x", "One-time PIN"],
      ["x", "Card number"],
      ["x", "Enter your passphrase"],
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
      ["email", "Email"],
      ["count", "How many?"],
      ["", ""],
    ]) {
      expect(isSensitiveField(name!, label!), `${name} / ${label}`).toBe(false);
    }
  });
});
