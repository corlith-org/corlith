import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { plugin } from "../test/fixtures";
import { renderPage, spyVisits, userAuth, visit } from "../test/harness";
import type { PluginSetting } from "../types/contract";
import { Shown } from "../test/pluginShown";
import { settingValue } from "./PluginSettingsForm";

const setting = (overrides: Partial<PluginSetting>): PluginSetting => ({
  name: "greeting",
  title: "Greeting word",
  description: "",
  required: false,
  set: true,
  kind: "string",
  options: [],
  value: "Hello",
  ...overrides,
});

describe("PluginSettingsForm", () => {
  it("edits every declared setting by type and saves them together", async () => {
    const visits = spyVisits();
    const settings = [
      setting({ description: "Shown on the page." }),
      setting({ name: "limit", title: "Limit", kind: "integer", value: 3 }),
      setting({ name: "ratio", title: "Ratio", kind: "number", value: null, set: false }),
      setting({ name: "loud", title: "Loud", kind: "boolean", value: false }),
    ];
    renderPage(
      Shown,
      { plugins: [plugin({ settings })], allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false },
      { errors: { "settings.limit": "`limit` must be of type integer" } },
    );
    const form = within(screen.getByRole("form", { name: "Hello settings" }));
    const greeting = form.getByLabelText("Greeting word");
    expect(greeting).toHaveValue("Hello");
    expect(greeting).toHaveAccessibleDescription("Shown on the page.");
    expect(form.getByLabelText("Limit")).toHaveAccessibleDescription(/must be of type integer/);
    await userEvent.clear(greeting);
    await userEvent.type(greeting, "Howdy");
    await userEvent.clear(form.getByLabelText("Limit"));
    await userEvent.type(form.getByLabelText("Limit"), "7");
    await userEvent.click(form.getByLabelText("Loud"));
    await userEvent.click(form.getByRole("button", { name: "Save settings" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/plugins/hello/settings", method: "put" });
    expect(sent.data).toEqual({ settings: { greeting: "Howdy", limit: 7, ratio: null, loud: true } });
    act(() => {
      sent.options.onStart?.({} as never);
    });
    expect(form.getByRole("button", { name: "Save settings" })).toBeDisabled();
    act(() => {
      sent.options.onFinish?.({} as never);
    });
    expect(form.getByRole("button", { name: "Save settings" })).toBeEnabled();
  });

  it("is absent for a plugin without settings", () => {
    renderPage(Shown, { plugins: [plugin({ settings: [] })], allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    expect(screen.queryByRole("form", { name: "Hello settings" })).toBeNull();
  });

  it("turns field text into values of the declared type", () => {
    expect(settingValue(setting({}), "  ")).toBeNull();
    expect(settingValue(setting({ required: true }), "")).toBe("");
    expect(settingValue(setting({ kind: "integer" }), "12")).toBe(12);
    expect(settingValue(setting({ kind: "integer" }), "1.5")).toBe("1.5");
    expect(settingValue(setting({ kind: "number" }), "1.5")).toBe(1.5);
    expect(settingValue(setting({ kind: "number" }), "abc")).toBe("abc");
    expect(settingValue(setting({ kind: "boolean" }), true)).toBe(true);
    expect(settingValue(setting({}), "text")).toBe("text");
    expect(settingValue(setting({ kind: "list" }), " a \n\nb")).toEqual(["a", "b"]);
    expect(settingValue(setting({ kind: "secret" }), "")).toBeNull();
  });

  it("keeps a stored secret unless something else is typed, and offers a choice's options", async () => {
    const visits = spyVisits();
    const settings = [
      setting({ name: "api_key", title: "API key", kind: "secret", value: "[secret: kept as stored]" }),
      setting({ name: "mode", title: "Mode", kind: "choice", options: ["test", "live"], value: "test" }),
      setting({ name: "roles", title: "Roles", kind: "list", value: ["member"] }),
    ];
    renderPage(Shown, { plugins: [plugin({ settings })], allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    const form = within(screen.getByRole("form", { name: "Hello settings" }));
    expect(form.getByLabelText("API key")).toHaveAttribute("type", "password");
    await userEvent.selectOptions(form.getByLabelText("Mode"), "live");
    await userEvent.click(form.getByRole("button", { name: "Save settings" }));
    expect(visit(visits).data).toEqual({
      settings: { api_key: "[secret: kept as stored]", mode: "live", roles: ["member"] },
    });
  });
});

describe("PluginSettingsForm of a security-critical plugin", () => {
  const critical = () =>
    plugin({
      security_critical: true,
      removal: ["entity.content.access"],
      settings: [setting({ name: "loud", title: "Loud", kind: "boolean", value: false })],
    });
  const page = (plugins: ReturnType<typeof plugin>[]) => ({
    plugins,
    allow_unsigned: false,
    max_upload_bytes: 1024,
    publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
  });

  it("needs the password: saving is refused until it is typed, and it is sent with the settings", async () => {
    const visits = spyVisits();
    renderPage(Shown, page([critical()]), { errors: { password: "This is not your current password." } });
    const form = within(screen.getByRole("form", { name: "Hello settings" }));
    const save = form.getByRole("button", { name: "Save settings" });
    expect(save).toBeDisabled();
    expect(form.getByLabelText("Your current password")).toHaveAccessibleDescription(/not your current password/);
    await userEvent.type(form.getByLabelText("Your current password"), "pw-123456789");
    expect(save).toBeEnabled();
    await userEvent.click(save);
    expect(visit(visits).data).toEqual({ settings: { loud: false }, password: "pw-123456789" });
  });

  it("is not offered to someone who is not an administrator", () => {
    renderPage(Shown, page([critical()]), { auth: userAuth(["plugin.administer"]) });
    const form = within(screen.getByRole("form", { name: "Hello settings" }));
    expect(form.getByRole("button", { name: "Save settings" })).toBeDisabled();
    expect(form.queryByLabelText("Your current password")).toBeNull();
    expect(form.getByText(/Only administrators can change the settings/)).toBeInTheDocument();
  });

  it("asks for no password for an ordinary plugin", () => {
    renderPage(Shown, page([plugin({ settings: [setting({})] })]));
    expect(within(screen.getByRole("form", { name: "Hello settings" })).queryByLabelText("Your current password")).toBeNull();
  });
});
