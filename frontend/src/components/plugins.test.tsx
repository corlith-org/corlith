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
    // What works only with its own has one box; what it stands for is named beside it.
    const own = within(dialog).getByRole("checkbox", { name: "Allow these 2, which work only with what is the plugin's own" });
    expect(own).toHaveAccessibleDescription("Write to the site log. log Store its own data. kv");
    await userEvent.click(own);
    await userEvent.click(own);
    expect(enable).toBeDisabled();
    await userEvent.click(own);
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

describe("ConsentDialog as a decision", () => {
  const show = (overrides: Parameters<typeof plugin>[0], picture?: string) => {
    render(<ConsentDialog plugin={plugin(overrides)} open onCancel={vi.fn()} onEnable={vi.fn()} picture={picture} />);
    return within(screen.getByRole("dialog"));
  };
  const capability = (id: string, weight: "data" | "reach" | "own", sensitive = weight !== "own") => ({ id, description: `May ${id}.`, sensitive, weight, granted: false });

  it("says whose package it is and who signed it", () => {
    const dialog = show({ trust: "untrusted_key" }, "/plugins/hello/picture.png");
    expect(dialog.getByText("Says hello.")).toBeInTheDocument();
    expect(dialog.getByText(/Version 1\.0\.0 · by Example Author/)).toHaveTextContent("Signed by an unknown key");
    expect(screen.getByRole("dialog").querySelector("img")).toHaveAttribute("src", "/plugins/hello/picture.png");
  });

  it("asks for what weighs most first, and leaves out no capability", () => {
    const dialog = show({ capabilities: [capability("log", "own"), capability("mail", "reach"), capability("people", "data"), capability("read", "data")] });
    expect(dialog.getAllByRole("checkbox").map((box) => box.id.split("-").pop())).toEqual(["people", "read", "mail", "own"]);
    expect(within(dialog.getByRole("group", { name: "The site's content, and people" })).getAllByRole("checkbox")).toHaveLength(2);
    for (const box of dialog.getAllByRole("checkbox")) {
      expect(box).not.toBeChecked();
    }
  });

  it("says why it cannot go on yet", async () => {
    const dialog = show({ capabilities: [capability("people", "data"), capability("log", "own"), capability("kv", "own")] });
    const enable = dialog.getByRole("button", { name: "Enable plugin" });
    // Boxes are counted, not capabilities.
    expect(enable).toHaveAccessibleDescription("To go on, tick the 2 boxes that are left and enter your password.");
    await userEvent.click(dialog.getByRole("checkbox", { name: /people$/ }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    expect(enable).toBeDisabled();
    expect(enable).toHaveAccessibleDescription("To go on, tick the box that is left.");
    await userEvent.click(dialog.getByRole("checkbox", { name: /plugin's own$/ }));
    expect(enable).toBeEnabled();
    expect(enable).not.toHaveAccessibleDescription();
  });

  it("lets one box stand only for what is neither sensitive nor about anything else", async () => {
    const onEnable = vi.fn();
    const asked = [capability("log", "own"), capability("kv", "own"), capability("odd", "own", true), capability("signals", "data", false), capability("mail", "reach")];
    render(<ConsentDialog plugin={plugin({ capabilities: asked })} open onCancel={vi.fn()} onEnable={onEnable} />);
    const dialog = within(screen.getByRole("dialog"));
    // A sensitive one never hides in the group, nor one that learns of people.
    expect(dialog.getAllByRole("checkbox")).toHaveLength(4);
    const own = dialog.getByRole("checkbox", { name: /plugin's own$/ });
    expect(own).toHaveAccessibleDescription("May log. log May kv. kv");
    await userEvent.click(own);
    for (const id of ["odd", "signals", "mail"]) {
      expect(dialog.getByRole("checkbox", { name: new RegExp(`${id}$`) })).not.toBeChecked();
      await userEvent.click(dialog.getByRole("checkbox", { name: new RegExp(`${id}$`) }));
    }
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Enable plugin" }));
    // The grant names every capability, as it did with a box each.
    expect(onEnable).toHaveBeenCalledWith(["log", "kv", "odd", "signals", "mail"], "cd".repeat(32), "pw", []);
  });

  it("folds only what can wait, and says how much it folds", () => {
    const route = (method: string, path: string, audience: "admin" | "public" | "webhook", permission = "") => ({ method, path, permission, audience });
    const dialog = show({
      hooks: [
        { name: "hello.piece", description: "Its own.", influences: true, problem: null },
        { name: "entity.content.saved", description: "Sees saved content.", influences: false, problem: null },
        { name: "entity.content.before_save", description: "Changes content.", influences: true, problem: null },
        { name: "entity.saved", description: "Every type.", influences: false, problem: "subscribe per type" },
      ],
      declared_routes: [
        route("GET", "/forms/{form}", "public"),
        route("POST", "/plugins/hello/send/{form}", "public"),
        route("POST", "/plugins/hello/paid", "webhook"),
        route("GET", "/plugins/hello/", "admin", "plugin.hello.view"),
      ],
      declarations: ["Keeps records called “a”.", "Asks for a secret: “Key”."],
      notable_declarations: ["Asks for a secret: “Key”."],
      records: { kinds: 1, personal: 1 },
      settings: [{ name: "key", title: "Key", description: "", required: true, set: false, kind: "secret", value: null, options: [] }],
    });
    const seen = dialog.getByRole("region", { name: "Know this too" });
    expect(seen.closest("details")).toBeNull();
    expect(seen).toHaveTextContent("Asks for a secret");
    expect(seen).toHaveTextContent("Changes content.");
    expect(seen).toHaveTextContent("Refused: subscribe per type");
    expect(seen).toHaveTextContent("It does not start until “Key” is filled in");
    expect(seen).not.toHaveTextContent("Its own.");
    expect(seen).not.toHaveTextContent("Sees saved content.");
    // The whole list stands folded, what is noted above included, and each fold says what it holds.
    const pages = dialog.getByRole("region", { name: "Pages" });
    expect(pages.querySelector("summary")).toHaveTextContent("3 addresses open to everyone, under /forms, /plugins/hello; 1 more only for people with a permission");
    expect(pages.querySelectorAll("li")).toHaveLength(4);
    const kept = dialog.getByRole("region", { name: "What it keeps, runs and offers" });
    expect(kept.querySelector("summary")).toHaveTextContent("Keeps 1 kind of records of its own, 1 that may be about people");
    expect(kept.querySelectorAll("li")).toHaveLength(2);
    expect(dialog.getByRole("region", { name: "Hooks" }).querySelectorAll("li")).toHaveLength(4);
    for (const fold of screen.getByRole("dialog").querySelectorAll("details")) {
      expect(fold.open).toBe(false);
    }
    // The digest is in sight, whatever is folded.
    expect(dialog.getByText(/Consent digest/).closest("details")).toBeNull();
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
