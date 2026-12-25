import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ConfigProps } from "../../../types/contract";
import ConfigIndex from "./Index";

const base: ConfigProps = {
  site_settings: { name: "Old", front_page_subtype: "article", visitor_account_links: true, home_page: "" },
  home_item: null,
  home_listings: [{ name: "blog", label: "Blog" }],
  images: [{ id: "018f0000-0000-7000-8000-000000000001", filename: "icon.png" }],
  export_available: true,
  import_preview: null,
  max_archive_bytes: 4 * 1024 * 1024,
};

const archive = () => new File(["gz"], "configuration.tar.gz", { type: "application/gzip" });

describe("Admin/Config/Index", () => {
  it("chooses what the home page shows", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, base);
    const home = screen.getByRole("combobox", { name: "Home page" });
    expect(home).toHaveValue("list");
    fireEvent.change(home, { target: { value: "listing" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Listing shown on the home page" }), { target: { value: "blog" } });
    await userEvent.click(screen.getByRole("button", { name: "Save configuration" }));
    expect(visit(visits)).toMatchObject({ method: "put", data: { home_page: "listing:blog" } });
  });

  it("saves the site configuration", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, base, { errors: { name: "Required." } });
    expect(document.title).toBe("Configuration");
    const name = screen.getByRole("textbox", { name: /Site name/ });
    expect(name).toHaveAccessibleDescription("Required.");
    await userEvent.clear(name);
    await userEvent.type(name, "New");
    await userEvent.type(screen.getByRole("textbox", { name: "Slogan" }), "Bread daily");
    fireEvent.change(screen.getByRole("textbox", { name: /Front page/ }), { target: { value: "page" } });
    const links = screen.getByRole("checkbox", { name: "Show “Log in” to visitors" });
    expect(links).toBeChecked();
    expect(links).toHaveAccessibleDescription(/\/login still works/);
    await userEvent.click(links);
    const icon = screen.getByRole("combobox", { name: "Icon in the browser tab" });
    expect(icon).toHaveDisplayValue("No icon");
    await userEvent.selectOptions(icon, "icon.png");
    await userEvent.click(screen.getByRole("button", { name: "Save configuration" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/config",
      method: "put",
      data: { name: "New", slogan: "Bread daily", front_page_subtype: "page", home_page: "", visitor_account_links: false, icon: "018f0000-0000-7000-8000-000000000001" },
    });
  });

  it("lets one item be the home page, and the list again", async () => {
    const chosen = { id: "018f0000-0000-7000-8000-000000000002", title: "Welcome", subtype: "page", published: true };
    vi.spyOn(globalThis, "fetch").mockImplementation(() => Promise.resolve(new Response(JSON.stringify({ items: [chosen] }), { headers: { "content-type": "application/json" } })));
    const visits = spyVisits();
    const { unmount } = renderPage(ConfigIndex, base, { errors: { home_page: "is not a published content item" } });
    const home = screen.getByRole("combobox", { name: "Home page" });
    expect(home).toHaveAccessibleDescription(/While the item is not published, the list is shown.*is not a published content item/);
    fireEvent.change(home, { target: { value: "item" } });
    await userEvent.type(screen.getByRole("searchbox", { name: "Item shown on the home page" }), "Wel");
    await userEvent.click(await screen.findByRole("button", { name: /Welcome/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save configuration" }));
    expect(visit(visits).data).toMatchObject({ home_page: `item:${chosen.id}` });
    unmount();
    renderPage(ConfigIndex, { ...base, site_settings: { ...base.site_settings, home_page: "key:page/welcome" }, home_item: chosen.id });
    expect(await screen.findByText("Welcome")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: "Home page" }), { target: { value: "list" } });
    await userEvent.click(screen.getByRole("button", { name: "Save configuration" }));
    expect(visits.mock.calls.at(-1)?.[1]).toMatchObject({ data: { home_page: "" } });
  });

  it("offers the export as a plain download link", () => {
    renderPage(ConfigIndex, base);
    const link = screen.getByRole("link", { name: "Download configuration" });
    expect(link).toHaveAttribute("href", "/admin/config/export");
    expect(link).toHaveAttribute("download");
  });

  it("explains when export and import are unavailable", () => {
    renderPage(ConfigIndex, { ...base, export_available: false });
    expect(screen.queryByRole("link", { name: "Download configuration" })).not.toBeInTheDocument();
    expect(screen.getByText(/not available/)).toBeInTheDocument();
  });

  it("previews an uploaded archive with the current password, keeping the page address", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, base, { errors: { archive: "not a .tar.gz archive" } });
    const input = screen.getByLabelText(/Configuration archive/);
    expect(input).toHaveAccessibleDescription(/at most 4 MB\..*not a \.tar\.gz archive/);
    const preview = screen.getByRole("button", { name: "Preview import" });
    expect(preview).toBeDisabled();
    const file = archive();
    await userEvent.upload(input, file);
    // A preview compares the archive with what is stored: it needs the password too.
    expect(preview).toBeDisabled();
    fireEvent.submit(preview.closest("form")!);
    expect(visits).not.toHaveBeenCalled();
    await userEvent.type(screen.getByLabelText(/Your current password/), "secret");
    expect(preview).toBeEnabled();
    fireEvent.submit(preview.closest("form")!);
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/config/import/preview",
      method: "post",
      data: { archive: file, password: "secret" },
    });
    expect(sent.options).toMatchObject({ forceFormData: true, preserveState: true, preserveUrl: true });
  });

  it("refuses an archive over the limit before sending it", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, { ...base, max_archive_bytes: 1 });
    const input = screen.getByLabelText(/Configuration archive/);
    await userEvent.upload(input, archive());
    await userEvent.type(screen.getByLabelText(/Your current password/), "secret");
    expect(input).toHaveAccessibleDescription(/This file is 2 bytes; the site accepts files up to 1 bytes\./);
    fireEvent.submit(screen.getByRole("button", { name: "Preview import" }).closest("form")!);
    expect(visits).not.toHaveBeenCalled();
  });

  it("applies a previewed import only with the current password", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, base);
    const file = archive();
    await userEvent.upload(screen.getByLabelText(/Configuration archive/), file);
    await userEvent.type(screen.getByLabelText(/Your current password/), "secret");
    fireEvent.submit(screen.getByRole("button", { name: "Preview import" }).closest("form")!);
    const preview = { digest: "abc123", created: ["subtype.content.news"], updated: ["system.site"], deleted: [], warnings: ["content is still written in it"] };
    act(() => {
      visit(visits).options.onSuccess?.({ props: { import_preview: preview } } as never);
    });
    const changes = screen.getByRole("heading", { name: "Changes" }).parentElement!;
    expect(within(changes).getByRole("region", { name: "Created" })).toHaveTextContent("subtype.content.news");
    expect(within(changes).getByRole("region", { name: "Updated" })).toHaveTextContent("system.site");
    expect(within(changes).queryByRole("region", { name: "Deleted" })).not.toBeInTheDocument();
    expect(within(changes).getByRole("region", { name: "Warnings" })).toHaveTextContent("content is still written in it");
    const apply = screen.getByRole("button", { name: "Apply import" });
    // The password given for the preview applies it; without one, nothing is applied.
    await userEvent.clear(screen.getByLabelText(/Your current password/));
    expect(apply).toBeDisabled();
    await userEvent.type(screen.getByLabelText(/Your current password/), "secret");
    await userEvent.click(apply);
    const sent = visit(visits);
    expect(sent).toMatchObject({
      url: "/admin/config/import",
      method: "post",
      data: { archive: file, digest: "abc123", password: "secret" },
    });
    expect(sent.options).toMatchObject({ forceFormData: true, preserveState: true });
    act(() => {
      sent.options.onSuccess?.({ props: {} } as never);
    });
    expect(screen.queryByRole("heading", { name: "Changes" })).not.toBeInTheDocument();
  });

  it("says when a previewed archive changes nothing, and drops the preview for another file", async () => {
    const visits = spyVisits();
    renderPage(ConfigIndex, { ...base, import_preview: { digest: "x", created: ["a"], updated: [], deleted: [], warnings: [] } });
    // A preview prop alone (no file previewed in this page) shows nothing.
    expect(screen.queryByRole("heading", { name: "Changes" })).not.toBeInTheDocument();
    const input = screen.getByLabelText(/Configuration archive/);
    await userEvent.upload(input, archive());
    await userEvent.type(screen.getByLabelText(/Your current password/), "secret");
    fireEvent.submit(screen.getByRole("button", { name: "Preview import" }).closest("form")!);
    act(() => {
      visit(visits).options.onSuccess?.({ props: { import_preview: { digest: "d", created: [], updated: [], deleted: [], warnings: [] } } } as never);
    });
    expect(screen.getByText(/Nothing would change/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Apply import" })).not.toBeInTheDocument();
    await userEvent.upload(input, archive());
    expect(screen.queryByRole("heading", { name: "Changes" })).not.toBeInTheDocument();
    // A page without a preview (e.g. refused) shows none.
    fireEvent.submit(screen.getByRole("button", { name: "Preview import" }).closest("form")!);
    act(() => {
      visit(visits).options.onSuccess?.({ props: { import_preview: null } } as never);
    });
    expect(screen.queryByRole("heading", { name: "Changes" })).not.toBeInTheDocument();
  });
});
