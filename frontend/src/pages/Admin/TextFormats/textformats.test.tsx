import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { TextFormatConfig, TextFormatsFormProps, TextFormatsIndexProps } from "../../../types/contract";
import TextFormatsForm from "./Form";
import TextFormatsIndex from "./Index";

const LIMITS = { max_input_bytes: 524288, max_output_bytes: 2097152, max_depth: 48, max_elements: 20000 };

function format(overrides: Partial<TextFormatConfig> = {}): TextFormatConfig {
  return {
    name: "basic",
    label: "Basic HTML",
    version: 1,
    filters: [{ filter: "line_breaks" }, { filter: "auto_link" }],
    policy: {
      elements: { p: [], a: ["href"], ol: ["start"] },
      global_attributes: ["title"],
      url_schemes: ["http", "https"],
      classes: {},
      links: { nofollow: true, allow_target_blank: false, allow_relative: true },
      heading_ids: false,
      id_prefix: "text-",
      images: { hosts: [], max_dimension: 2000 },
    },
    limits: LIMITS,
    trusted_only: false,
    ...overrides,
  };
}

function formProps(overrides: Partial<TextFormatsFormProps> = {}): TextFormatsFormProps {
  return {
    format: format(),
    restricted: false,
    permission: { id: "text.format.basic.use", title: "Use the Basic HTML format", declared_title: "Use the Basic HTML format" },
    roles: [
      { name: "anonymous", label: "Anonymous", is_admin: false, granted: false, unavailable: null },
      { name: "authenticated", label: "Authenticated", is_admin: false, granted: true, unavailable: null },
      { name: "editor", label: "Editor", is_admin: false, granted: false, unavailable: null },
      { name: "administrator", label: "Administrator", is_admin: true, granted: true, unavailable: null },
    ],
    universe: {
      elements: [
        { name: "a", attributes: ["href"] },
        { name: "img", attributes: ["src", "alt"] },
        { name: "ol", attributes: ["start", "reversed"] },
        { name: "p", attributes: [] },
      ],
      global_attributes: ["title", "lang"],
      url_schemes: ["http", "https", "mailto"],
      filters: ["escape_text", "line_breaks", "markdown", "auto_link", "heading_ids"],
      image_hosts: ["img.example.org"],
      max_image_dimension: 10000,
      limits_ceiling: { max_input_bytes: 8388608, max_output_bytes: 33554432, max_depth: 256, max_elements: 500000 },
    },
    can_loosen: true,
    confirm_restricted_roles: ["authenticated"],
    ...overrides,
  };
}

describe("Admin/TextFormats/Index", () => {
  it("lists every format with what it keeps and who may use it", () => {
    const props: TextFormatsIndexProps = {
      formats: [
        { name: "basic", label: "Basic HTML", version: 2, restricted: false, trusted_only: false, filters: [{ filter: "line_breaks" }], elements: 16, roles: ["authenticated"] },
        { name: "rich", label: "Rich HTML", version: 1, restricted: true, trusted_only: false, filters: [], elements: 1, roles: [] },
      ],
    };
    renderPage(TextFormatsIndex, props);
    expect(document.title).toBe("Text formats");
    expect(screen.getByRole("link", { name: "Basic HTML" })).toHaveAttribute("href", "/admin/text-formats/basic");
    const rich = screen.getByRole("row", { name: /Rich HTML/ });
    expect(within(rich).getByText("More than basic HTML")).toBeInTheDocument();
    expect(within(rich).getByText("Administrators only")).toBeInTheDocument();
    expect(within(rich).getByText("None")).toBeInTheDocument();
    expect(within(rich).getByText(/1 element\b/)).toBeInTheDocument();
    expect(screen.getByRole("row", { name: /Basic HTML/ })).toHaveTextContent("authenticated");
  });
});

describe("Admin/TextFormats/Form", () => {
  it("edits the format within the offered markup and saves it", async () => {
    const visits = spyVisits();
    renderPage(TextFormatsForm, formProps());
    expect(document.title).toBe("Basic HTML");
    const label = screen.getByRole("textbox", { name: /Name shown to authors/ });
    await userEvent.clear(label);
    await userEvent.type(label, "Simple");
    await userEvent.click(screen.getByRole("checkbox", { name: "Meant for trusted roles only" }));
    // Filters: Markdown added in its place, with its raw HTML option; auto links removed.
    await userEvent.click(screen.getByRole("checkbox", { name: "Markdown" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "HTML written inside Markdown" }), "sanitise");
    await userEvent.click(screen.getByRole("checkbox", { name: /Links for bare web/ }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Escape all markup (plain text)" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Escape all markup (plain text)" }));
    // Elements and attributes.
    await userEvent.click(screen.getByRole("checkbox", { name: "<img>" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "alt on <img>" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "start on <ol>" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "<p>" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "lang" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "http: addresses" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Addresses on this site (relative addresses)" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Tell search engines not to follow links to other sites" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Links may open a new window" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Keep anchors on headings" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Images from https://img.example.org" }));
    fireEvent.change(screen.getByRole("spinbutton", { name: /Largest image width/ }), { target: { value: "800" } });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Deepest nesting of elements" }), { target: { value: "20" } });
    await userEvent.click(screen.getByRole("button", { name: "Save format" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/text-formats/basic", method: "put" });
    expect(sent.data).toEqual({
      label: "Simple",
      trusted_only: true,
      filters: [
        { filter: "line_breaks" },
        { filter: "markdown", raw_html: "sanitise", tables: true, strikethrough: true },
      ],
      policy: {
        elements: { a: ["href"], ol: [], img: ["alt"] },
        global_attributes: ["title", "lang"],
        url_schemes: ["https"],
        classes: {},
        links: { nofollow: false, allow_target_blank: true, allow_relative: false },
        heading_ids: true,
        id_prefix: "text-",
        images: { hosts: ["img.example.org"], max_dimension: 800 },
      },
      limits: { ...LIMITS, max_depth: 20 },
    });
  });

  it("explains restricted formats and limited administrators, and shows errors", () => {
    renderPage(
      TextFormatsForm,
      formProps({ restricted: true, can_loosen: false, universe: { ...formProps().universe, image_hosts: [] } }),
      { errors: { format: "element `script` cannot be allowed" } },
    );
    expect(screen.getByText("This format keeps more than basic HTML")).toBeInTheDocument();
    expect(screen.getByText("You can make this format stricter")).toBeInTheDocument();
    expect(screen.getByText("element `script` cannot be allowed")).toBeInTheDocument();
    expect(screen.getByText(/Images come only from this site/)).toBeInTheDocument();
  });

  it("names the permission it grants, by key and by declared title when retitled (H6)", () => {
    renderPage(
      TextFormatsForm,
      formProps({
        permission: { id: "text.format.basic.use", title: "Anything goes", declared_title: "Use the Basic HTML format" },
      }),
    );
    const who = screen.getByRole("form", { name: "Who may use this format" });
    expect(within(who).getByText("text.format.basic.use")).toBeInTheDocument();
    expect(within(who).getByText("Declared as “Use the Basic HTML format”")).toBeInTheDocument();
  });

  it("saves who may use it, asking to confirm every signed-in user for a restricted format", async () => {
    const visits = spyVisits();
    renderPage(
      TextFormatsForm,
      formProps({
        restricted: true,
        roles: [
          { name: "anonymous", label: "Anonymous", is_admin: false, granted: false, unavailable: "Restricted permissions cannot be granted to visitors who are not signed in." },
          { name: "authenticated", label: "Authenticated", is_admin: false, granted: false, unavailable: null },
          { name: "editor", label: "Editor", is_admin: false, granted: true, unavailable: null },
          { name: "administrator", label: "Administrator", is_admin: true, granted: true, unavailable: null },
        ],
      }),
    );
    expect(screen.getByRole("checkbox", { name: "Anonymous" })).toBeDisabled();
    expect(screen.getByRole("checkbox", { name: "Administrator" })).toBeChecked();
    await userEvent.click(screen.getByRole("checkbox", { name: "Editor" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Authenticated" }));
    await userEvent.click(screen.getByRole("button", { name: "Save who may use it" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("checkbox", { name: /every signed-in user will be able/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save who may use it" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/text-formats/basic/roles", method: "put" });
    expect(sent.data).toEqual({ roles: ["authenticated"], confirm_restricted: true });
  });

  it("shows grant errors from the server", () => {
    renderPage(TextFormatsForm, formProps(), {
      errors: { "grants.editor": "Only administrators can grant restricted permissions.", confirm_restricted: "Confirm it." },
    });
    expect(screen.getByText("Only administrators can grant restricted permissions.")).toBeInTheDocument();
    expect(screen.getByText("Confirm it.")).toBeInTheDocument();
  });
});
