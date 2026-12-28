import { router } from "@inertiajs/react";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, ENTITY_ID, fileView, renderTree, summary } from "../test/fixtures";
import { renderPage, spyVisits, visit } from "../test/harness";
import Assistant from "./Admin/Assistant";
import Dashboard from "./Admin/Dashboard";
import ForgotPassword from "./Auth/ForgotPassword";
import Login from "./Auth/Login";
import Register from "./Auth/Register";
import ResetPassword from "./Auth/ResetPassword";
import SignInLink from "./Auth/SignInLink";
import Verify from "./Auth/Verify";
import ErrorPage from "./Error";
import SiteEntity from "./Site/Entity";
import Home from "./Site/Home";

const NO_LINKS = { accounts: { registration: false, password_reset: false }, to: null };

describe("Auth/Login", () => {
  it("posts credentials and clears the password on error", async () => {
    const visits = spyVisits();
    renderPage(Login, NO_LINKS, { errors: { identifier: "These credentials do not match." } });
    expect(document.title).toBe("Log in");
    const identifier = screen.getByRole("textbox", { name: /Username or email/ });
    expect(identifier).toHaveAccessibleDescription("These credentials do not match.");
    await userEvent.type(identifier, "admin");
    const password = screen.getByLabelText(/^Password/);
    await userEvent.type(password, "wrong");
    await userEvent.click(screen.getByRole("button", { name: "Log in" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/login", method: "post", data: { identifier: "admin", password: "wrong" } });
    sent.options.onError?.({});
    await vi_waitForEmpty(password);
  });
});

describe("Auth/Login on the way to a page", () => {
  it("sends along the page to go on to", async () => {
    const visits = spyVisits();
    renderPage(Login, { ...NO_LINKS, to: "/members/letter?page=2" });
    await userEvent.type(screen.getByRole("textbox", { name: /Username or email/ }), "ada");
    await userEvent.type(screen.getByLabelText(/^Password/), "right");
    await userEvent.click(screen.getByRole("button", { name: "Log in" }));
    expect(visit(visits).data).toMatchObject({ to: "/members/letter?page=2" });
  });
});

describe("Auth/Login throttling", () => {
  it("shows the lockout message on the identifier", () => {
    renderPage(Login, NO_LINKS, { errors: { identifier: "Too many attempts. Try again in 5 minutes." } });
    expect(screen.getByRole("textbox", { name: /Username or email/ })).toHaveAccessibleDescription(
      "Too many attempts. Try again in 5 minutes.",
    );
  });
});

async function vi_waitForEmpty(element: HTMLElement) {
  const { waitFor } = await import("@testing-library/react");
  await waitFor(() => {
    expect(element).toHaveValue("");
  });
}

describe("Admin/Dashboard", () => {
  it("says what is left to do on a new site", () => {
    const stats = { content: 0, users: 1, plugins: 0 };
    renderPage(Dashboard, { stats, recent: [], warnings: [], first_steps: ["two_step", "mail", "content"] });
    expect(screen.getByRole("link", { name: "Turn on two-step sign-in" })).toHaveAttribute("href", "/admin/account/security");
    expect(screen.getByRole("link", { name: "Set up mail" })).toHaveAttribute("href", "/admin/mail");
    expect(screen.getByRole("link", { name: "Write a first item" })).toHaveAttribute("href", "/admin/content/content");
  });

  it("shows stats and recent content", () => {
    renderPage(Dashboard, { stats: { content: 12, users: 3, plugins: 1 }, recent: [summary()], warnings: [] });
    expect(document.title).toBe("Dashboard");
    expect(screen.queryByText("Configuration warning")).not.toBeInTheDocument();
    expect(screen.getByText("Content items").nextSibling).toHaveTextContent("12");
    expect(screen.getByRole("link", { name: "Hello world" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
  });

  it("has an empty state", () => {
    renderPage(Dashboard, { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] });
    expect(screen.getByText("No content yet.")).toBeInTheDocument();
  });

  it("lets an administrator start a backup, unless one is being written", async () => {
    const visits = spyVisits();
    const backups = {
      health: "good" as const,
      place: "dir:/srv/backups",
      kept: 1,
      encrypted: true,
      kept_unencrypted: 0,
      last_good: null,
      failed_at: null,
      error: null,
      note: null,
      next: null,
      running: false,
    };
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [], backups };
    const { unmount } = renderPage(Dashboard, props);
    expect(screen.queryByRole("button", { name: "Back up now" })).not.toBeInTheDocument();
    unmount();
    const running = renderPage(Dashboard, { ...props, can_back_up: true, backups: { ...backups, running: true } });
    expect(screen.getByRole("button", { name: "Back up now" })).toBeDisabled();
    running.unmount();
    renderPage(Dashboard, { ...props, can_back_up: true });
    await userEvent.click(screen.getByRole("button", { name: "Back up now" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/backups/now", method: "post" });
  });

  it("says loudly that the scheduled backup failed, and why", () => {
    const backups = {
      health: "failed" as const,
      place: "dir:/srv/backups",
      kept: 2,
      encrypted: true,
      kept_unencrypted: 0,
      last_good: null,
      failed_at: "2026-12-24T03:00:00Z",
      error: "/srv/backups is not a directory that is there",
      note: null,
      next: null,
      running: false,
    };
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };
    renderPage(Dashboard, { ...props, backups });
    expect(screen.getByText("The last scheduled backup failed")).toBeInTheDocument();
    expect(screen.getByText("/srv/backups is not a directory that is there")).toBeInTheDocument();
    expect(screen.getByText(/none yet/)).toBeInTheDocument();
    expect(screen.queryByText(/not encrypted/)).not.toBeInTheDocument();
  });

  it("says that scheduled backups are not encrypted, all or some", () => {
    const backups = {
      health: "good" as const,
      place: "dir:/srv/backups",
      kept: 3,
      encrypted: false,
      kept_unencrypted: 3,
      last_good: "2026-12-24T03:00:00Z",
      failed_at: null,
      error: null,
      note: null,
      next: null,
      running: false,
    };
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };
    const { unmount } = renderPage(Dashboard, { ...props, backups });
    expect(screen.getByText(/^They are not encrypted/)).toBeInTheDocument();
    unmount();
    // A key was set since.
    renderPage(Dashboard, { ...props, backups: { ...backups, encrypted: true, kept_unencrypted: 2 } });
    expect(screen.queryByText(/^They are not encrypted/)).not.toBeInTheDocument();
    expect(screen.getByText("Of those kept, not encrypted: 2")).toBeInTheDocument();
  });

  it("lists what became of each backup run", () => {
    const run = {
      state: "kept" as const,
      started_at: "2026-12-24T03:00:00Z",
      ended_at: "2026-12-24T03:01:00Z",
      bytes: 2048,
      encrypted: true,
      asked: false,
      place: "dir:/srv/backups",
      error: null,
    };
    const failed = {
      ...run,
      state: "failed" as const,
      started_at: "2026-12-23T03:00:00Z",
      bytes: null,
      encrypted: false,
      asked: true,
      place: "s3:bucket/site",
      error: "the disk is full",
    };
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };
    renderPage(Dashboard, { ...props, backup_records: [run, failed] });
    const table = screen.getByRole("table", { name: "The newest runs, the newest first" });
    const [header, kept, broken] = within(table).getAllByRole("row");
    expect(within(header as HTMLElement).getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual([
      "Started",
      "What became of it",
      "Size",
      "Encryption",
      "Made",
      "Where",
      "Why, or what went wrong",
    ]);
    const cells = (row: HTMLElement) => within(row).getAllByRole("cell").map((cell) => cell.textContent);
    expect((kept as HTMLElement).querySelector("time")).toHaveAttribute("datetime", run.started_at);
    expect(cells(kept as HTMLElement)).toEqual(["Kept", expect.stringMatching(/^2(\.0)?\s?(KiB|kB|KB)$/), "Encrypted", "By the schedule", "dir:/srv/backups", ""]);
    expect(cells(broken as HTMLElement)).toEqual(["Failed", "", "Not encrypted", "Asked for", "s3:bucket/site", "the disk is full"]);
  });

  it("shows no table of backup runs and no mail checkbox without them", () => {
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };
    const without = renderPage(Dashboard, props);
    expect(screen.queryByRole("heading", { name: "Recent backups" })).not.toBeInTheDocument();
    expect(screen.queryByRole("checkbox", { name: "Mail me when a backup fails" })).not.toBeInTheDocument();
    without.unmount();
    // As the server sends them to whoever gets neither.
    renderPage(Dashboard, { ...props, backup_records: [], backup_mail: null });
    expect(screen.queryByRole("heading", { name: "Recent backups" })).not.toBeInTheDocument();
    expect(screen.queryByRole("checkbox", { name: "Mail me when a backup fails" })).not.toBeInTheDocument();
  });

  it("lets an administrator choose whether to be mailed about a failed backup", async () => {
    const visits = spyVisits();
    const props = { stats: { content: 0, users: 1, plugins: 0 }, recent: [], warnings: [] };
    const toAll = /^Every administrator turned this mail off/;
    const on = renderPage(Dashboard, { ...props, backup_mail: { wanted: true, to_all: false } });
    const box = screen.getByRole("checkbox", { name: "Mail me when a backup fails" });
    expect(box).toBeChecked();
    expect(box).toHaveAccessibleDescription(/^For you alone\./);
    expect(screen.queryByText(toAll)).not.toBeInTheDocument();
    await userEvent.click(box);
    expect(visit(visits)).toMatchObject({ url: "/admin/backups/notices", method: "put", data: { wanted: false } });
    on.unmount();
    visits.mockClear();
    renderPage(Dashboard, { ...props, backup_mail: { wanted: false, to_all: true } });
    expect(screen.getByText(toAll)).toBeInTheDocument();
    const off = screen.getByRole("checkbox", { name: "Mail me when a backup fails" });
    expect(off).not.toBeChecked();
    await userEvent.click(off);
    expect(visit(visits)).toMatchObject({ url: "/admin/backups/notices", method: "put", data: { wanted: true } });
  });

  it("lists configuration warnings", () => {
    renderPage(Dashboard, {
      stats: { content: 0, users: 1, plugins: 0 },
      recent: [],
      warnings: ["requests arrive through a proxy that is not configured"],
    });
    expect(screen.getByText("Configuration warning")).toBeInTheDocument();
    expect(screen.getByText("requests arrive through a proxy that is not configured")).toBeInTheDocument();
  });
});

describe("Admin/Assistant", () => {
  const draft = {
    summary: "A plugin that greets.",
    requested_capabilities: [{ capability: "log", reason: "To record greetings." }],
    dependencies: [{ name: "serde_json", features: ["std"] }],
    capability_changes: { kept: ["log"], removed: ["http:fetch:x.example"], added: [] },
    warnings: ["Uses a network host you did not mention."],
    files: [
      { path: "plugin.toml", content: "id = \"greeter\"" },
      { path: "src/lib.rs", content: "fn main() {}" },
    ],
  };

  it("is disabled with an explanation when not configured", () => {
    renderPage(Assistant, { configured: false, draft: null });
    expect(document.title).toBe("Plugin assistant");
    expect(screen.getByText("The assistant is not configured")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /What should the plugin do/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Generate draft" })).toBeDisabled();
  });

  // Submitting (the streamed request) is covered in `Admin/Assistant.test.tsx`.
  it("renders a draft given as a prop", async () => {
    renderPage(Assistant, { configured: true, draft });
    const section = within(screen.getByRole("region", { name: "Draft plugin" }));
    expect(section.getByText("A plugin that greets.")).toBeInTheDocument();
    expect(section.getByRole("alert")).toHaveTextContent("Uses a network host you did not mention.");
    expect(section.getAllByText("log")[0]?.closest("dt")?.nextSibling).toHaveTextContent("To record greetings.");
    expect(section.getByText("serde_json")).toBeInTheDocument();
    expect(section.getByText(/features: std/)).toBeInTheDocument();
    expect(section.getByText("Removed").nextSibling).toHaveTextContent("http:fetch:x.example");
    expect(section.getByText("Added").nextSibling).toHaveTextContent("None");
    const first = section.getByRole("button", { name: "plugin.toml" });
    expect(first).toHaveAttribute("aria-pressed", "true");
    expect(section.getByText('id = "greeter"')).toBeInTheDocument();
    await userEvent.click(section.getByRole("button", { name: "src/lib.rs" }));
    expect(section.getByRole("button", { name: "src/lib.rs" })).toHaveAttribute("aria-pressed", "true");
    expect(section.getByText("fn main() {}")).toBeInTheDocument();
  });

  it("handles drafts without capabilities, warnings or files", () => {
    renderPage(Assistant, { configured: true, draft: {
        summary: "Empty",
        requested_capabilities: [],
        dependencies: [],
        capability_changes: null,
        warnings: [],
        files: [],
      } });
    expect(screen.getByText("None.")).toBeInTheDocument();
    expect(screen.getByText("Only the plugin SDK.")).toBeInTheDocument();
    expect(screen.queryByText("Capability changes from the original")).not.toBeInTheDocument();
    expect(screen.getByText("The draft contains no files.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

const NO_TREES = { displays: {}, markup: {}, media: {} };

describe("Site/Home", () => {
  it("lists published items", () => {
    renderPage(Home, { items: { items: [entity(), entity({ id: "e2", title: "Anon", owner: null })], total: 2, limit: 10, offset: 0 }, urls: {}, ...NO_TREES });
    expect(document.title).toBe("");
    expect(screen.getByRole("heading", { level: 1, name: "Test Site" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Hello world" })).toHaveAttribute("href", `/content/${ENTITY_ID}`);
    expect(screen.getByText(/By admin/)).toBeInTheDocument();
  });

  it("shows each item in its summary presentation, with the server's rendered teaser", () => {
    const summary = renderTree({
      presentation: "summary",
      items: [
        {
          kind: "field",
          key: "field:body",
          field: "body",
          label: "Body",
          label_position: "none",
          multiple: false,
          values: [{ kind: "markup", key: `${ENTITY_ID}:body:0:summary300`, field: "body", index: 0, summary: 300 }],
        },
      ],
    });
    renderPage(Home, {
      items: { items: [entity(), entity({ id: "e2", title: "No teaser" })], total: 2, limit: 10, offset: 0 },
      urls: {},
      displays: { [ENTITY_ID]: summary },
      markup: { [`${ENTITY_ID}:body:0:summary300`]: { safe_html: "<p>A <em>teaser</em>…</p>" } },
      media: {},
    });
    const teaser = screen.getByText("teaser");
    expect(teaser.tagName).toBe("EM");
    expect(teaser.closest(".teaser__summary")).not.toBeNull();
    expect(document.querySelectorAll(".teaser__summary")).toHaveLength(1);
    expect(screen.queryByText("Body")).not.toBeInTheDocument();
  });

  it("has an empty state", () => {
    renderPage(Home, { items: { items: [], total: 0, limit: 10, offset: 0 }, urls: {}, ...NO_TREES });
    expect(screen.getByText("Nothing has been published yet.")).toBeInTheDocument();
  });

  it("shows the chosen item without the line under its title", () => {
    renderPage(Home, { subtype: subtype(), entity: entity(), display: renderTree(), byline: false, media: {}, markup: {}, urls: {} });
    expect(screen.getByRole("heading", { level: 1, name: "Hello world" })).toBeInTheDocument();
    expect(screen.queryByText(/By admin/)).not.toBeInTheDocument();
    expect(screen.queryByRole("list", { name: /pagination/i })).not.toBeInTheDocument();
  });
});

const ENTITY_PAGE = { media: {}, markup: {}, urls: {} };

describe("Site/Entity", () => {
  it("renders the entity read-only, as its presentation shows it", () => {
    renderPage(SiteEntity, { subtype: subtype(), entity: entity(), display: renderTree(), ...ENTITY_PAGE });
    expect(document.title).toBe("Hello world");
    expect(screen.getByRole("heading", { level: 1, name: "Hello world" })).toBeInTheDocument();
    expect(screen.getByText(/By admin/)).toBeInTheDocument();
    expect(screen.getByText("Some text")).toBeInTheDocument();
    expect(screen.getByText("Rating:")).toBeInTheDocument();
    // Fields the presentation leaves out are not shown, whatever the item holds.
    expect(screen.queryByText("Tags")).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("renders formatted text only from the server's rendered markup", () => {
    const body = { name: "story", label: "Story", description: "", field_type: "formatted_text", required: false, cardinality: 1, settings: {} };
    const key = `${ENTITY_ID}:story:0:full`;
    renderPage(SiteEntity, {
      subtype: subtype({ fields: [body] }),
      entity: entity({ fields: { story: { value: "<script>x</script><strong>Bold</strong>", format: "basic" } } }),
      display: renderTree({
        items: [{ kind: "field", key: "field:story", field: "story", label: "Story", label_position: "top", multiple: false, values: [{ kind: "markup", key, field: "story", index: 0 }] }],
      }),
      ...ENTITY_PAGE,
      markup: { [key]: { safe_html: "<p><strong>Bold</strong></p>" } },
    });
    expect(screen.getByText("Bold").tagName).toBe("STRONG");
    expect(document.querySelector("script")).toBeNull();
    expect(screen.queryByText(/<script>/)).not.toBeInTheDocument();
  });

  it("omits the owner when unknown", () => {
    renderPage(SiteEntity, { subtype: subtype(), entity: entity({ owner: null }), display: renderTree(), ...ENTITY_PAGE });
    expect(screen.queryByText(/By /)).not.toBeInTheDocument();
  });
});

describe("Error", () => {
  it.each([
    [403, "Access denied"],
    [404, "Page not found"],
    [418, "Something went wrong"],
  ])("shows %i as %s", (status, heading) => {
    renderPage(ErrorPage, { status, message: "Details." });
    expect(screen.getByRole("heading", { level: 1, name: heading })).toBeInTheDocument();
    expect(screen.getByText(`Error ${String(status)}`)).toBeInTheDocument();
    expect(screen.getByText("Details.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Go to the home page" })).toHaveAttribute("href", "/");
  });

  it("shows status 0 (no response at all) without a meaningless error number", () => {
    renderPage(ErrorPage, { status: 0, message: "The server did not answer." });
    expect(screen.getByRole("heading", { level: 1, name: "No response from the server" })).toBeInTheDocument();
    expect(screen.queryByText("Error 0")).not.toBeInTheDocument();
    expect(screen.getByText("The server did not answer.")).toBeInTheDocument();
  });
});

describe("Auth/Login account links", () => {
  it("shows no account links when both are off", () => {
    renderPage(Login, NO_LINKS);
    expect(screen.queryByRole("link", { name: "Create an account" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Forgot your password?" })).not.toBeInTheDocument();
  });

  it("links to sign-up and to password reset when they are on", () => {
    renderPage(Login, { accounts: { registration: true, password_reset: true }, to: null });
    expect(screen.getByRole("link", { name: "Create an account" })).toHaveAttribute("href", "/register");
    expect(screen.getByRole("link", { name: "Forgot your password?" })).toHaveAttribute("href", "/forgot-password");
  });

  it("keeps the page to go on to when creating an account", () => {
    renderPage(Login, { accounts: { registration: true, password_reset: true }, to: "/oauth/authorize?client_id=corlith-hosting" });
    expect(screen.getByRole("link", { name: "Create an account" })).toHaveAttribute(
      "href",
      "/register?to=%2Foauth%2Fauthorize%3Fclient_id%3Dcorlith-hosting",
    );
    expect(screen.getByRole("link", { name: "Forgot your password?" })).toHaveAttribute("href", "/forgot-password");
  });

  it("offers only what is on", () => {
    renderPage(Login, { accounts: { registration: false, password_reset: true }, to: null });
    expect(screen.queryByRole("link", { name: "Create an account" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Forgot your password?" })).toBeInTheDocument();
  });
});

describe("Auth/Register", () => {
  it("posts the address only (no username, no password)", async () => {
    const visits = spyVisits();
    renderPage(Register, {}, { errors: { email: "is not a valid email address" } });
    expect(document.title).toBe("Create an account");
    expect(screen.queryByLabelText(/Password/)).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/Username/)).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /Email/ })).toHaveAccessibleDescription("is not a valid email address");
    // Anybody can type this address; whoever reads its mail is asked, on the link's page.
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: /Email/ }), "alice@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Send the link" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/register", method: "post" });
    expect(sent.data).toEqual({ email: "alice@example.com", to: null });
    expect(screen.getByRole("link", { name: "Back to log in" })).toHaveAttribute("href", "/login");
  });

  it("posts the page to go on to with the address", async () => {
    const visits = spyVisits();
    renderPage(Register, { to: "/oauth/authorize?client_id=corlith-hosting" });
    await userEvent.type(screen.getByRole("textbox", { name: /Email/ }), "alice@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Send the link" }));
    expect(visit(visits).data).toMatchObject({
      email: "alice@example.com",
      to: "/oauth/authorize?client_id=corlith-hosting",
    });
    expect(screen.getByRole("link", { name: "Back to log in" })).toHaveAttribute(
      "href",
      "/login?to=%2Foauth%2Fauthorize%3Fclient_id%3Dcorlith-hosting",
    );
  });
});

describe("Auth/ForgotPassword", () => {
  it("posts the address", async () => {
    const visits = spyVisits();
    renderPage(ForgotPassword, {});
    expect(document.title).toBe("Forgot your password?");
    await userEvent.type(screen.getByRole("textbox", { name: /Email/ }), "alice@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Send the link" }));
    expect(visit(visits)).toMatchObject({ url: "/forgot-password", method: "post", data: { email: "alice@example.com" } });
  });
});

const TOKEN = "0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.0123456789abcdef";

describe("Auth/SignInLink", () => {
  it("uses the link up only when the button is pressed, with the token in the body", async () => {
    const visits = spyVisits();
    renderPage(SignInLink, { token: TOKEN });
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(visit(visits)).toMatchObject({ url: "/sign-in-link", method: "post", data: { token: TOKEN } });
  });

  it("shows the one message for any unusable link, with the way to the password", () => {
    renderPage(SignInLink, { token: TOKEN }, { errors: { token: "is invalid or has expired" } });
    expect(screen.getByRole("alert")).toHaveTextContent("The link is invalid or has expired.");
    expect(screen.getByRole("link", { name: "Log in with your password." })).toHaveAttribute("href", "/login");
    expect(screen.queryByRole("button", { name: "Sign in" })).not.toBeInTheDocument();
  });
});

describe("Auth/Verify and Auth/ResetPassword", () => {
  it("posts the token from the page props in the body, with the chosen username and password", async () => {
    const visits = spyVisits();
    renderPage(Verify, { token: TOKEN }, { errors: { username: "is already taken" } });
    expect(document.title).toBe("Choose your username and password");
    expect(screen.getByRole("textbox", { name: /Username/ })).toHaveAccessibleDescription("is already taken");
    await userEvent.type(screen.getByRole("textbox", { name: /Username/ }), "alice");
    await userEvent.type(screen.getByLabelText(/^New password/), "correct horse battery staple");
    await userEvent.type(screen.getByLabelText(/^Repeat the password/), "correct horse battery staple");
    await userEvent.click(screen.getByRole("button", { name: "Confirm and set password" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/verify",
      method: "post",
      data: { token: TOKEN, username: "alice", password: "correct horse battery staple", password_confirmation: "correct horse battery staple", updates_opt_in: false },
    });
    sent.options.onError?.({});
    await vi_waitForEmpty(screen.getByLabelText(/^New password/));
  });

  it("asks for update emails only when the link's holder ticks the box", async () => {
    const visits = spyVisits();
    renderPage(Verify, { token: TOKEN });
    const box = screen.getByRole("checkbox", { name: "Email me product updates and security updates" });
    expect(box).not.toBeChecked();
    await userEvent.type(screen.getByRole("textbox", { name: /Username/ }), "alice");
    await userEvent.type(screen.getByLabelText(/^New password/), "correct horse battery staple");
    await userEvent.type(screen.getByLabelText(/^Repeat the password/), "correct horse battery staple");
    await userEvent.click(box);
    await userEvent.click(screen.getByRole("button", { name: "Confirm and set password" }));
    expect(visit(visits)).toMatchObject({ url: "/verify", data: { updates_opt_in: true } });
  });

  it("removes the token from the address bar, through the router", async () => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    window.history.replaceState(window.history.state, "", `/reset-password?token=${TOKEN}`);
    renderPage(ResetPassword, { token: TOKEN });
    await waitFor(() => {
      expect(replace).toHaveBeenCalledWith({ url: "/reset-password", preserveState: true, preserveScroll: true });
    });
    window.history.replaceState(window.history.state, "", "/");
    expect(document.title).toBe("Choose a new password");
    expect(screen.getByRole("button", { name: "Change password" })).toBeInTheDocument();
    // A reset asks for no username, and not about update emails.
    expect(screen.queryByRole("textbox", { name: /Username/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  });

  it("shows the one message for any unusable token, with a way to ask again", () => {
    const { unmount } = renderPage(Verify, { token: TOKEN }, { errors: { token: "is invalid or has expired" } });
    expect(screen.getByRole("alert")).toHaveTextContent("The link is invalid or has expired.");
    expect(screen.getByRole("link", { name: "Ask for a new one" })).toHaveAttribute("href", "/register");
    expect(screen.queryByLabelText(/^New password/)).not.toBeInTheDocument();
    unmount();
    renderPage(ResetPassword, { token: "" });
    expect(screen.getByRole("alert")).toHaveTextContent("The link is invalid or has expired.");
    expect(screen.getByRole("link", { name: "Ask for a new one" })).toHaveAttribute("href", "/forgot-password");
  });

  it("keeps the form, with the reason, when the link can be used but not right now", () => {
    renderPage(ResetPassword, { token: TOKEN }, { errors: { token: "has been tried too many times; wait a while and try again" } });
    expect(screen.getByText("This link has been tried too many times; wait a while and try again.")).toBeInTheDocument();
    expect(screen.getByLabelText(/^New password/)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Ask for a new one" })).not.toBeInTheDocument();
  });

  it("keeps the form for a password the policy refuses", () => {
    renderPage(ResetPassword, { token: TOKEN }, { errors: { password: "is too short", password_confirmation: "does not match the password" } });
    expect(screen.getByLabelText(/^New password/)).toHaveAccessibleDescription("is too short");
    expect(screen.getByLabelText(/^Repeat the password/)).toHaveAccessibleDescription("does not match the password");
  });
});

describe("Site/Entity files", () => {
  it("shows the images and files its fields reference", () => {
    const view = fileView();
    const fields = [
      { name: "hero", label: "Hero", description: "", field_type: "image", required: false, cardinality: 1, settings: {} },
    ];
    renderPage(SiteEntity, {
      subtype: subtype({ fields }),
      entity: entity({ fields: { hero: { file_id: view.id, alt: "A mountain" } } }),
      display: renderTree({
        items: [{ kind: "field", key: "field:hero", field: "hero", label: "Hero", label_position: "none", multiple: false, values: [{ kind: "image", file: view.id, alt: "A mountain" }] }],
      }),
      markup: {},
      urls: {},
      media: { [view.id]: view },
    });
    expect(screen.getByRole("img", { name: "A mountain" })).toHaveAttribute("src", view.url);
  });
});
