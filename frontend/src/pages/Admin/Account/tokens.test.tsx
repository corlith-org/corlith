import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ApiTokenRow, ApiTokensProps } from "../../../types/contract";
import ApiTokens from "./Tokens";

function row(overrides: Partial<ApiTokenRow> = {}): ApiTokenRow {
  return {
    id: "t1",
    prefix: "crlt_0123456789ab",
    name: "CI deploy",
    owner: { id: "u1", username: "editor" },
    scopes: null,
    created_at: "2026-01-01T00:00:00Z",
    expires_at: "2026-04-01T00:00:00Z",
    last_used_at: null,
    revoked_at: null,
    agent: null,
    state: "active",
    ...overrides,
  };
}

function props(overrides: Partial<ApiTokensProps> = {}): ApiTokensProps {
  return {
    tokens: [row(), row({ id: "t2", prefix: "crlt_ba9876543210", name: "Old", state: "revoked", revoked_at: "2026-02-01T00:00:00Z", scopes: ["content.view_published"] })],
    scopes: [
      { id: "content.view_published", title: "Content: view published", declared_title: "Content: view published" },
      { id: "content.article.create", title: "Article: create new", declared_title: "Article: create new" },
    ],
    can_create: true,
    api_enabled: true,
    lifetime: { default_days: 90, max_days: 365 },
    created: null,
    second_step: false,
    ...overrides,
  };
}

describe("Admin/Account/Tokens", () => {
  it("lists tokens by prefix only, with their scope and state", () => {
    renderPage(ApiTokens, props());
    expect(document.title).toBe("API tokens");
    const table = screen.getByRole("table", { name: "Your tokens" });
    expect(within(table).getByText("crlt_0123456789ab…")).toBeInTheDocument();
    expect(within(table).getByText("Everything you may do")).toBeInTheDocument();
    expect(within(table).getByText("content.view_published")).toBeInTheDocument();
    expect(within(table).getByText("revoked")).toBeInTheDocument();
    expect(within(table).getAllByText("Never")).toHaveLength(2);
    // Only active tokens can be revoked.
    expect(within(table).getAllByRole("button", { name: /^Revoke the token/ })).toHaveLength(1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("makes a token with the password, a lifetime and a narrowed scope", async () => {
    const visits = spyVisits();
    renderPage(ApiTokens, props());
    const form = screen.getByRole("form", { name: "Make a token" });
    const submit = within(form).getByRole("button", { name: "Make token" });
    expect(submit).toBeDisabled();
    await userEvent.type(within(form).getByRole("textbox", { name: "Name" }), "Agent");
    await userEvent.clear(within(form).getByRole("spinbutton", { name: "Expires after (days)" }));
    await userEvent.type(within(form).getByRole("spinbutton", { name: "Expires after (days)" }), "7");
    await userEvent.click(within(form).getByRole("checkbox", { name: "Only some of my permissions" }));
    const list = within(form).getByRole("list", { name: "Permissions of the token" });
    await userEvent.click(within(list).getByRole("checkbox", { name: /Content: view published/ }));
    await userEvent.type(within(form).getByLabelText("Your current password"), "secret password");
    await userEvent.click(submit);
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/account/tokens",
      method: "post",
      data: { name: "Agent", expires_in_days: 7, scopes: ["content.view_published"], password: "secret password" },
    });
  });

  it("asks for a second-step code when the account has an authenticator", async () => {
    const visits = spyVisits();
    renderPage(ApiTokens, props({ second_step: true }));
    const form = screen.getByRole("form", { name: "Make a token" });
    await userEvent.type(within(form).getByRole("textbox", { name: "Name" }), "Agent");
    await userEvent.type(within(form).getByLabelText("Your current password"), "pw");
    const submit = within(form).getByRole("button", { name: "Make token" });
    expect(submit).toBeDisabled();
    await userEvent.type(within(form).getByLabelText(/Code from your authenticator app/), "123456");
    await userEvent.click(submit);
    const sent = visit(visits);
    expect(sent.data).toMatchObject({ password: "pw", otp: "123456" });
    await act(async () => {
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(within(form).getByLabelText(/Code from your authenticator app/)).toHaveValue("");
  });

  it("names each scope by its key, and by its declared title when retitled (H6)", async () => {
    renderPage(
      ApiTokens,
      props({
        scopes: [{ id: "plugin.administer", title: "View public pages", declared_title: "Administer plugins" }],
      }),
    );
    const form = screen.getByRole("form", { name: "Make a token" });
    await userEvent.click(within(form).getByRole("checkbox", { name: "Only some of my permissions" }));
    const list = within(form).getByRole("list", { name: "Permissions of the token" });
    expect(within(list).getByText("plugin.administer")).toBeInTheDocument();
    expect(within(list).getByText("Declared as “Administer plugins”")).toBeInTheDocument();
  });

  it("sends no scope unless narrowed", async () => {
    const visits = spyVisits();
    renderPage(ApiTokens, props());
    const form = screen.getByRole("form", { name: "Make a token" });
    await userEvent.type(within(form).getByRole("textbox", { name: "Name" }), "All");
    await userEvent.type(within(form).getByLabelText("Your current password"), "pw");
    await userEvent.click(within(form).getByRole("button", { name: "Make token" }));
    expect(visit(visits).data).toMatchObject({ scopes: null, expires_in_days: 90 });
  });

  it("shows a new token once, as text, with a warning", () => {
    renderPage(ApiTokens, props({ created: { token: "crlt_0123456789ab_" + "f".repeat(64), record: row({ name: "Agent" }) } }));
    expect(screen.getByLabelText("The new token")).toHaveTextContent("crlt_0123456789ab_ffff");
    expect(screen.getByText(/shown only this once/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
  });

  it("revokes after confirmation", async () => {
    const visits = spyVisits();
    renderPage(ApiTokens, props());
    await userEvent.click(screen.getByRole("button", { name: "Revoke the token CI deploy" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Revoke" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/tokens/t1", method: "delete" });
  });

  it("explains when tokens cannot be made or the API is off", () => {
    renderPage(ApiTokens, props({ can_create: false, api_enabled: false, tokens: [] }));
    expect(screen.queryByRole("form", { name: "Make a token" })).not.toBeInTheDocument();
    expect(screen.getByText("Your account may not make API tokens.")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("The web API is turned off");
    expect(screen.getByText("You have no tokens.")).toBeInTheDocument();
  });
});
