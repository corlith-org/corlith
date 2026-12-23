import { loadDocumentView } from "../../../components/PluginDocument";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { plugin, pluginCandidate, pluginRow } from "../../../test/fixtures";
import { Shown } from "../../../test/pluginShown";
import { renderPage, spyVisits, userAuth, visit } from "../../../test/harness";
import type { PluginNeed, PluginRow } from "../../../types/contract";
import type { UiDocument } from "../../../types/ui-document";
import PluginPage from "./Page";
import PluginsIndex from "./Index";

const LIMIT = 8 * 1024 * 1024 - 16 * 1024;

describe("Admin/Plugins/Index", () => {
  it("states the size limit and refuses a larger file before sending it", async () => {
    const visits = spyVisits();
    renderPage(PluginsIndex, { plugins: [], allow_unsigned: false, max_upload_bytes: 1024, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    const input = screen.getByLabelText(/Plugin package/);
    expect(input).toHaveAccessibleDescription(/at most 1 KB\./);
    const big = new File([new Uint8Array(2048)], "big.tar.gz", { type: "application/gzip" });
    await userEvent.upload(input, big);
    expect(input).toHaveAccessibleDescription(/This file is 2 KB; the site accepts files up to 1 KB\./);
    const upload = screen.getByRole("button", { name: "Upload" });
    expect(upload).toBeDisabled();
    fireEvent.submit(upload.closest("form")!);
    expect(visits).not.toHaveBeenCalled();
  });

  it("uploads a package as multipart form data", async () => {
    const visits = spyVisits();
    renderPage(PluginsIndex, { plugins: [], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false }, { errors: { package: "Bad signature." } });
    expect(document.title).toBe("Plugins");
    expect(screen.getByText("No plugins are installed.")).toBeInTheDocument();
    expect(screen.getByText(/each may do only what you allow it/)).toBeInTheDocument();
    const upload = screen.getByRole("button", { name: "Upload" });
    expect(upload).toBeDisabled();
    const input = screen.getByLabelText(/Plugin package/);
    expect(input).toHaveAccessibleDescription(/Bad signature\./);
    const file = new File(["bytes"], "hello.tar.gz", { type: "application/gzip" });
    await userEvent.upload(input, file);
    expect(upload).toBeEnabled();
    // jsdom's constraint validation does not see files set by user-event; submit directly.
    fireEvent.submit(upload.closest("form")!);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/plugins", method: "post" });
    expect(sent.options.forceFormData).toBe(true);
    expect(sent.data).toEqual({ package: file });
    sent.options.onSuccess?.({} as never);
    fireEvent.change(screen.getByLabelText(/Plugin package/), { target: { files: [] } });
    expect(screen.getByRole("button", { name: "Upload" })).toBeDisabled();
  });

  it("warns when unsigned packages are allowed", () => {
    renderPage(PluginsIndex, { plugins: [], allow_unsigned: true, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    expect(screen.getByRole("alert")).toHaveTextContent("Unsigned packages are allowed");
  });

  it("enables a plugin only after per-capability consent", async () => {
    const visits = spyVisits();
    renderPage(Shown, { plugins: [plugin({ trust: "untrusted_key" })], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    const card = within(screen.getByRole("article", { name: /Hello/ }));
    expect(card.getByText("Signed by an unknown key")).toBeInTheDocument();
    expect(card.getByRole("alert")).toHaveTextContent("signing key is not trusted");
    expect(card.queryByRole("link", { name: "Hello page" })).not.toBeInTheDocument();
    await userEvent.click(card.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    await userEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(card.getByRole("button", { name: "Enable" }));
    await userEvent.click(dialog.getByRole("checkbox", { name: /plugin's own$/ }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/enable", method: "post", data: { capabilities: ["log", "kv"], password: "pw" } });
  });

  it("shows routes, granted capabilities and disables an enabled plugin", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [
        plugin({
          status: "enabled",
          active: true,
          capabilities: [{ id: "log", description: "Write logs.", sensitive: false, weight: "own", granted: true }],
          routes: [
            { path: "/plugins/hello/", label: "Hello page" },
            { path: "https://evil.example/", label: "Evil" },
          ],
        }),
      ],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    expect(screen.getByRole("link", { name: "Hello page" })).toHaveAttribute("href", "/plugins/hello/");
    expect(screen.queryByRole("link", { name: "Evil" })).not.toBeInTheDocument();
    expect(screen.getByText("(granted)")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Disable" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/disable", method: "post" });
  });

  it("flags plugins that need review and uninstalls after confirmation", async () => {
    const visits = spyVisits();
    renderPage(Shown, { plugins: [plugin({ status: "needs_review", capabilities: [], routes: [] })], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    expect(screen.getByText("Review required")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Review and enable" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Capabilities" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Uninstall Hello" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Uninstall Hello?" })).getByRole("button", { name: "Uninstall" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello", method: "delete" });
  });

  it("puts what is done first at the top, and folds the settings until the plugin runs", () => {
    const setting = (name: string, required = false, set = false) => ({ name, title: `Title ${name}`, description: "", required, set, kind: "string" as const, value: null, options: [] });
    const many = Array.from({ length: 12 }, (_, index) => setting(`s${String(index)}`));
    const page = (overrides: Parameters<typeof plugin>[0]) => ({ plugins: [plugin(overrides)], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    const { unmount } = renderPage(Shown, page({ settings: many }));
    const enable = screen.getByRole("button", { name: "Enable" });
    const card = within(screen.getByRole("article"));
    const fold = card.getByText("Settings (12): they can wait until it is enabled").closest("details")!;
    expect(fold.open).toBe(false);
    expect(enable.compareDocumentPosition(fold) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(enable.compareDocumentPosition(card.getByRole("heading", { name: "Capabilities" })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    unmount();

    // Without a required setting it would not start: then they are in sight.
    const needing = renderPage(Shown, page({ settings: [...many, setting("key", true)] }));
    expect(screen.queryByText(/they can wait/)).toBeNull();
    // What it cannot do without comes first, and the tail of a long list is folded.
    const labels = within(screen.getByRole("form", { name: "Hello settings" })).getAllByText(/^Title /);
    expect(labels[0]).toHaveTextContent("Title key");
    expect(screen.getByText("9 more settings").closest("details")).not.toHaveAttribute("open");
    needing.unmount();

    // A refused setting is never behind a fold.
    renderPage(Shown, page({ status: "enabled", settings: many }), { errors: { "settings.s11": "Not like this." } });
    expect(screen.getByText("8 more settings").closest("details")).toHaveAttribute("open");
  });

  it("lists capabilities that are not granted", () => {
    renderPage(Shown, { plugins: [plugin()], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    expect(screen.getAllByText("(not granted)")).toHaveLength(2);
  });
});

describe("Admin/Plugins/Index versions, dependencies and trust", () => {
  const versions = [
    { version: "0.1.0", current: false, previous: false, trust: "trusted" as const, granted: ["log"], removes: [] },
    { version: "0.2.0", current: false, previous: true, trust: "modified" as const, granted: ["log"], removes: [] },
    { version: "0.3.0", current: true, previous: false, trust: "trusted" as const, granted: ["log"], removes: [] },
  ];

  it("rolls back and activates installed versions; one that needs review opens the consent dialog", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [plugin({ status: "enabled", active: true, version: "0.3.0", versions })],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    const card = within(screen.getByRole("article", { name: /Hello/ }));
    const section = within(card.getByRole("region", { name: "Installed versions" }));
    expect(section.getAllByRole("listitem")).toHaveLength(3);
    expect(section.getByText("Active")).toBeInTheDocument();
    expect(section.getByText("Locally modified")).toBeInTheDocument();

    await userEvent.click(section.getByRole("button", { name: "Roll back Hello to 0.2.0" }));
    const rollback = visit(visits);
    expect(rollback).toMatchObject({ url: "/admin/plugins/hello/rollback", method: "post", data: {} });
    act(() => {
      rollback.options.onSuccess?.({ props: { plugins: [plugin({ status: "enabled" })] } } as never);
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await userEvent.click(section.getByRole("button", { name: "Activate Hello 0.1.0" }));
    const activate = visit(visits);
    expect(activate).toMatchObject({ url: "/admin/plugins/hello/activate", method: "post", data: { version: "0.1.0" } });
    act(() => {
      activate.options.onSuccess?.({ props: { plugins: [plugin({ status: "needs_review" })] } } as never);
    });
    expect(screen.getByRole("dialog", { name: "Enable Hello?" })).toBeInTheDocument();
  });

  it("explains a refused change in place and names the dependents", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [plugin({ status: "enabled", active: true, dependents: ["needy", "other"] })],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    const card = within(screen.getByRole("article", { name: /Hello/ }));
    expect(card.getByText(/Required by enabled plugins/)).toHaveTextContent("needy, other");
    await userEvent.click(card.getByRole("button", { name: "Disable" }));
    const sent = visit(visits);
    act(() => {
      sent.options.onError?.({ plugin: "cannot disable `hello`: `needy` depends on it" });
    });
    const alert = card.getByRole("alert");
    expect(alert).toHaveTextContent("cannot disable `hello`");
    expect(alert).toHaveTextContent("Disable these enabled plugins first: needy, other.");
    act(() => {
      sent.options.onStart?.({} as never);
    });
    expect(card.queryByRole("alert")).not.toBeInTheDocument();
    act(() => {
      sent.options.onError?.({});
    });
    expect(card.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows requirements, the interface version, deprecations and a version error", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [
        plugin({
          api_version: "0.1",
          deprecations: ["Interface 0.1 is deprecated; rebuild against 0.2."],
          requires: [
            { id: "base", requirement: "^1.2", installed: "1.4.0", enabled: true, satisfied: true },
            { id: "ghost", requirement: "*", installed: null, enabled: false, satisfied: false },
            { id: "off", requirement: "^1", installed: "1.0.0", enabled: false, satisfied: false },
            { id: "old", requirement: "^2", installed: "1.0.0", enabled: true, satisfied: false },
          ],
          versions: [
            { version: "0.9.0", current: false, previous: false, trust: "trusted", granted: [], removes: [] },
            { version: "1.0.0", current: true, previous: false, trust: "trusted", granted: [], removes: [] },
          ],
        }),
      ],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    const card = within(screen.getByRole("article", { name: /Hello/ }));
    expect(card.getByText(/interface 0\.1/)).toBeInTheDocument();
    expect(card.getByText("Interface 0.1 is deprecated; rebuild against 0.2.")).toBeInTheDocument();
    const requires = card.getByRole("heading", { name: "Requires" }).nextElementSibling!;
    expect(requires).toHaveTextContent("base ^1.2 (met)");
    expect(requires).toHaveTextContent("ghost * (not installed)");
    expect(requires).toHaveTextContent("off ^1 (1.0.0 installed, not enabled)");
    expect(requires).toHaveTextContent("old ^2 (1.0.0 installed, out of range)");
    await userEvent.click(card.getByRole("button", { name: "Activate Hello 0.9.0" }));
    act(() => {
      visit(visits).options.onError?.({ version: "version 0.9.0 is gone" });
    });
    expect(card.getByRole("alert")).toHaveTextContent("version 0.9.0 is gone");
    act(() => {
      visit(visits).options.onSuccess?.({ props: {} } as never);
    });
  });

  it("marks locally modified and stopped plugins, even when enabled", async () => {
    const visits = spyVisits();
    const { rerender } = renderPage(Shown, {
      plugins: [plugin({ status: "enabled", active: false, trust: "modified", integrity: "modified" })],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    expect(screen.getByText("Locally modified")).toHaveClass("badge--danger");
    expect(screen.getByRole("alert")).toHaveTextContent("Installed files were modified");
    expect(screen.queryByText("Not running")).not.toBeInTheDocument();
    rerender(
      <Shown plugins={[plugin({ status: "enabled", active: false })]} allow_unsigned={false} max_upload_bytes={LIMIT} publisher_keys={[]} ledger_authenticated ledger_adoption_pending={false} />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Not running");
    // A capability refusal from the consent dialog is shown too.
    rerender(<Shown plugins={[plugin()]} allow_unsigned={false} max_upload_bytes={LIMIT} publisher_keys={[]} ledger_authenticated ledger_adoption_pending={false} />);
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog"));
    await userEvent.click(dialog.getByRole("checkbox", { name: /plugin's own$/ }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    act(() => {
      visit(visits).options.onError?.({ capabilities: "grant every requested capability" });
    });
    expect(screen.getByRole("alert")).toHaveTextContent("grant every requested capability");
  });
});

describe("Admin/Plugins/Index consent review", () => {
  it("shows hooks, pages, permissions, required settings, SBOM, the publisher change, and sends the digest", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [
        plugin({
          capabilities: [{ id: "http:fetch:api.example", description: "Fetch from api.example.", sensitive: true, weight: "reach", granted: false }],
          hooks: [
            { name: "entity.content.before_save", description: "Sees and changes content.", influences: true, problem: null },
            { name: "entity.content.saved", description: "Sees saved content.", influences: false, problem: null },
            { name: "entity.before_save", description: "Every type.", influences: false, problem: "subscribe per type" },
          ],
          permissions: [{ id: "plugin.hello.admin", title: "Administer", description: "", restricted: true }],
          settings: [
            { name: "endpoint", title: "Endpoint", description: "", required: true, set: false, kind: "string", value: null, options: [] },
            { name: "colour", title: "Colour", description: "", required: false, set: true, kind: "string", value: "red", options: [] },
            { name: "region", title: "Region", description: "", required: true, set: true, kind: "string", value: "eu", options: [] },
          ],
          publisher_change: { previous: "aaaa:bbbb", current: null },
          sbom_components: 3,
          storage: null,
        }),
      ],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    expect(screen.queryByText(/Stored data/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    expect(dialog.getByText("Sensitive")).toBeInTheDocument();
    const hooks = within(dialog.getByRole("region", { name: "Hooks" }));
    expect(hooks.getByText(/Sees and changes content\./)).toBeInTheDocument();
    expect(hooks.getByText(/Sees saved content\. \(read only\)/)).toBeInTheDocument();
    expect(hooks.getByText(/Refused: subscribe per type/)).toBeInTheDocument();
    expect(dialog.getByRole("region", { name: "Pages" })).toHaveTextContent("GET /plugins/hello/ for holders of plugin.hello.view");
    expect(dialog.getByRole("region", { name: "Permissions" })).toHaveTextContent("plugin.hello.admin Administer (restricted)");
    const settings = dialog.getByRole("region", { name: "Required settings" });
    expect(settings).toHaveTextContent("endpoint Endpoint (not set: it will not start)");
    expect(settings).toHaveTextContent("region Region (set)");
    expect(settings).not.toHaveTextContent("Colour");
    expect(dialog.getByText(/Software bill of materials: 3 components\./)).toBeInTheDocument();
    const warning = dialog.getAllByRole("alert").find((alert) => alert.textContent.includes("signing key changed"));
    expect(warning).toHaveTextContent("aaaa:bbbb");
    expect(warning).toHaveTextContent("unsigned");
    await userEvent.click(dialog.getByRole("checkbox", { name: /http:fetch/ }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/hello/enable",
      data: { capabilities: ["http:fetch:api.example"], consent_sha256: "cd".repeat(32), password: "pw" },
    });
    expect(dialog.getByText(/Consent digest/)).toHaveTextContent("cdcdcdcdcdcdcdcd");
  });

  it("shows storage use, a suspended plugin and the SBOM's absence; describes what is enforced", () => {
    renderPage(Shown, {
      plugins: [plugin({ status: "enabled", active: true, suspended: true, hooks: [], declared_routes: [], permissions: [] })],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    expect(screen.getByText(/Stored data: 1 of 10000 keys/)).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Suspended");
    expect(screen.queryByRole("region", { name: "Hooks" })).not.toBeInTheDocument();
  });

  it("states when a package carries no SBOM", async () => {
    renderPage(Shown, { plugins: [plugin()], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    expect(screen.getByText(/carries no software bill of materials/)).toBeInTheDocument();
  });
});

describe("Admin/Plugins/Index as a list", () => {
  const list = (plugins: PluginRow[]) => ({ plugins, allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });

  it("shows one line each: open what runs, and lead to the details", () => {
    renderPage(PluginsIndex, list([
      pluginRow({ status: "enabled", home: { path: "/plugins/hello/", label: "Hello page" }, picture: "/plugin-assets/hello/1.0.0/emblem.png" }),
      pluginRow({ id: "other", name: "Other", home: { path: "https://evil.example/", label: "Evil" }, trust: "unsigned" }),
    ]));
    const hello = within(screen.getByRole("article", { name: "Hello" }));
    expect(hello.getByText("Says hello.")).toBeInTheDocument();
    expect(hello.getByText("Enabled")).toBeInTheDocument();
    expect(hello.getByRole("link", { name: "Open Hello" })).toHaveAttribute("href", "/plugins/hello/");
    expect(hello.getByRole("link", { name: "Details of Hello" })).toHaveAttribute("href", "/admin/plugins/hello");
    // Nothing is asked or changed from the list.
    expect(hello.queryByRole("button")).toBeNull();
    const other = within(screen.getByRole("article", { name: "Other" }));
    expect(other.getByText("Unsigned")).toBeInTheDocument();
    expect(other.queryByRole("link", { name: "Open Other" })).toBeNull();
    expect(screen.queryByLabelText("Find a plugin")).toBeNull();
    expect(screen.queryByRole("heading", { name: "Waiting for you" })).toBeNull();
  });

  it("leads to the question before enabling while nobody has said yes", () => {
    renderPage(PluginsIndex, list([
      pluginRow({ status: "installed" }),
      pluginRow({ id: "off", name: "Off", status: "disabled" }),
      pluginRow({ id: "new", name: "New", status: "installed", needs: [{ kind: "update", text: "2.0.0" }] }),
    ]));
    expect(screen.getByRole("link", { name: "Enable Hello" })).toHaveAttribute("href", "/admin/plugins/hello?review");
    expect(screen.queryByRole("link", { name: "Enable Off" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Enable New" })).toBeNull();
  });

  it("puts what waits for somebody on top, with the reason", () => {
    const needs = (kind: PluginNeed["kind"], text: string | null = null) => ({ kind, text });
    renderPage(PluginsIndex, { ...list([
      pluginRow({ id: "a", name: "A", needs: [needs("update", "2.0.0"), needs("setting", "API key")] }),
      pluginRow({ id: "b", name: "B", needs: [needs("held", "Its key was revoked."), needs("review")] }),
      pluginRow({ id: "c", name: "C", needs: [needs("suspended"), needs("not_running")] }),
      pluginRow({ id: "d", name: "D" }),
      pluginRow({ id: "e", name: "E" }),
    ]), modified: ["e"] });
    const waiting = within(screen.getByRole("region", { name: "Waiting for you" }));
    expect(waiting.getAllByRole("article")).toHaveLength(4);
    for (const reason of [
      "Update 2.0.0 waits for your review.",
      "It needs “API key” in its settings.",
      "Held: Its key was revoked.",
      "It changed what it asks for, and stays off until you review it.",
      "It failed repeatedly and is paused for a while.",
      "It is enabled but could not be started. The site log has the reason.",
      "Installed files were modified",
    ]) {
      expect(waiting.getByText(reason)).toBeInTheDocument();
    }
    expect(within(screen.getByRole("region", { name: "Installed" })).getAllByRole("article")).toHaveLength(1);
  });

  it("can be searched from ten plugins on", async () => {
    const rows = Array.from({ length: 10 }, (_, index) => pluginRow({ id: `p${String(index)}`, name: `Plugin ${String(index)}`, description: index === 3 ? "Shows events." : "Something." }));
    const nine = renderPage(PluginsIndex, list(rows.slice(1)));
    expect(screen.queryByLabelText("Find a plugin")).toBeNull();
    nine.unmount();
    renderPage(PluginsIndex, list(rows));
    const search = screen.getByLabelText("Find a plugin");
    expect(screen.getByRole("status")).toHaveTextContent("10 plugins");
    await userEvent.type(search, "EVENTS plugin");
    expect(screen.getAllByRole("article")).toHaveLength(1);
    expect(screen.getByRole("status")).toHaveTextContent("1 plugin");
    await userEvent.type(search, "x");
    expect(screen.queryByRole("article")).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent("No plugin fits");
  });
});

describe("Admin/Plugins/Page", () => {
  const document_: UiDocument = { version: 1, title: "Greetings", body: [{ type: "text", text: "Hello from the plugin" }] };

  it("renders the plugin document under its title", async () => {
    await loadDocumentView();
    renderPage(PluginPage, { plugin: { id: "hello", name: "Hello" }, document: document_ });
    expect(document.title).toBe("Greetings");
    expect(screen.getByRole("heading", { level: 1, name: "Greetings" })).toBeInTheDocument();
    expect(screen.getByText("Provided by the Hello plugin.")).toBeInTheDocument();
    expect(screen.getByText("Third-party content")).toBeInTheDocument();
    const content = screen.getByRole("region", { name: "Content from the Hello plugin" });
    expect(within(content).getByText("Hello from the plugin")).toBeInTheDocument();
  });

  it("falls back to the plugin name", () => {
    renderPage(PluginPage, { plugin: { id: "hello", name: "Hello" }, document: { ...document_, title: "" } });
    expect(screen.getByRole("heading", { level: 1, name: "Hello" })).toBeInTheDocument();
  });
});

describe("Admin/Plugins/Index staged updates", () => {
  const running = () =>
    plugin({
      status: "enabled",
      active: true,
      capabilities: plugin().capabilities.map((capability) => ({ ...capability, granted: true })),
      candidate: pluginCandidate(),
    });

  it("shows the update beside the running version and approves it with its own digest", async () => {
    const visits = spyVisits();
    renderPage(Shown, { plugins: [running()], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    const update = within(screen.getByRole("region", { name: "Hello 1.1.0 update" }));
    expect(update.getByText("Update 1.1.0 waits for review")).toBeInTheDocument();
    expect(update.getByText(/keeps running until you approve or discard this update/)).toBeInTheDocument();
    expect(update.getByText("capability `config:read` is not granted now")).toBeInTheDocument();
    // The running version stays enabled: its own disable action is still there.
    expect(screen.getByRole("button", { name: "Disable" })).toBeInTheDocument();
    await userEvent.click(update.getByRole("button", { name: "Review update" }));
    const dialog = within(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" }));
    expect(dialog.getByText("Why this needs review").closest(".notice")).toHaveTextContent(
      "capability `config:read` is not granted now",
    );
    const approve = dialog.getByRole("button", { name: "Approve update" });
    expect(approve).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: /plugin's own$/ }));
    expect(approve).toBeDisabled();
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(approve);
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/hello/approve",
      data: { version: "1.1.0", capabilities: ["log", "kv", "config:read"], consent_sha256: "01".repeat(32), password: "pw" },
    });
  });

  it("discards an update after confirmation, and warns about a new signing key", async () => {
    const visits = spyVisits();
    renderPage(Shown, {
      plugins: [
        plugin({
          status: "enabled",
          active: true,
          candidate: pluginCandidate({ trust: "untrusted_key", publisher_change: { previous: "aaaa", current: "bbbb" } }),
        }),
      ],
      allow_unsigned: true,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    const update = within(screen.getByRole("region", { name: "Hello 1.1.0 update" }));
    expect(update.getByText(/signed by a different key/)).toBeInTheDocument();
    expect(update.getByText(/signing key is not trusted/)).toBeInTheDocument();
    await userEvent.click(update.getByRole("button", { name: "Discard the Hello 1.1.0 update" }));
    const confirm = within(screen.getByRole("dialog", { name: "Discard Hello 1.1.0?" }));
    await userEvent.click(confirm.getByRole("button", { name: "Discard update" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/reject", method: "post" });
  });

  it("opens the update's consent dialog when switching versions stages one", async () => {
    const visits = spyVisits();
    const versions = [
      { version: "1.0.0", current: true, previous: false, trust: "trusted" as const, granted: ["log", "kv"], removes: [] },
      { version: "1.1.0", current: false, previous: true, trust: "trusted" as const, granted: ["log", "kv", "config:read"], removes: [] },
    ];
    const props = (candidate: boolean) => ({
      plugins: [plugin({ status: "enabled", active: true, versions, candidate: candidate ? pluginCandidate() : null })],
      allow_unsigned: false,
      max_upload_bytes: LIMIT,
      publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
    });
    const { rerender } = renderPage(Shown, props(false));
    await userEvent.click(screen.getByRole("button", { name: "Roll back Hello to 1.1.0" }));
    const sent = visit(visits);
    rerender(<Shown {...props(true)} />);
    act(() => {
      sent.options.onSuccess?.({ props: props(true) } as never);
    });
    expect(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "Enable Hello?" })).toBeNull();
  });

  it("closes the update's consent dialog without sending anything", async () => {
    const visits = spyVisits();
    renderPage(Shown, { plugins: [running()], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
    await userEvent.click(screen.getByRole("button", { name: "Review update" }));
    const dialog = within(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" }));
    await userEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Update Hello to 1.1.0?" })).toBeNull();
    expect(visits).not.toHaveBeenCalled();
  });
});

describe("Admin/Plugins/Index security-critical plugins", () => {
  const removal = ["content access checks it restricts", "content listings it filters"];
  const guard = (overrides: Partial<ReturnType<typeof plugin>> = {}) =>
    plugin({
      id: "guard",
      name: "Guard",
      status: "enabled",
      active: true,
      security_critical: true,
      removal,
      disable_warning: "Disabling Guard lifts the restrictions it enforces.",
      ...overrides,
    });
  const props = (plugins: ReturnType<typeof plugin>[]) => ({ plugins, allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });

  it("marks the card and flags the consent dialog of the plugin and of a staged update", async () => {
    const first = renderPage(Shown, props([guard({ status: "installed", active: false })]));
    const card = within(screen.getByRole("article", { name: /Guard/ }));
    expect(card.getByText("Security-critical")).toHaveClass("badge--warning");
    await userEvent.click(card.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Enable Guard?" }));
    expect(dialog.getAllByRole("alert").find((alert) => alert.textContent.includes("Security-critical plugin"))).toHaveTextContent(
      /restricts who may access, list, save or delete/,
    );
    first.unmount();

    renderPage(Shown, props([plugin({ status: "enabled", active: true, candidate: pluginCandidate({ security_critical: true }) })]));
    // An ordinary plugin carries no badge.
    expect(within(screen.getByRole("article", { name: /Hello/ })).queryByText("Security-critical")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Review update" }));
    const update = within(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" }));
    expect(update.getByText("Security-critical plugin")).toBeInTheDocument();
  });

  it("an ordinary plugin's consent dialog has no security-critical notice", async () => {
    renderPage(Shown, props([plugin()]));
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    expect(within(screen.getByRole("dialog", { name: "Enable Hello?" })).queryByText("Security-critical plugin")).toBeNull();
  });

  it("explains a held plugin, which keeps denying, instead of a generic not-running notice", () => {
    renderPage(Shown, props([guard({ active: false, held: "Its publisher key was revoked: compromised." })]));
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Held — still denying");
    expect(alert).toHaveTextContent("Its publisher key was revoked: compromised.");
    expect(alert).toHaveTextContent("until an administrator enables, disables or uninstalls it");
    expect(screen.queryByText("Not running")).toBeNull();
  });

  it("disables only after every restriction it lifts is ticked, and sends them", async () => {
    const visits = spyVisits();
    renderPage(Shown, props([guard()]));
    const card = within(screen.getByRole("article", { name: /Guard/ }));
    const disable = card.getByRole("button", { name: "Disable" });
    expect(disable).toHaveAttribute("aria-haspopup", "dialog");
    await userEvent.click(disable);
    expect(visits).not.toHaveBeenCalled();
    const dialog = within(screen.getByRole("dialog", { name: "Disable Guard?" }));
    expect(dialog.getByRole("alert")).toHaveTextContent("Disabling Guard lifts the restrictions it enforces.");
    const confirm = dialog.getByRole("button", { name: "Disable" });
    expect(confirm).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: removal[0] }));
    expect(confirm).toBeDisabled();
    // Unticking counts too.
    await userEvent.click(dialog.getByRole("checkbox", { name: removal[0] }));
    await userEvent.click(dialog.getByRole("checkbox", { name: removal[1] }));
    expect(confirm).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: removal[0] }));
    // Removing a restriction takes the password, as adding one does.
    expect(confirm).toBeDisabled();
    await userEvent.type(dialog.getByLabelText("Your current password"), "hunter2 is long");
    expect(confirm).toBeEnabled();
    await userEvent.click(confirm);
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/guard/disable",
      method: "post",
      data: { confirm_restrictions: removal, password: "hunter2 is long" },
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    // A refusal keyed `confirm_restrictions` is shown in place.
    act(() => {
      visit(visits).options.onError?.({ confirm_restrictions: "confirm each restriction: content access checks it restricts" });
    });
    expect(card.getByRole("alert")).toHaveTextContent("confirm each restriction");
  });

  it("uninstalls through the same itemised confirmation; cancelling sends nothing and clears the ticks", async () => {
    const visits = spyVisits();
    renderPage(Shown, props([guard({ status: "disabled", active: false, disable_warning: null })]));
    await userEvent.click(screen.getByRole("button", { name: "Uninstall Guard" }));
    let dialog = within(screen.getByRole("dialog", { name: "Uninstall Guard?" }));
    expect(dialog.getByRole("alert")).toHaveTextContent(/^This lifts security restrictionsThe plugin and the data it stored are removed/);
    for (const item of removal) {
      await userEvent.click(dialog.getByRole("checkbox", { name: item }));
    }
    await userEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Uninstall Guard" }));
    dialog = within(screen.getByRole("dialog", { name: "Uninstall Guard?" }));
    const confirm = dialog.getByRole("button", { name: "Uninstall" });
    expect(confirm).toBeDisabled();
    for (const item of removal) {
      await userEvent.click(dialog.getByRole("checkbox", { name: item }));
    }
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw-123456789");
    await userEvent.click(confirm);
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/guard",
      method: "delete",
      data: { confirm_restrictions: removal, password: "pw-123456789" },
    });
  });

  it("falls back to a generic warning when the server sends no sentence", async () => {
    renderPage(Shown, props([guard({ disable_warning: null })]));
    await userEvent.click(screen.getByRole("button", { name: "Disable" }));
    expect(within(screen.getByRole("dialog", { name: "Disable Guard?" })).getByRole("alert")).toHaveTextContent(
      "its restrictions stop applying",
    );
  });

  it("an ordinary plugin is disabled directly and uninstalled after one confirmation, confirming nothing", async () => {
    const visits = spyVisits();
    renderPage(Shown, props([plugin({ status: "enabled", active: true })]));
    const disable = screen.getByRole("button", { name: "Disable" });
    expect(disable).not.toHaveAttribute("aria-haspopup");
    await userEvent.click(disable);
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/disable", method: "post", data: { confirm_restrictions: [] } });
    await userEvent.click(screen.getByRole("button", { name: "Uninstall Hello" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Uninstall Hello?" })).getByRole("button", { name: "Uninstall" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello", method: "delete", data: { confirm_restrictions: [] } });
  });
});

describe("Admin/Plugins/Index publisher keys", () => {
  const trusted = { key: "a1".repeat(32), fingerprint: "1111:2222", scope: null, trusted: true, revoked: null };
  const scoped = { key: "b2".repeat(32), fingerprint: "3333:4444", scope: "guard", trusted: true, revoked: null };
  const revoked = { key: "c3".repeat(32), fingerprint: "5555:6666", scope: null, trusted: false, revoked: "leaked" };
  const props = { plugins: [], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [trusted, scoped, revoked], ledger_authenticated: true, ledger_adoption_pending: false };

  it("lists every key with its state, scope and revocation reason", () => {
    renderPage(PluginsIndex, props);
    const section = within(screen.getByRole("region", { name: "Publisher keys" }));
    const items = section.getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items[0]).toHaveTextContent("1111:2222");
    expect(items[0]).toHaveTextContent(trusted.key);
    expect(items[0]).toHaveTextContent("Trusted for any plugin.");
    expect(within(items[0]!).getByText("Trusted")).toHaveClass("badge--success");
    expect(items[1]).toHaveTextContent("Trusted for plugins: guard.");
    expect(within(items[2]!).getByText("Revoked")).toHaveClass("badge--danger");
    expect(items[2]).toHaveTextContent("Revoked: leaked");
    // A revoked key cannot be revoked again.
    expect(section.getByRole("button", { name: "Revoke key 1111:2222" })).toBeInTheDocument();
    expect(section.queryByRole("button", { name: "Revoke key 5555:6666" })).toBeNull();
  });

  it("marks a listed key that is not trusted, and says when there are none", () => {
    const { rerender } = renderPage(PluginsIndex, { ...props, publisher_keys: [{ ...trusted, trusted: false }] });
    expect(screen.getByText("Not trusted")).toBeInTheDocument();
    expect(screen.queryByText(/Trusted for/)).toBeNull();
    rerender(<PluginsIndex {...props} publisher_keys={[]} ledger_authenticated ledger_adoption_pending={false} />);
    expect(screen.getByText("No publisher keys are trusted or revoked.")).toBeInTheDocument();
  });

  it("revokes a listed key with a reason and the current password, explaining the consequences", async () => {
    const visits = spyVisits();
    renderPage(PluginsIndex, props);
    await userEvent.click(screen.getByRole("button", { name: "Revoke key 1111:2222" }));
    const dialog = within(screen.getByRole("dialog", { name: "Revoke this publisher key?" }));
    expect(dialog.getByRole("alert")).toHaveTextContent("This cannot be undone");
    expect(dialog.getByRole("alert")).toHaveTextContent("Every plugin it signed stops now.");
    expect(dialog.getByRole("alert")).toHaveTextContent("keep denying until you disable or uninstall them");
    expect(dialog.getByLabelText("Publisher key")).toHaveValue(trusted.key);
    const revoke = dialog.getByRole("button", { name: "Revoke permanently" });
    expect(revoke).toBeDisabled();
    await userEvent.type(dialog.getByLabelText("Reason"), "Leaked signing key");
    expect(revoke).toBeDisabled();
    await userEvent.type(dialog.getByLabelText("Your current password"), "secret");
    expect(dialog.getByLabelText("Your current password")).toHaveAttribute("type", "password");
    await userEvent.click(revoke);
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/plugins/keys/revoke",
      method: "post",
      data: { key: trusted.key, reason: "Leaked signing key", password: "secret" },
    });
    expect(sent.options.preserveState).toBe(true);
    // Refused: the password is cleared and the dialog stays open.
    act(() => {
      sent.options.onError?.({ password: "wrong" });
    });
    expect(dialog.getByLabelText("Your current password")).toHaveValue("");
    expect(screen.getByRole("dialog", { name: "Revoke this publisher key?" })).toBeInTheDocument();
    act(() => {
      sent.options.onSuccess?.({} as never);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("revokes any key typed as hex, and cancelling sends nothing", async () => {
    const visits = spyVisits();
    renderPage(PluginsIndex, props);
    const input = screen.getByLabelText("Key to revoke");
    const open = screen.getByRole("button", { name: "Revoke this key" });
    expect(open).toBeDisabled();
    await userEvent.type(input, "abc");
    expect(input).toHaveAccessibleDescription(/Enter 64 hexadecimal digits\./);
    expect(open).toBeDisabled();
    fireEvent.submit(open.closest("form")!);
    expect(screen.queryByRole("dialog")).toBeNull();
    const typed = "D4".repeat(32);
    fireEvent.change(input, { target: { value: ` ${typed} ` } });
    expect(input).not.toHaveAttribute("aria-invalid");
    await userEvent.click(open);
    let dialog = within(screen.getByRole("dialog", { name: "Revoke this publisher key?" }));
    expect(dialog.getByLabelText("Publisher key")).toHaveValue(typed.toLowerCase());
    await userEvent.type(dialog.getByLabelText("Reason"), "x");
    await userEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(open);
    dialog = within(screen.getByRole("dialog", { name: "Revoke this publisher key?" }));
    expect(dialog.getByLabelText("Reason")).toHaveValue("");
    await userEvent.type(dialog.getByLabelText("Reason"), "Unknown publisher");
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Revoke permanently" }));
    const sent = visit(visits);
    expect(sent.data).toEqual({ key: typed.toLowerCase(), reason: "Unknown publisher", password: "pw" });
    act(() => {
      sent.options.onSuccess?.({} as never);
    });
    expect(screen.getByLabelText("Key to revoke")).toHaveValue("");
  });

  it("shows the server's errors on the key, reason and password", async () => {
    renderPage(PluginsIndex, props, {
      errors: { key: "a publisher key is 64 hex digits", reason: "Say why the key is revoked.", password: "That password is not correct." },
    });
    await userEvent.click(screen.getByRole("button", { name: "Revoke key 1111:2222" }));
    const dialog = within(screen.getByRole("dialog", { name: "Revoke this publisher key?" }));
    expect(dialog.getByLabelText("Publisher key")).toHaveAccessibleDescription("a publisher key is 64 hex digits");
    expect(dialog.getByLabelText("Reason")).toHaveAccessibleDescription(/Say why the key is revoked\./);
    expect(dialog.getByLabelText("Your current password")).toHaveAccessibleDescription(/That password is not correct\./);
  });

  it("offers no revocation to someone who is not an administrator", () => {
    renderPage(PluginsIndex, props, { auth: userAuth(["plugin.administer"], ["site_builder"]) });
    const section = within(screen.getByRole("region", { name: "Publisher keys" }));
    expect(section.getAllByRole("listitem")).toHaveLength(3);
    expect(section.queryByRole("button", { name: /Revoke/ })).toBeNull();
    expect(screen.queryByLabelText("Key to revoke")).toBeNull();
    expect(screen.queryByRole("dialog", { hidden: true, name: "Revoke this publisher key?" })).toBeNull();
  });
});

describe("Admin/Plugins/Index removed restrictions, soak, rollback and recovery", () => {
  const props = (plugins: ReturnType<typeof plugin>[]) => ({ plugins, allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false });
  const running = (candidate: ReturnType<typeof pluginCandidate>) => plugin({ status: "enabled", active: true, candidate });

  it("lists the restrictions an update removes and sends them back acknowledged when approving", async () => {
    const visits = spyVisits();
    renderPage(Shown, props([running(pluginCandidate({ removed_restrictions: ["entity.content.access"] }))]));
    const update = within(screen.getByRole("region", { name: "Hello 1.1.0 update" }));
    expect(update.getByText("This change removes these restrictions:")).toBeInTheDocument();
    expect(update.getByText(/This change removes these restrictions:/).closest("p")).toHaveTextContent("entity.content.access.");
    await userEvent.click(update.getByRole("button", { name: "Review update" }));
    const dialog = within(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" }));
    expect(dialog.getAllByText(/This change removes these restrictions/).length).toBeGreaterThan(0);
    await userEvent.click(dialog.getByRole("checkbox", { name: /plugin's own$/ }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    const approve = dialog.getByRole("button", { name: "Approve update" });
    expect(approve).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: "entity.content.access" }));
    await userEvent.click(approve);
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/hello/approve",
      method: "post",
      data: { version: "1.1.0", acknowledge_removed: ["entity.content.access"], password: "pw" },
    });
  });

  it("sends the acknowledged removals when enabling a plugin that lost restrictions", async () => {
    const visits = spyVisits();
    renderPage(Shown, props([plugin({ capabilities: [], removed_restrictions: ["entity.content.list"] })]));
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("checkbox", { name: "entity.content.list" }));
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/hello/enable",
      data: { acknowledge_removed: ["entity.content.list"] },
    });
  });

  it("warns before activating or rolling back to a version that removes restrictions", async () => {
    const visits = spyVisits();
    const versions = [
      { version: "1.0.0", current: false, previous: true, trust: "trusted" as const, granted: [], removes: ["entity.content.access"] },
      { version: "1.1.0", current: true, previous: false, trust: "trusted" as const, granted: [], removes: [] },
    ];
    renderPage(Shown, props([plugin({ status: "enabled", active: true, version: "1.1.0", versions })]));
    expect(screen.getAllByText(/This change removes these restrictions: entity\.content\.access\./).length).toBeGreaterThan(0);
    await userEvent.click(screen.getByRole("button", { name: "Roll back Hello to 1.0.0" }));
    const confirm = within(screen.getByRole("dialog", { name: "Roll back Hello 1.0.0?" }));
    expect(visits).not.toHaveBeenCalled();
    expect(confirm.getByText(/removes these restrictions: entity\.content\.access/)).toBeInTheDocument();
    await userEvent.click(confirm.getByRole("button", { name: "Roll back" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/hello/rollback", method: "post" });
  });

  it("binds a security-critical removal to the version and digest shown", async () => {
    const visits = spyVisits();
    const removal = ["entity.content.access"];
    renderPage(
      Shown,
      props([
        plugin({
          id: "guard",
          name: "Guard",
          status: "enabled",
          active: true,
          security_critical: true,
          removal,
          removal_version: "2.0.0",
          removal_consent_sha256: "9f".repeat(32),
        }),
      ]),
    );
    await userEvent.click(screen.getByRole("button", { name: "Disable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Disable Guard?" }));
    expect(dialog.getByText(/This is version/)).toHaveTextContent("2.0.0");
    await userEvent.click(dialog.getByRole("checkbox", { name: removal[0] }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw-123456789");
    await userEvent.click(dialog.getByRole("button", { name: "Disable" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/guard/disable",
      data: { confirm_restrictions: removal, password: "pw-123456789", confirm_version: "2.0.0", confirm_consent_sha256: "9f".repeat(32) },
    });
  });

  it("shows when a staged release will have soaked, and that a version was rolled back automatically", () => {
    renderPage(
      Shown,
      props([
        running(
          pluginCandidate({
            soak_until: "2026-12-14T09:00:00Z",
            rolled_back: "version 1.1.0 failed its probation (3 traps); rolled back to 1.0.0",
          }),
        ),
      ]),
    );
    const update = within(screen.getByRole("region", { name: "Hello 1.1.0 update" }));
    expect(update.getByText(/Waiting to soak until/)).toHaveTextContent("Waiting to soak until Dec 14, 2026, 9:00 AM UTC");
    expect(update.getByText(/Rolled back automatically: version 1\.1\.0 failed its probation/)).toBeInTheDocument();
  });

  it("offers recovery of an earlier version of a held plugin to administrators only", async () => {
    const visits = spyVisits();
    const recoverable = [
      { version: "1.0.0", contents_sha256: "11".repeat(32), current: false, signer_revoked: true, restrictions: ["entity.content.access"], removes: [] },
    ];
    const held = plugin({ id: "guard", name: "Guard", status: "enabled", held: "Its signing key was revoked: leaked.", recoverable });
    renderPage(Shown, props([held]));
    await userEvent.click(screen.getByRole("button", { name: "Recover an earlier version" }));
    const dialog = within(screen.getByRole("dialog", { name: "Recover Guard" }));
    await userEvent.type(dialog.getByLabelText(/Reason/), "incident");
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Recover this version" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/plugins/guard/recover",
      method: "post",
      data: { version: "1.0.0", contents_sha256: "11".repeat(32), accept_removed: [], reason: "incident", password: "pw" },
    });
    // A refusal stays in the dialog; success closes it.
    act(() => {
      sent.options.onError?.({ plugin: "list them: entity.content.access" });
    });
    expect(screen.getAllByRole("alert").some((alert) => alert.textContent.includes("list them: entity.content.access"))).toBe(true);
    act(() => {
      sent.options.onSuccess?.({} as never);
      sent.options.onFinish?.({} as never);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not offer recovery to a user who is not an administrator, or when nothing is recoverable", () => {
    const recoverable = [
      { version: "1.0.0", contents_sha256: "11".repeat(32), current: false, signer_revoked: true, restrictions: [], removes: [] },
    ];
    const { rerender } = renderPage(
      Shown,
      props([plugin({ status: "enabled", held: "revoked", recoverable })]),
      { auth: userAuth(["plugin.administer"], ["site_builder"]) },
    );
    expect(screen.queryByRole("button", { name: "Recover an earlier version" })).toBeNull();
    rerender(<Shown {...props([plugin({ status: "enabled", held: "revoked" })])} />);
    expect(screen.queryByRole("button", { name: "Recover an earlier version" })).toBeNull();
  });
});

describe("Admin/Plugins/Index removal needs an administrator", () => {
  it("offers a limited plugin administrator no way to disable or uninstall a security-critical plugin", () => {
    renderPage(
      Shown,
      {
        plugins: [
          plugin({
            id: "guard",
            name: "Guard",
            status: "enabled",
            active: true,
            security_critical: true,
            removal: ["entity.content.access"],
          }),
        ],
        allow_unsigned: false,
        max_upload_bytes: 1024,
        publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false,
      },
      { auth: userAuth(["plugin.administer"]) },
    );
    expect(screen.getByRole("button", { name: "Disable" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Uninstall Guard" })).toBeDisabled();
    expect(screen.getByText(/Only administrators can disable, uninstall or change the settings/)).toBeInTheDocument();
  });
});

describe("Admin/Plugins/Index publisher ledger", () => {
  const base = { plugins: [], allow_unsigned: false, max_upload_bytes: LIMIT, publisher_keys: [] };

  it("says quietly, below the plugins, what a missing key means and what to do", () => {
    renderPage(PluginsIndex, { ...base, ledger_authenticated: false, ledger_adoption_pending: false });
    expect(screen.queryByRole("alert")).toBeNull();
    const note = screen.getByRole("region", { name: "Protect the record of trusted publishers" });
    expect(note).toHaveTextContent("corlith plugin ledger-key generate");
    expect(note).toHaveTextContent("plugins.ledger_key");
    expect(screen.getByRole("heading", { name: "Install a plugin from a file" }).compareDocumentPosition(note) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("is loud when the record was tampered with, with a key or without", () => {
    for (const ledger_authenticated of [true, false]) {
      const { unmount } = renderPage(PluginsIndex, { ...base, ledger_authenticated, ledger_adoption_pending: false, ledger_problem: "the publisher ledger was tampered with (entry 3)" });
      expect(screen.getByRole("alert")).toHaveTextContent("The record of trusted publishers cannot be trusted");
      expect(screen.getByRole("alert")).toHaveTextContent("tampered with (entry 3)");
      expect(screen.queryByRole("region", { name: "Protect the record of trusted publishers" })).toBeNull();
      unmount();
    }
  });

  it("says nothing when it is", () => {
    renderPage(PluginsIndex, { ...base, ledger_authenticated: true, ledger_adoption_pending: false });
    expect(screen.queryByText("Protect the record of trusted publishers")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("tells the operator that the key waits for their decision", () => {
    renderPage(PluginsIndex, { ...base, ledger_authenticated: false, ledger_adoption_pending: true });
    expect(screen.getByText("The publisher ledger key waits for your decision")).toBeInTheDocument();
    expect(screen.getByText("corlith plugin ledger-adopt")).toBeInTheDocument();
  });
});
