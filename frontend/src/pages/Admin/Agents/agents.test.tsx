import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { AgentRow, AgentShowProps, AgentsIndexProps } from "../../../types/contract";
import AgentsIndex from "./Index";
import AgentShow from "./Show";

const budgets = { calls_per_minute: 60, changes_per_day: 200, tokens_per_day: 200000 };
const max = { calls_per_minute: 6000, changes_per_day: 100000, tokens_per_day: 100000000 };

function agent(overrides: Partial<AgentRow> = {}): AgentRow {
  return { id: "a1", name: "release-notes", owner: "ada", state: "active", budgets, created_at: "2026-01-01T00:00:00Z", ...overrides };
}

function index(overrides: Partial<AgentsIndexProps> = {}): AgentsIndexProps {
  return {
    agents: [agent(), agent({ id: "a2", name: "translator", state: "paused" })],
    all_paused: false,
    api_enabled: true,
    budgets: { default: budgets, max },
    policy: {
      provider: "openai_compatible at 127.0.0.1",
      self_hosted: false,
      setting: "ai.data.outside",
      used_by: ["site_assistant", "plugin_assistant"],
      classes: [
        { class: "published_content", allowed: true },
        { class: "personal_data", allowed: false },
      ],
    },
    named_policies: [],
    ...overrides,
  };
}

function show(overrides: Partial<AgentShowProps> = {}): AgentShowProps {
  return {
    agent: agent(),
    all_paused: false,
    api_enabled: true,
    used: { calls: 3, changes: 4, tokens: 5 },
    max,
    tokens: [
      {
        id: "t1",
        prefix: "crlt_0123456789ab",
        name: "worker",
        owner: { id: "u1", username: "ada" },
        scopes: ["content.view_published"],
        created_at: "2026-01-01T00:00:00Z",
        expires_at: "2026-04-01T00:00:00Z",
        last_used_at: null,
        revoked_at: null,
        agent: "a1",
        state: "active",
      },
    ],
    scopes: [{ id: "content.view_published", title: "Content: view published", declared_title: "Content: view published" }],
    lifetime: { default_days: 90, max_days: 365 },
    created: null,
    second_step: false,
    ...overrides,
  };
}

describe("Admin/Agents/Index", () => {
  it("lists agents with their owner and state, and the data policy with its setting", () => {
    renderPage(AgentsIndex, index());
    const table = screen.getByRole("table", { name: "Agents of this site" });
    expect(within(table).getByRole("link", { name: "release-notes" })).toHaveAttribute("href", "/admin/agents/a1");
    expect(within(table).getAllByText("ada")).toHaveLength(2);
    expect(within(table).getByText("paused")).toBeInTheDocument();
    const policy = screen.getByRole("table", { name: "What a model may be sent" });
    expect(within(policy).getByRole("row", { name: /Personal data no/ })).toBeInTheDocument();
    expect(screen.getByText(/ai\.data\.outside/)).toBeInTheDocument();
  });

  it("shows each named provider with its own list and who asks it", () => {
    const named = {
      provider: "local (openai_compatible at 127.0.0.1)",
      configured: true,
      setting: "ai.providers.local.data",
      used_by: ["site_assistant" as const],
      classes: [{ class: "configuration" as const, allowed: true }],
    };
    const spare = { ...named, provider: "spare (anthropic)", configured: false, setting: "ai.providers.spare.data", used_by: [], classes: [] };
    const base = index();
    renderPage(AgentsIndex, { ...base, policy: { ...base.policy, provider: null }, named_policies: [named, spare] });
    const table = screen.getByRole("table", { name: /What local .* may be sent/ });
    expect(within(table).getByRole("row", { name: /yes/ })).toBeInTheDocument();
    expect(screen.getByText("The site assistant asks this provider.")).toBeInTheDocument();
    expect(screen.getByText("No assistant asks this provider.")).toBeInTheDocument();
    expect(screen.getByText(/its key is not set/)).toBeInTheDocument();
    expect(screen.queryByText(/No model provider is configured/)).not.toBeInTheDocument();
  });

  it("makes an agent with its budgets", async () => {
    const visits = spyVisits();
    renderPage(AgentsIndex, index());
    const form = screen.getByRole("form", { name: "Make an agent" });
    const submit = within(form).getByRole("button", { name: "Make agent" });
    expect(submit).toBeDisabled();
    await userEvent.type(within(form).getByRole("textbox", { name: "Name" }), "helper");
    await userEvent.clear(within(form).getByRole("spinbutton", { name: "Requests a minute" }));
    await userEvent.type(within(form).getByRole("spinbutton", { name: "Requests a minute" }), "5");
    await userEvent.click(submit);
    expect(visit(visits)).toMatchObject({
      url: "/admin/agents",
      method: "post",
      data: { name: "helper", owner: "", calls_per_minute: 5, changes_per_day: 200, tokens_per_day: 200000 },
    });
  });

  it("says that all are paused and offers to resume them", async () => {
    const visits = spyVisits();
    renderPage(AgentsIndex, index({ all_paused: true }));
    expect(screen.getByText("Every agent is paused")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Resume all agents" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Resume all agents" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/agents/resume-all", method: "post" });
  });
});

describe("Admin/Agents/Show", () => {
  it("shows what it used and pauses it", async () => {
    const visits = spyVisits();
    renderPage(AgentShow, show());
    expect(screen.getByText("3 of 60")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Pause" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Pause" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/agents/a1/pause", method: "post" });
  });

  it("makes no token without a scope and the password", async () => {
    const visits = spyVisits();
    renderPage(AgentShow, show());
    const form = screen.getByRole("form", { name: "Make a token" });
    await userEvent.type(within(form).getByRole("textbox", { name: "Name" }), "worker");
    await userEvent.type(within(form).getByLabelText("Your current password"), "secret password");
    const submit = within(form).getByRole("button", { name: "Make token" });
    expect(submit).toBeDisabled();
    await userEvent.click(within(form).getByRole("checkbox", { name: /Content: view published/ }));
    await userEvent.click(submit);
    expect(visit(visits)).toMatchObject({
      url: "/admin/agents/a1/tokens",
      method: "post",
      data: { name: "worker", expires_in_days: 90, scopes: ["content.view_published"], password: "secret password" },
    });
  });

  it("shows a new token once and revokes a token of the agent", async () => {
    const visits = spyVisits();
    const [record] = show().tokens;
    if (record === undefined) {
      throw new Error("a token");
    }
    renderPage(AgentShow, show({ created: { token: "crlt_0123456789ab_secret", record } }));
    expect(screen.getByLabelText("The new token")).toHaveTextContent("crlt_0123456789ab_secret");
    await userEvent.click(screen.getByRole("button", { name: /^Revoke the token/ }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Revoke" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/agents/a1/tokens/t1", method: "delete" });
  });
});
