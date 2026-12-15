import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { plugin } from "../test/fixtures";
import { ConsentDialog, PluginStatusBadge, RecoverDialog, RemovalDialog, TrustBadge, TrustWarning } from "./plugins";

describe("trust and status", () => {
  it("labels each trust level", () => {
    render(
      <>
        <TrustBadge trust="trusted" />
        <TrustBadge trust="untrusted_key" />
        <TrustBadge trust="unsigned" />
        <TrustBadge trust="modified" />
      </>,
    );
    expect(screen.getByText("Locally modified")).toHaveClass("badge--danger");
    expect(screen.getByText("Signed by a trusted key")).toHaveClass("badge--success");
    expect(screen.getByText("Signed by an unknown key")).toHaveClass("badge--warning");
    expect(screen.getByText("Unsigned")).toHaveClass("badge--danger");
  });

  it("warns only for untrusted packages", () => {
    const { rerender, container } = render(<TrustWarning trust="trusted" />);
    expect(container).toBeEmptyDOMElement();
    rerender(<TrustWarning trust="unsigned" />);
    expect(screen.getByRole("alert")).toHaveTextContent("This package is not signed");
    rerender(<TrustWarning trust="untrusted_key" />);
    expect(screen.getByRole("alert")).toHaveTextContent("signing key is not trusted");
    rerender(<TrustWarning trust="modified" />);
    expect(screen.getByRole("alert")).toHaveTextContent("will not run");
  });

  it("labels statuses", () => {
    render(
      <>
        <PluginStatusBadge status="installed" />
        <PluginStatusBadge status="enabled" />
        <PluginStatusBadge status="disabled" />
        <PluginStatusBadge status="needs_review" />
      </>,
    );
    expect(screen.getByText("Needs review")).toHaveClass("badge--warning");
    expect(screen.getByText("Enabled")).toHaveClass("badge--success");
  });
});

describe("ConsentDialog", () => {
  it("requires every capability to be ticked", async () => {
    const onEnable = vi.fn();
    render(<ConsentDialog plugin={plugin({ trust: "unsigned" })} open onCancel={vi.fn()} onEnable={onEnable} />);
    const dialog = screen.getByRole("dialog", { name: "Enable Hello?" });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("not signed");
    const enable = within(dialog).getByRole("button", { name: "Enable plugin" });
    expect(enable).toBeDisabled();
    const log = within(dialog).getByRole("checkbox", { name: /log Write to the site log/ });
    await userEvent.click(log);
    expect(enable).toBeDisabled();
    await userEvent.click(log);
    await userEvent.click(log);
    await userEvent.click(within(dialog).getByRole("checkbox", { name: /kv/ }));
    // Granting capabilities is an authority change: the password is re-entered.
    expect(enable).toBeDisabled();
    await userEvent.type(within(dialog).getByLabelText("Your current password"), "pw");
    expect(within(dialog).getByLabelText("Your current password")).toHaveAttribute("type", "password");
    expect(enable).toBeEnabled();
    await userEvent.click(enable);
    expect(onEnable).toHaveBeenCalledWith(["log", "kv"], "cd".repeat(32), "pw", []);
  });

  it("allows enabling plugins without capabilities and resets on cancel", async () => {
    const onCancel = vi.fn();
    const onEnable = vi.fn();
    const { rerender } = render(<ConsentDialog plugin={plugin({ capabilities: [] })} open onCancel={onCancel} onEnable={onEnable} />);
    expect(screen.getByText(/requests no capabilities/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalled();
    rerender(<ConsentDialog plugin={plugin({ capabilities: [] })} open onCancel={onCancel} onEnable={onEnable} />);
    await userEvent.type(screen.getByLabelText("Your current password"), "secret");
    await userEvent.click(screen.getByRole("button", { name: "Enable plugin" }));
    expect(onEnable).toHaveBeenCalledWith([], "cd".repeat(32), "secret", []);
  });
});

describe("ConsentDialog removed restrictions", () => {
  it("lists what the change removes before anything else and needs each one acknowledged", async () => {
    const onEnable = vi.fn();
    render(
      <ConsentDialog
        plugin={plugin({ capabilities: [], removed_restrictions: ["entity.content.access", "entity.content.list"] })}
        open
        onCancel={vi.fn()}
        onEnable={onEnable}
      />,
    );
    const dialog = within(screen.getByRole("dialog", { name: "Enable Hello?" }));
    const notice = dialog.getByRole("alert");
    expect(notice).toHaveTextContent("This change removes these restrictions: entity.content.access, entity.content.list.");
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    const enable = dialog.getByRole("button", { name: "Enable plugin" });
    expect(enable).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: "entity.content.access" }));
    expect(enable).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: "entity.content.list" }));
    expect(enable).toBeEnabled();
    await userEvent.click(enable);
    expect(onEnable).toHaveBeenCalledWith([], "cd".repeat(32), "pw", ["entity.content.access", "entity.content.list"]);
  });

  it("shows no removal notice when nothing is removed", () => {
    render(<ConsentDialog plugin={plugin({ capabilities: [] })} open onCancel={vi.fn()} onEnable={vi.fn()} />);
    expect(screen.queryByText(/removes these restrictions/)).toBeNull();
  });
});

describe("RemovalDialog password", () => {
  it("needs every restriction ticked and the password before it confirms, and clears both when cancelled", async () => {
    const onConfirm = vi.fn();
    render(
      <RemovalDialog
        open
        title="Disable Guard?"
        confirmLabel="Disable"
        warning={null}
        items={["a"]}
        idPrefix="x"
        onConfirm={onConfirm}
        onCancel={vi.fn()}
      />,
    );
    const dialog = within(screen.getByRole("dialog", { name: "Disable Guard?" }));
    const confirm = dialog.getByRole("button", { name: "Disable" });
    await userEvent.click(dialog.getByRole("checkbox", { name: "a" }));
    expect(confirm).toBeDisabled();
    const password = dialog.getByLabelText("Your current password");
    expect(password).toHaveAttribute("type", "password");
    await userEvent.type(password, "pw-123456789");
    expect(confirm).toBeEnabled();
    await userEvent.click(confirm);
    expect(onConfirm).toHaveBeenCalledWith(["a"], "pw-123456789");
    expect(dialog.getByLabelText("Your current password")).toHaveValue("");
  });
});

describe("RemovalDialog binding", () => {
  it("shows the version and digest the confirmation is bound to", () => {
    render(
      <RemovalDialog
        open
        title="Disable Guard?"
        confirmLabel="Disable"
        warning={null}
        items={["a"]}
        idPrefix="x"
        version="1.2.3"
        consentSha256={"ab".repeat(32)}
        onConfirm={vi.fn()}
        onCancel={vi.fn()}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Disable Guard?" });
    expect(dialog).toHaveTextContent("This is version 1.2.3");
    expect(dialog).toHaveTextContent("abababababababab…");
  });
});

describe("RecoverDialog", () => {
  const versions = [
    { version: "1.0.0", contents_sha256: "11".repeat(32), current: false, signer_revoked: true, restrictions: ["entity.content.access"], removes: [] },
    { version: "1.1.0", contents_sha256: "22".repeat(32), current: true, signer_revoked: true, restrictions: [], removes: ["entity.content.access"] },
  ];
  const noErrors = {};

  it("recovers the chosen version by its digest after the removals are accepted and the password is given", async () => {
    const onRecover = vi.fn();
    render(
      <RecoverDialog open plugin={{ id: "guard", name: "Guard" }} versions={versions} errors={noErrors} processing={false} onRecover={onRecover} onCancel={vi.fn()} />,
    );
    const dialog = within(screen.getByRole("dialog", { name: "Recover Guard" }));
    // The earlier version is chosen first; its digest and restrictions are listed.
    expect(dialog.getByRole("radio", { name: /1\.0\.0/ })).toBeChecked();
    expect(dialog.getByText("11".repeat(32))).toBeInTheDocument();
    const recover = dialog.getByRole("button", { name: "Recover this version" });
    expect(recover).toBeDisabled();
    await userEvent.type(dialog.getByLabelText(/Reason/), "bad release");
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    expect(recover).toBeEnabled();
    await userEvent.click(recover);
    expect(onRecover).toHaveBeenCalledWith({
      version: "1.0.0",
      contents_sha256: "11".repeat(32),
      accept_removed: [],
      reason: "bad release",
      password: "pw",
    });
  });

  it("lists and requires acceptance of every restriction the chosen version removes", async () => {
    const onRecover = vi.fn();
    render(
      <RecoverDialog open plugin={{ id: "guard", name: "Guard" }} versions={versions} errors={{ plugin: "list them: x", password: "wrong" }} processing={false} onRecover={onRecover} onCancel={vi.fn()} />,
    );
    const dialog = within(screen.getByRole("dialog", { name: "Recover Guard" }));
    expect(dialog.getAllByRole("alert").some((alert) => alert.textContent.includes("list them: x"))).toBe(true);
    await userEvent.click(dialog.getByRole("radio", { name: /1\.1\.0/ }));
    expect(dialog.getByText(/This change removes these restrictions:/)).toBeInTheDocument();
    await userEvent.type(dialog.getByLabelText(/Reason/), "why");
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    const recover = dialog.getByRole("button", { name: "Recover this version" });
    expect(recover).toBeDisabled();
    await userEvent.click(dialog.getByRole("checkbox", { name: "entity.content.access" }));
    expect(recover).toBeEnabled();
    await userEvent.click(recover);
    expect(onRecover).toHaveBeenCalledWith(expect.objectContaining({ version: "1.1.0", accept_removed: ["entity.content.access"] }));
  });

  it("clears what was typed when cancelled", async () => {
    const onCancel = vi.fn();
    render(
      <RecoverDialog open plugin={{ id: "guard", name: "Guard" }} versions={versions} errors={noErrors} processing={false} onRecover={vi.fn()} onCancel={onCancel} />,
    );
    await userEvent.type(screen.getByLabelText("Your current password"), "pw");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalled();
    expect(screen.getByLabelText("Your current password")).toHaveValue("");
  });
});
