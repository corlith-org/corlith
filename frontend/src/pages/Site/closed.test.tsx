import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../test/harness";
import type { ClosedPart } from "../../types/contract";
import PluginSite from "../Admin/Plugins/Site";
import Pass from "../Auth/Pass";
import Closed from "./Closed";

const PASS = "/login/pass/warden/members?to=/a";

describe("Site/Closed", () => {
  it("shows the item's title and summary, and the ways in", () => {
    renderPage(Closed, {
      message: "For members",
      summary: { title: "A letter", text: "Its start" },
      pass: PASS,
      sign_in: "/login",
    });
    expect(screen.getByRole("heading", { level: 1, name: "A letter" })).toBeInTheDocument();
    expect(screen.getByText("Its start")).toBeInTheDocument();
    expect(screen.getByText("For members")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Enter the password" })).toHaveAttribute("href", PASS);
    expect(screen.getByRole("link", { name: "Sign in" })).toHaveAttribute("href", "/login");
  });

  it("says so when the plugin says nothing", () => {
    renderPage(Closed, { message: null, summary: null, pass: null, sign_in: null });
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("This page is not open to everyone");
    expect(screen.getByText("You cannot see this page at the moment.")).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Enter the password" })).not.toBeInTheDocument();
  });
});

describe("Auth/Pass", () => {
  it("sends the password and where to go on", async () => {
    const visits = spyVisits();
    renderPage(Pass, { action: "/login/pass/warden/members", to: "/a" });
    await userEvent.type(screen.getByLabelText(/^Password of the page/), "sesame{Enter}");
    expect(visit(visits)).toMatchObject({ url: "/login/pass/warden/members", method: "post", data: { password: "sesame", to: "/a" } });
  });
});

describe("Admin/Plugins/Site", () => {
  const part: ClosedPart = {
    plugin: "warden",
    name: "members",
    scope: { path: "/members", subtype: null, item: null, from: null, until: null },
    except: [],
    roles: ["member"],
    kept_out: [],
    unknown_roles: [],
    password: true,
    stay: 30,
    not_found: false,
    private_link: true,
  };

  it("says what stays open, who never passes and for how long", () => {
    const start = { path: "/", subtype: null, item: null };
    const events = { path: null, subtype: "event", item: null };
    renderPage(PluginSite, {
      closed: [
        { ...part, scope: { ...part.scope, path: null }, except: [start, events], kept_out: ["guest"], not_found: true },
        { ...part, name: "b", stay: 0, roles: [] },
        { ...part, name: "c", stay: null, password: false, private_link: false, roles: [] },
      ],
      held: [],
      links: [],
      link: null,
    });
    const closed = within(screen.getByRole("table", { name: "Closed parts" }));
    const what = "The whole site; except the start page; except content of type event; visitors are told there is nothing";
    expect(closed.getByText(what)).toBeInTheDocument();
    expect(closed.getByText(/who then stays let in for 30 days, whoever has a private link; never role guest$/)).toBeInTheDocument();
    expect(closed.getByText(/until the browser closes, a day at most/)).toBeInTheDocument();
    expect(closed.getByText("whoever may open the administration")).toBeInTheDocument();
  });

  it("warns of roles the site does not have", () => {
    const wrong = { ...part, kept_out: ["bannned"], unknown_roles: ["bannned"] };
    renderPage(PluginSite, { closed: [part, { ...wrong, name: "b" }], held: [], links: [], link: null });
    expect(screen.getByText("warden, rule b: this site has no role bannned")).toBeInTheDocument();
    expect(screen.getAllByText(/It keeps nobody out/)).toHaveLength(1);
  });

  it("says what is closed for whom, and makes a private link", async () => {
    const visits = spyVisits();
    renderPage(PluginSite, {
      closed: [part, { ...part, name: "all", scope: { ...part.scope, path: null }, private_link: false }],
      held: [{ plugin: "warden", reason: "version 1.1.0 failed its probation" }],
      links: [{ plugin: "warden", path: "/go/a", target: "https://partner.example/", status: 302 }],
      link: "https://example.com/login/link?key=x",
    });
    const closed = screen.getByRole("table", { name: "Closed parts" });
    expect(within(closed).getByText("/members and below")).toBeInTheDocument();
    expect(within(closed).getByText("The whole site")).toBeInTheDocument();
    expect(screen.getByText("https://example.com/login/link?key=x")).toBeInTheDocument();
    expect(screen.getByText("warden does not run, and what it closed stays closed")).toBeInTheDocument();
    expect(screen.getByText("version 1.1.0 failed its probation")).toBeInTheDocument();
    expect(screen.getByText("https://partner.example/")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Make a link" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/plugins/site/links",
      method: "post",
      data: { plugin: "warden", rule: "members", days: 7 },
    });
  });
});
