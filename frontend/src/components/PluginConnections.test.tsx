import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { plugin } from "../test/fixtures";
import { renderPage, spyVisits, visit } from "../test/harness";
import type { PluginConnection, PluginSetting } from "../types/contract";
import { Shown } from "../test/pluginShown";

const PROPS = { allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false };
const CONNECTION: PluginConnection = {
  name: "calendar",
  title: "Calendar",
  state: "none",
  hosts: ["api.example.com"],
  answers_at: "https://site.example/admin/plugin-connections/answer",
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("what an administrator gives a package on the plugins page", () => {
  it("signs in at a connection's provider, and names the redirect address", async () => {
    const visits = spyVisits();
    renderPage(Shown, { ...PROPS, plugins: [plugin()], connections: { hello: [CONNECTION] } });
    const part = within(screen.getByRole("region", { name: "Accounts at other services of Hello" }));
    expect(part.getByText("Nobody signed in there yet.")).toBeInTheDocument();
    expect(part.getByText(CONNECTION.answers_at)).toBeInTheDocument();
    expect(part.queryByRole("button", { name: "End the access: Calendar" })).toBeNull();
    await userEvent.click(part.getByRole("button", { name: "Sign in there: Calendar" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/connections/calendar", method: "post" });
  });

  it("offers to end an access the site has", () => {
    renderPage(Shown, { ...PROPS, plugins: [plugin()], connections: { hello: [{ ...CONNECTION, state: "connected" }] } });
    expect(screen.getByRole("button", { name: "End the access: Calendar" })).toBeInTheDocument();
  });

  it("saves the text format with the password", async () => {
    const visits = spyVisits();
    const formats = [{ name: "basic", label: "Basic", permitted: true }];
    renderPage(Shown, { ...PROPS, plugins: [plugin()], text_formats: formats, chosen_formats: { hello: null } });
    const form = within(screen.getByRole("form", { name: /Hello/ }));
    await userEvent.selectOptions(form.getByRole("combobox"), "basic");
    await userEvent.type(form.getByLabelText(/password/i), "secret");
    await userEvent.click(form.getByRole("button"));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/plugins/hello/text-format", method: "put" });
    expect(sent.data).toEqual({ format: "basic", password: "secret" });
  });

  it("finds an account by name and saves its id", async () => {
    const visits = spyVisits();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => Promise.resolve(new Response(JSON.stringify({ items: [{ id: "u-1", name: "Ann" }] }), { headers: { "Content-Type": "application/json" } }))),
    );
    const owner: PluginSetting = { name: "owner", title: "Owner", description: "", required: false, set: false, kind: "account", options: [], value: null };
    renderPage(Shown, { ...PROPS, plugins: [plugin({ settings: [owner] })] });
    const form = within(screen.getByRole("form", { name: "Hello settings" }));
    await userEvent.type(form.getByRole("searchbox"), "an");
    await waitFor(() => {
      expect(form.getByRole("button", { name: "Ann" })).toBeInTheDocument();
    });
    await userEvent.click(form.getByRole("button", { name: "Ann" }));
    await userEvent.click(form.getByRole("button", { name: "Save settings" }));
    expect(visit(visits).data).toEqual({ settings: { owner: "u-1" } });
  });
});
