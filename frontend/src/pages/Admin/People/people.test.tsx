import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ADMIN, renderPage, spyVisits, visit } from "../../../test/harness";
import type { PermissionsProps, RoleRow, UserSummary } from "../../../types/contract";
import PeopleForm from "./Form";
import PeopleIndex from "./Index";
import Permissions from "./Permissions";
import RoleForm from "./RoleForm";
import Roles from "./Roles";

const users: UserSummary[] = [
  { id: ADMIN.user?.id ?? "", username: "admin", email: "admin@example.com", status: "active", roles: ["administrator"], last_login_at: "2026-01-01T00:00:00Z" },
  { id: "u2", username: "bob", email: "bob@example.com", status: "blocked", roles: [], last_login_at: null, card: "/cards/c2" },
  { id: "u3", username: "newbie", email: "newbie@example.com", status: "pending", roles: [], last_login_at: null },
];

const bob = { id: "u2", username: "bob", email: "bob@example.com", status: "active" as const, roles: [], two_step_enrolled: true, two_step_required: false, lent_roles: [] };
const NO_CODE = { second_step: false, enrolment_code: null };

describe("Admin/People/Index", () => {
  it("lists users, hides self-delete and deletes others after confirmation", async () => {
    const visits = spyVisits();
    renderPage(PeopleIndex, { users: { items: users, total: 2, limit: 20, offset: 0 }, filters: { q: "" }, registration_open: false });
    expect(document.title).toBe("People");
    expect(screen.getByRole("link", { name: "bob" })).toHaveAttribute("href", "/admin/people/u2/edit");
    expect(screen.getByText("Blocked")).toBeInTheDocument();
    // The card of an account that has one, for whoever reads the list.
    expect(screen.getByRole("link", { name: "View card of bob" })).toHaveAttribute("href", "/cards/c2");
    expect(screen.queryByRole("link", { name: "View card of admin" })).not.toBeInTheDocument();
    expect(screen.getByText("Pending")).toBeInTheDocument();
    expect(screen.getAllByText("Never")).toHaveLength(2);
    expect(screen.getByRole("link", { name: "Add user" })).toHaveAttribute("href", "/admin/people/new");
    expect(screen.getByRole("link", { name: "Permissions" })).toHaveAttribute("href", "/admin/people/permissions");
    expect(screen.getByRole("link", { name: "Roles" })).toHaveAttribute("href", "/admin/people/roles");
    expect(screen.queryByRole("button", { name: "Delete admin" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete bob" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/u2", method: "delete" });
  });

  it("offers to send a pending sign-up a new link only while sign-up is open", async () => {
    const visits = spyVisits();
    const page = { users: { items: users, total: 3, limit: 20, offset: 0 }, filters: { q: "" } };
    const { unmount } = renderPage(PeopleIndex, { ...page, registration_open: false });
    expect(screen.getByText("waiting for the address to be confirmed")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Resend link to newbie@example.com" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Delete newbie" })).toBeInTheDocument();
    unmount();
    renderPage(PeopleIndex, { ...page, registration_open: true });
    expect(screen.queryByRole("button", { name: "Resend link to bob@example.com" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Resend link to newbie@example.com" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/u3/resend-verification", method: "post" });
  });

  it("searches and resets", async () => {
    const visits = spyVisits();
    renderPage(PeopleIndex, { users: { items: [], total: 0, limit: 20, offset: 0 }, filters: { q: "zed" }, registration_open: false });
    expect(screen.getByText("No users match this search.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/people");
    const search = screen.getByRole("searchbox", { name: "Username or email" });
    await userEvent.clear(search);
    await userEvent.type(search, "bo");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people?q=bo", method: "get" });
  });

  it("shows the empty state without a search", () => {
    renderPage(PeopleIndex, { users: { items: [], total: 0, limit: 20, offset: 0 }, filters: { q: "" }, registration_open: false });
    expect(screen.getByText("No users yet.")).toBeInTheDocument();
  });
});

const roles = [
  { name: "editor", label: "Editor" },
  { name: "reviewer", label: "Reviewer" },
];

describe("Admin/People/Form", () => {
  it("creates a user with roles and password", async () => {
    const visits = spyVisits();
    renderPage(PeopleForm, { user: null, roles, can_reset_two_step: false, ...NO_CODE });
    expect(document.title).toBe("Add user");
    await userEvent.type(screen.getByRole("textbox", { name: /Username/ }), "carol");
    await userEvent.type(screen.getByRole("textbox", { name: /Email/ }), "carol@example.com");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: /Status/ }), "blocked");
    await userEvent.click(screen.getByRole("checkbox", { name: "Editor" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Reviewer" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Reviewer" }));
    expect(screen.getByLabelText(/^Password/)).toBeRequired();
    fireEvent.change(screen.getByLabelText(/^Password/), { target: { value: "s3cret-pass" } });
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/people",
      method: "post",
      data: { username: "carol", email: "carol@example.com", status: "blocked", roles: ["editor"], password: "s3cret-pass" },
    });
  });

  it("edits without sending an empty password", async () => {
    const visits = spyVisits();
    renderPage(
      PeopleForm,
      { user: { id: "u2", username: "bob", email: "bob@example.com", status: "active", roles: ["editor"], two_step_enrolled: false, two_step_required: false, lent_roles: [{ user_id: "u2", role: "member", given_by: "plugin:shop", ends_at: "2030-01-01T00:00:00Z" }] }, roles, can_reset_two_step: false, ...NO_CODE },
      { errors: { email: "Already used." } },
    );
    expect(document.title).toBe("Edit bob");
    expect(screen.getByRole("checkbox", { name: "Editor" })).toBeChecked();
    expect(screen.getByRole("textbox", { name: /Email/ })).toHaveAccessibleDescription("Already used.");
    expect(screen.getByLabelText(/New password/)).not.toBeRequired();
    expect(screen.getByText(/member, by shop, until/)).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: /Status/ }), "active");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/people/u2", method: "put" });
    expect(sent.data).toEqual({ username: "bob", email: "bob@example.com", status: "active", roles: ["editor"] });
  });
});

describe("Admin/People/Form two-step sign-in", () => {
  it("shows nothing about two-step sign-in on a new user", () => {
    renderPage(PeopleForm, { user: null, roles, can_reset_two_step: true, ...NO_CODE });
    expect(screen.queryByText(/Two-step sign-in/)).not.toBeInTheDocument();
  });

  it("shows the status without a reset for an account with no authenticator or without the right", () => {
    const { unmount } = renderPage(PeopleForm, { user: { ...bob, two_step_enrolled: false }, roles, can_reset_two_step: true, ...NO_CODE });
    expect(screen.getByText("off")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reset two-step sign-in" })).not.toBeInTheDocument();
    unmount();
    renderPage(PeopleForm, { user: bob, roles, can_reset_two_step: false, ...NO_CODE });
    expect(screen.getByText("on")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reset two-step sign-in" })).not.toBeInTheDocument();
  });

  it("resets after the acting user's own password, and clears it afterwards", async () => {
    const visits = spyVisits();
    renderPage(PeopleForm, { user: bob, roles, can_reset_two_step: true, ...NO_CODE }, { errors: { password: "That password is not right." } });
    await userEvent.click(screen.getByRole("button", { name: "Reset two-step sign-in" }));
    const dialog = screen.getByRole("dialog", { name: "Reset two-step sign-in for bob?" });
    const reset = within(dialog).getByRole("button", { name: "Reset" });
    expect(reset).toBeDisabled();
    const password = within(dialog).getByLabelText(/Your current password/);
    expect(password).toHaveAccessibleDescription("That password is not right.");
    await userEvent.type(password, "my password");
    await userEvent.click(reset);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/people/u2/two-step/reset", method: "post", data: { password: "my password" } });
    await act(async () => {
      sent.options.onSuccess?.({} as never);
      sent.options.onFinish?.({} as never);
      await Promise.resolve();
    });
    expect(password).toHaveValue("");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("cancelling the reset sends nothing and forgets the password", async () => {
    const visits = spyVisits();
    renderPage(PeopleForm, { user: bob, roles, can_reset_two_step: true, ...NO_CODE });
    await userEvent.click(screen.getByRole("button", { name: "Reset two-step sign-in" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/Your current password/), "typed");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Reset two-step sign-in" }));
    expect(within(screen.getByRole("dialog")).getByLabelText(/Your current password/)).toHaveValue("");
  });
});

describe("Admin/People/Form enrolment code", () => {
  const required = { ...bob, two_step_enrolled: false, two_step_required: true };
  const button = () => screen.queryByRole("button", { name: "Make an enrolment code" });

  it("is offered only for an active account that must still set up an authenticator, with the right", () => {
    const shown = (user: Omit<typeof required, "status"> & { status: "active" | "blocked" }, can_reset_two_step = true) => {
      const { unmount } = renderPage(PeopleForm, { user, roles, can_reset_two_step, ...NO_CODE });
      const there = button() !== null;
      unmount();
      return there;
    };
    expect(shown(required)).toBe(true);
    expect(shown(required, false)).toBe(false);
    expect(shown({ ...required, two_step_required: false })).toBe(false);
    expect(shown({ ...required, two_step_enrolled: true })).toBe(false);
    expect(shown({ ...required, status: "blocked" })).toBe(false);
  });

  it("asks for the acting user's password and their code", async () => {
    const visits = spyVisits();
    renderPage(PeopleForm, { user: required, roles, can_reset_two_step: true, second_step: true, enrolment_code: null });
    await userEvent.click(screen.getByRole("button", { name: "Make an enrolment code" }));
    const dialog = screen.getByRole("dialog", { name: "Make an enrolment code for bob?" });
    const make = within(dialog).getByRole("button", { name: "Make the code" });
    await userEvent.type(within(dialog).getByLabelText(/Your current password/), "pw");
    expect(make).toBeDisabled();
    await userEvent.type(within(dialog).getByLabelText(/Code from your authenticator app/), "123456");
    await userEvent.click(make);
    expect(visit(visits)).toMatchObject({ url: "/admin/people/u2/two-step/enrolment-code", method: "post", data: { password: "pw", otp: "123456" } });
  });

  it("shows the code in the answer that made it", () => {
    renderPage(PeopleForm, { user: required, roles, can_reset_two_step: true, second_step: false, enrolment_code: "AAAA-BBBB-CCCC-DDDD" });
    expect(screen.getByText("AAAA-BBBB-CCCC-DDDD")).toBeInTheDocument();
    expect(screen.getByText(/shown only this once/)).toBeInTheDocument();
  });
});

describe("Admin/People/RoleForm two-step requirement", () => {
  it("sends the requirement when it is ticked", async () => {
    const visits = spyVisits();
    renderPage(RoleForm, {
      role: { name: "editor", label: "Editor", position: 0, is_admin: false, locked: false, two_step_required: false },
      can_set_admin: true,
    });
    const box = screen.getByRole("checkbox", { name: "Require two-step sign-in" });
    expect(box).toBeEnabled();
    expect(box).toHaveAccessibleDescription(/Members must sign in with an authenticator app as well as their password/);
    await userEvent.click(box);
    await userEvent.click(screen.getByRole("button", { name: "Save role" }));
    expect(visit(visits).data).toEqual({ label: "Editor", position: 0, is_admin: false, two_step_required: true });
  });

  it("is off, disabled and left out for the anonymous role", async () => {
    const visits = spyVisits();
    renderPage(RoleForm, {
      role: { name: "anonymous", label: "Anonymous", position: 0, is_admin: false, locked: true, two_step_required: false },
      can_set_admin: true,
    });
    const box = screen.getByRole("checkbox", { name: "Require two-step sign-in" });
    expect(box).toBeDisabled();
    expect(box).not.toBeChecked();
    await userEvent.click(screen.getByRole("button", { name: "Save role" }));
    expect(visit(visits).data).toEqual({ label: "Anonymous", position: 0, is_admin: false });
  });

  it("shows an error from the server", () => {
    renderPage(RoleForm, { role: null, can_set_admin: true }, { errors: { two_step_required: "Only administrators can change this." } });
    expect(screen.getByRole("checkbox", { name: "Require two-step sign-in" })).toHaveAccessibleDescription(/Only administrators/);
  });
});

describe("Admin/People/Permissions", () => {
  const props: PermissionsProps = {
    roles: [
      { name: "administrator", label: "Administrator", is_admin: true },
      { name: "editor", label: "Editor", is_admin: false },
      { name: "anonymous", label: "Anonymous", is_admin: false },
      { name: "authenticated", label: "Authenticated", is_admin: false },
    ],
    permissions: [
      {
        id: "content.article.create",
        title: "Create articles",
        declared_title: "Create articles",
        description: "",
        restricted: false,
        provider: "content",
        unavailable: {},
      },
      {
        id: "admin.plugins",
        title: "Administer plugins",
        declared_title: "Administer plugins",
        description: "Install and enable plugins.",
        restricted: true,
        provider: "plugins",
        unavailable: { anonymous: "Restricted permissions cannot be granted to visitors who are not signed in." },
      },
    ],
    grants: { editor: ["content.article.create"] },
    confirm_restricted_roles: ["authenticated"],
  };

  it("shows each permission's key, and the title it was declared with when another is shown", () => {
    const retitled = props.permissions.map((permission) =>
      permission.id === "admin.plugins" ? { ...permission, title: "View public pages" } : permission,
    );
    renderPage(Permissions, { ...props, permissions: retitled });
    expect(screen.getByText("admin.plugins")).toBeInTheDocument();
    expect(screen.getByText("content.article.create")).toBeInTheDocument();
    expect(screen.getByText("Declared as “Administer plugins”")).toBeInTheDocument();
    expect(screen.queryByText("Declared as “Create articles”")).not.toBeInTheDocument();
  });

  it("shows admin roles as granted and read-only and marks restricted permissions", () => {
    renderPage(Permissions, props);
    expect(document.title).toBe("Permissions");
    const adminCell = screen.getByRole("checkbox", { name: "Administrator: Administer plugins" });
    expect(adminCell).toBeChecked();
    expect(adminCell).toBeDisabled();
    expect(screen.getByRole("checkbox", { name: "Editor: Create articles" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Anonymous: Create articles" })).not.toBeChecked();
    expect(screen.getByText("Restricted")).toBeInTheDocument();
    expect(screen.getByRole("rowheader", { name: /Administer plugins/ })).toHaveTextContent("Install and enable plugins.");
    expect(screen.getByRole("rowheader", { name: "plugins" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Roles" })).toHaveAttribute("href", "/admin/people/roles");
  });

  it("shows why a cell cannot be granted", () => {
    renderPage(Permissions, { ...props, grants: { ...props.grants, anonymous: ["admin.plugins"] } });
    const cell = screen.getByRole("checkbox", { name: "Anonymous: Administer plugins" });
    expect(cell).toBeDisabled();
    expect(cell).not.toBeChecked();
    expect(cell).toHaveAccessibleDescription("Restricted permissions cannot be granted to visitors who are not signed in.");
    expect(cell).toHaveAttribute("title", "Restricted permissions cannot be granted to visitors who are not signed in.");
  });

  it("submits changed grants", async () => {
    const visits = spyVisits();
    renderPage(Permissions, props, { errors: { grants: "Unknown permission.", "grants.editor": "Bad grant.", confirm_restricted: "Confirm." } });
    expect(screen.getByText("Unknown permission.")).toBeInTheDocument();
    expect(screen.getByText("Bad grant.")).toBeInTheDocument();
    expect(screen.getByText("Confirm.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: "Editor: Create articles" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Anonymous: Create articles" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Editor: Administer plugins" }));
    await userEvent.click(screen.getByRole("button", { name: "Save permissions" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/people/permissions",
      method: "put",
      data: { grants: { editor: ["admin.plugins"], anonymous: ["content.article.create"] }, confirm_restricted: false },
    });
  });

  it("asks before granting a restricted permission to every signed-in user", async () => {
    const visits = spyVisits();
    renderPage(Permissions, props);
    await userEvent.click(screen.getByRole("checkbox", { name: "Authenticated: Administer plugins" }));
    await userEvent.click(screen.getByRole("button", { name: "Save permissions" }));
    const dialog = within(screen.getByRole("dialog", { name: "Grant restricted permissions to every signed-in user?" }));
    expect(dialog.getByText(/Authenticated: Administer plugins/)).toBeInTheDocument();
    await userEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Save permissions" }));
    await userEvent.click(screen.getByRole("button", { name: "Grant to everyone signed in" }));
    expect(visit(visits)).toMatchObject({
      data: { grants: { editor: ["content.article.create"], authenticated: ["admin.plugins"] }, confirm_restricted: true },
    });
  });
});

describe("Admin/People/Roles", () => {
  const roles: RoleRow[] = [
    { name: "anonymous", label: "Anonymous", position: 0, is_admin: false, locked: true, two_step_required: false },
    { name: "editor", label: "Editor", position: 5, is_admin: false, locked: false, two_step_required: true },
    { name: "administrator", label: "Administrator", position: 10, is_admin: true, locked: true, two_step_required: false },
  ];

  it("lists roles, protects the built-in ones and deletes others after confirmation", async () => {
    const visits = spyVisits();
    renderPage(Roles, { roles, can_set_admin: true });
    expect(document.title).toBe("Roles");
    expect(screen.getByRole("link", { name: "Editor" })).toHaveAttribute("href", "/admin/people/roles/editor/edit");
    expect(screen.getByRole("link", { name: "Add role" })).toHaveAttribute("href", "/admin/people/roles/new");
    expect(screen.getByRole("link", { name: "Permissions" })).toHaveAttribute("href", "/admin/people/permissions");
    expect(screen.getAllByText("Built in")).toHaveLength(2);
    expect(screen.getByText("Administrator", { selector: ".badge" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Delete role Anonymous" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete role Editor" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/roles/editor", method: "delete" });
  });

  it("shows which roles require two-step sign-in", () => {
    renderPage(Roles, { roles, can_set_admin: true });
    const table = screen.getByRole("table", { name: "Roles" });
    expect(within(table).getAllByText("Required")).toHaveLength(1);
    expect(within(screen.getByRole("row", { name: /Editor/ })).getByText("Required")).toBeInTheDocument();
    expect(within(screen.getByRole("row", { name: /Anonymous/ })).getByText("Not required")).toBeInTheDocument();
  });

  it("has an empty state", () => {
    renderPage(Roles, { roles: [], can_set_admin: false });
    expect(screen.getByText("No roles.")).toBeInTheDocument();
  });
});

describe("Admin/People/RoleForm", () => {
  it("creates a role, deriving the key from the label", async () => {
    const visits = spyVisits();
    renderPage(RoleForm, { role: null, can_set_admin: true }, { errors: { name: "is already in use" } });
    expect(document.title).toBe("Add role");
    await userEvent.type(screen.getByRole("textbox", { name: /Label/ }), "Site Editor");
    const name = screen.getByRole("textbox", { name: /^Key/ });
    expect(name).toHaveValue("site_editor");
    expect(name).toHaveAccessibleDescription(/is already in use/);
    fireEvent.change(screen.getByRole("spinbutton", { name: /Position/ }), { target: { value: "3" } });
    await userEvent.click(screen.getByRole("checkbox", { name: "Administrator role" }));
    await userEvent.click(screen.getByRole("button", { name: "Save role" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/people/roles",
      method: "post",
      data: { name: "site_editor", label: "Site Editor", position: 3, is_admin: true, two_step_required: false },
    });
  });

  it("keeps a hand-edited key and treats an empty position as 0", async () => {
    const visits = spyVisits();
    renderPage(RoleForm, { role: null, can_set_admin: false });
    const name = screen.getByRole("textbox", { name: /^Key/ });
    fireEvent.change(name, { target: { value: "custom" } });
    await userEvent.type(screen.getByRole("textbox", { name: /Label/ }), "Other");
    expect(name).toHaveValue("custom");
    fireEvent.change(screen.getByRole("spinbutton", { name: /Position/ }), { target: { value: "" } });
    const admin = screen.getByRole("checkbox", { name: "Administrator role" });
    expect(admin).toBeDisabled();
    expect(admin).toHaveAccessibleDescription("Only administrators can change this.");
    await userEvent.click(screen.getByRole("button", { name: "Save role" }));
    expect(visit(visits).data).toEqual({ name: "custom", label: "Other", position: 0, is_admin: false, two_step_required: false });
  });

  it("edits a built-in role without its key or administrator flag", async () => {
    const visits = spyVisits();
    renderPage(RoleForm, {
      role: { name: "administrator", label: "Administrator", position: 10, is_admin: true, locked: true, two_step_required: false },
      can_set_admin: true,
    });
    expect(document.title).toBe("Edit role Administrator");
    expect(screen.getByRole("textbox", { name: /^Key/ })).toHaveAttribute("readonly");
    const admin = screen.getByRole("checkbox", { name: "Administrator role" });
    expect(admin).toBeDisabled();
    expect(admin).toHaveAccessibleDescription("Built-in roles keep their administrator setting.");
    const label = screen.getByRole("textbox", { name: /Label/ });
    await userEvent.clear(label);
    await userEvent.type(label, "Admins");
    expect(screen.getByRole("textbox", { name: /^Key/ })).toHaveValue("administrator");
    await userEvent.click(screen.getByRole("button", { name: "Save role" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/people/roles/administrator", method: "put" });
    expect(sent.data).toEqual({ label: "Admins", position: 10, is_admin: true, two_step_required: false });
  });

  it("describes the administrator flag for administrators", () => {
    renderPage(RoleForm, { role: { name: "editor", label: "Editor", position: 0, is_admin: false, locked: false, two_step_required: false }, can_set_admin: true });
    expect(screen.getByRole("checkbox", { name: "Administrator role" })).toHaveAccessibleDescription(
      "Holds every permission, including restricted ones.",
    );
  });
});
