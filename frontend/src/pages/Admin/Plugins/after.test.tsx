import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { StepUpDialog } from "../../../components/StepUpDialog";
import { plugin, pluginCandidate } from "../../../test/fixtures";
import { renderWithPage, setPage, spyVisits, visit } from "../../../test/harness";
import type { PluginInfo } from "../../../types/contract";
import PluginsIndex from "./Index";
import PluginShow from "./Show";

const props = { plugins: [], allow_unsigned: false, max_upload_bytes: 8_000_000, publisher_keys: [], ledger_authenticated: true, ledger_adoption_pending: false };
/** The list without a plugin, or the page of `only`. */
const page = (only?: PluginInfo) => (
  <main id="main" tabIndex={-1}>
    {only === undefined ? <PluginsIndex {...props} /> : <PluginShow plugin={only} />}
    <StepUpDialog />
  </main>
);
const NEEDED = { step_up: "Confirm it is you to make this change." };

describe("An upload the account must confirm itself for", () => {
  /** The page after an upload was refused for want of a step-up. */
  async function refused() {
    const visits = spyVisits();
    const { rerender, unmount } = renderWithPage(page(), { errors: {} });
    const file = new File(["x"], "forms.tar.gz", { type: "application/gzip" });
    const input = screen.getByLabelText(/Plugin package/);
    fireEvent.change(input, { target: { files: [file] } });
    fireEvent.submit(input.closest("form")!);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/plugins", method: "post" });
    await act(async () => {
      setPage({ errors: NEEDED });
      sent.options.onError?.(NEEDED);
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    rerender(page());
    return { visits, rerender, unmount, file };
  }
  const confirm = async () => {
    const dialog = within(screen.getByRole("dialog", { name: "Confirm it is you" }));
    await userEvent.type(dialog.getByLabelText(/Your current password/), "secret");
    await userEvent.click(dialog.getByRole("button", { name: "Confirm" }));
  };

  it("goes on by itself with the same file, once the server accepted the confirmation", async () => {
    const { visits, file } = await refused();
    expect(screen.getByRole("dialog", { name: "Confirm it is you" })).toHaveAccessibleDescription(
      "Confirm it is you to make this change. Then what you began goes on by itself.",
    );
    const before = visits.mock.calls.length;
    await confirm();
    // Only the confirmation was sent: nothing goes on before the server's answer.
    expect(visits.mock.calls.length).toBe(before + 1);
    const confirmation = visit(visits);
    expect(confirmation).toMatchObject({ url: "/admin/account/step-up", data: { password: "secret" } });
    await act(async () => {
      confirmation.options.onSuccess?.({} as never);
      await Promise.resolve();
    });
    expect(visits.mock.calls.length).toBe(before + 2);
    const again = visit(visits);
    expect(again).toMatchObject({ url: "/admin/plugins", method: "post" });
    expect((again.data as { package: File }).package).toBe(file);
    // Once: another confirmation does not send it a third time.
    await act(async () => {
      confirmation.options.onSuccess?.({} as never);
      await Promise.resolve();
    });
    expect(visits.mock.calls.length).toBe(before + 2);
  });

  it("stays where it is while the confirmation is refused", async () => {
    const { visits, rerender } = await refused();
    await confirm();
    const before = visits.mock.calls.length;
    const errors = { ...NEEDED, step_up_password: "Wrong password." };
    await act(async () => {
      visit(visits).options.onError?.(errors);
      await Promise.resolve();
    });
    setPage({ errors });
    rerender(page());
    expect(screen.getByText("Wrong password.")).toBeInTheDocument();
    expect(visits.mock.calls.length).toBe(before);
  });

  it("is forgotten when the confirmation is cancelled or the page left", async () => {
    const { visits, unmount } = await refused();
    await userEvent.click(within(screen.getByRole("dialog", { name: "Confirm it is you" })).getByRole("button", { name: "Cancel" }));
    unmount();
    const left = await refused();
    left.unmount();
    visits.mockClear();
    // A later step-up for something else sends no file.
    renderWithPage(<StepUpDialog />, { errors: NEEDED });
    expect(screen.getByRole("dialog")).toHaveAccessibleDescription("Confirm it is you to make this change. Then make the change again.");
    await confirm();
    await act(async () => {
      visit(visits).options.onSuccess?.({} as never);
      await Promise.resolve();
    });
    expect(visits.mock.calls.length).toBe(1);
  });
});

describe("After enabling", () => {
  it("leads to the plugin's own page", async () => {
    const visits = spyVisits();
    const { rerender } = renderWithPage(page(plugin({ capabilities: [] })), { errors: {} });
    expect(screen.queryByRole("link", { name: "Open Hello page" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Enable" }));
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    await act(async () => {
      visit(visits).options.onSuccess?.({} as never);
      await Promise.resolve();
    });
    // Said only of a plugin that runs.
    expect(screen.queryByText("Hello is running")).toBeNull();
    rerender(page(plugin({ status: "enabled", active: true })));
    expect(screen.getByText("Hello is running")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open Hello page" })).toHaveAttribute("href", "/plugins/hello/");
    rerender(page(plugin({ status: "enabled", active: true, routes: [] })));
    expect(screen.getByText(/It has no page of its own and nothing to set/)).toBeInTheDocument();
    rerender(page(plugin({ status: "enabled", active: false })));
    expect(screen.queryByRole("link", { name: "Open Hello page" })).toBeNull();
  });
});

describe("The card of a plugin that runs", () => {
  it("has folded what it may do and the publisher keys, and says how much", () => {
    const capability = (id: string, sensitive: boolean) => ({ id, description: `May ${id}.`, sensitive, weight: sensitive ? ("data" as const) : ("own" as const), granted: true });
    const show = (...capabilities: ReturnType<typeof capability>[]) => renderWithPage(page(plugin({ status: "enabled", active: true, capabilities })), { errors: {} });
    const first = show(capability("log", false), capability("people", true));
    const fold = screen.getByText("May do 2 things, 1 of them sensitive").closest("details")!;
    expect(fold.open).toBe(false);
    // The sentence first, its name after it.
    expect(within(fold).getAllByRole("listitem")[1]).toHaveTextContent("May people. people (granted)");
    first.unmount();
    const second = show(capability("log", false), capability("kv", false));
    expect(screen.getByText("May do 2 things, none of them sensitive")).toBeInTheDocument();
    second.unmount();
    const third = show(capability("log", false));
    expect(screen.getByText("May do 1 thing")).toBeInTheDocument();
    third.unmount();
    show(capability("people", true));
    expect(screen.getByText("May do 1 thing, which is sensitive")).toBeInTheDocument();
  });
});

describe("A link that asks for a review", () => {
  const at = (query: string, only: PluginInfo) => renderWithPage(page(only), { errors: {} }, { url: `/admin/plugins/hello${query}` });

  it("opens the question, or that of the update, and grants nothing", () => {
    const visits = spyVisits();
    const first = at("?review", plugin());
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    for (const box of dialog.getAllByRole("checkbox")) {
      expect(box).not.toBeChecked();
    }
    expect(dialog.getByRole("button", { name: "Enable plugin" })).toBeDisabled();
    first.unmount();
    at("?review=1", plugin({ status: "enabled", active: true, candidate: pluginCandidate() }));
    expect(screen.getByRole("dialog", { name: "Update Hello to 1.1.0?" })).toBeInTheDocument();
    expect(visits).not.toHaveBeenCalled();
  });

  it("opens nothing for a plugin that runs, or without being asked", () => {
    const { unmount } = at("?review", plugin({ status: "enabled", active: true }));
    expect(screen.queryByRole("dialog")).toBeNull();
    unmount();
    at("", plugin());
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("The publisher keys", () => {
  it("are folded at the foot of the list", () => {
    renderWithPage(page(), { errors: {} });
    expect(screen.getByText("No key yet. For the rare case that a key must be revoked").closest("details")).not.toHaveAttribute("open");
  });
});
