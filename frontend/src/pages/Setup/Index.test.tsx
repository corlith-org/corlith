import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ANONYMOUS, renderPage, spyVisits, visit } from "../../test/harness";
import type { SetupProps, SetupStepName } from "../../types/contract";
import SetupIndex from "./Index";

const STEPS: SetupStepName[] = ["language", "database", "site", "mail", "start", "administrator"];

function at(step: SetupProps["step"], answers: object, more: Partial<SetupProps> = {}): SetupProps {
  const now = STEPS.indexOf(step);
  const steps = STEPS.map((name, index) => ({ name, done: index < now }));
  return { steps, busy: false, exposed: false, take_over: false, step, answers, ...more } as SetupProps;
}

const DATABASE = { kind: "sqlite", path: "storage/corlith.db", host: "localhost", port: "", name: "", user: "", has_password: false };
const SITE = {
  name: "",
  address: "http://127.0.0.1:9123",
  insecure: false,
  time_zone: "",
  reached: "direct",
  proxy: "",
  asks: { name: true, address: true, proxy: true },
};

function show(props: SetupProps, errors: Record<string, string> = {}) {
  return renderPage(SetupIndex, props, { auth: ANONYMOUS, errors });
}

describe("Setup/Index", () => {
  it("says which step this is and leads back to those that are done", () => {
    show(at("site", SITE));
    expect(screen.getByRole("heading", { level: 1, name: "Site" })).toBeInTheDocument();
    expect(screen.getByText("Step 3 of 6")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Database" })).toHaveAttribute("href", "/setup?step=database");
    expect(screen.queryByRole("link", { name: "Administrator" })).not.toBeInTheDocument();
    expect(document.querySelector('[aria-current="step"]')).toHaveTextContent("Site");
  });

  it("asks for a server only when the database is on one", async () => {
    const visits = spyVisits();
    show(at("database", DATABASE));
    expect(screen.getByRole("textbox", { name: "File" })).toHaveValue("storage/corlith.db");
    expect(screen.queryByRole("textbox", { name: "Server" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("radio", { name: "PostgreSQL" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Name of the database" }), "site");
    await userEvent.type(screen.getByRole("textbox", { name: "Username" }), "me");
    await userEvent.type(screen.getByLabelText("Password"), "secret");
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(visit(visits)).toMatchObject({
      url: "/setup/database",
      method: "post",
      data: { kind: "postgres", path: "storage/corlith.db", host: "localhost", port: "", name: "site", user: "me", password: "secret" },
    });
  });

  it("puts the keyboard on the first answer with a problem, which is described by it", async () => {
    const visits = spyVisits();
    show(at("database", { ...DATABASE, kind: "mysql" }), { "database.user": "The database server does not accept this username and password." });
    const user = screen.getByRole("textbox", { name: "Username" });
    expect(user).toHaveAccessibleDescription("The database server does not accept this username and password.");
    expect(user).toHaveAttribute("aria-invalid", "true");
    await userEvent.type(screen.getByRole("textbox", { name: "Name of the database" }), "site");
    await userEvent.type(user, "me");
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    act(() => {
      visit(visits).options.onError?.({});
    });
    await waitFor(() => {
      expect(user).toHaveFocus();
    });
  });

  it("suggests this browser's time zone and asks before a site goes without encryption", async () => {
    const visits = spyVisits();
    show(at("site", SITE));
    const own = Intl.DateTimeFormat().resolvedOptions().timeZone;
    expect(screen.getByRole("combobox", { name: "Time zone" })).toHaveValue(own);
    expect(screen.getByRole("checkbox", { name: "Use the site without encryption" })).not.toBeChecked();
    await userEvent.click(screen.getByRole("radio", { name: "Through a proxy" }));
    expect(screen.getByRole("textbox", { name: "Address of the proxy" })).toBeRequired();
    await userEvent.click(screen.getByRole("radio", { name: "Directly" }));
    const address = screen.getByRole("textbox", { name: "Address" });
    await userEvent.clear(address);
    await userEvent.type(address, "https://example.com");
    expect(screen.queryByRole("checkbox", { name: "Use the site without encryption" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: "Name of the site" }), "Harbour");
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(visit(visits).data).toMatchObject({ name: "Harbour", address: "https://example.com", time_zone: own });
  });

  it("does not ask for what the server's environment gives", () => {
    show(at("site", { ...SITE, asks: { name: false, address: false, proxy: false } }));
    expect(screen.queryByRole("textbox", { name: "Address" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: /How do visitors/ })).not.toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Time zone" })).toBeInTheDocument();
  });

  it("leads from the last step to an earlier answer that turned out wrong", () => {
    show(at("administrator", { username: "ada", email: "ada@example.com" }), { "database.kind": "This database is in use already.", form: "Something else." });
    const problem = screen.getByRole("alert");
    expect(problem).toHaveTextContent("This database is in use already.");
    expect(problem).toHaveTextContent("Something else.");
    expect(screen.getAllByRole("link", { name: "Change this answer" })).toHaveLength(1);
    expect(screen.getByLabelText("Password")).toHaveAttribute("autocomplete", "new-password");
    expect(screen.getByRole("textbox", { name: "Username" })).toHaveValue("ada");
  });

  it("warns on a connection others can read", () => {
    show(at("language", { language: "en" }, { exposed: true }));
    expect(screen.getByRole("alert")).toHaveTextContent("This connection is not encrypted");
  });

  it("lets another browser take over when it is asked to", async () => {
    const visits = spyVisits();
    const { unmount } = show(at("language", { language: "en" }));
    await userEvent.click(screen.getByRole("button", { name: "Go on in another browser" }));
    expect(visit(visits)).toMatchObject({ url: "/setup/take-over", method: "post" });
    unmount();
    show(at("language", { language: "en" }, { take_over: true }));
    expect(screen.queryByRole("button", { name: "Go on in another browser" })).not.toBeInTheDocument();
    expect(screen.getByText(/It works for 15 minutes/)).toBeInTheDocument();
  });

  it("waits for a site that is being set up", () => {
    const fetched = vi.spyOn(window, "fetch");
    show(at("administrator", { username: "", email: "" }, { busy: true }));
    expect(screen.getByRole("status")).toHaveTextContent("The site is being set up.");
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(fetched).not.toHaveBeenCalled();
  });
});
