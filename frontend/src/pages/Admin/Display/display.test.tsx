import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { subtype, field } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { DisplayEntryFormProps, DisplaySetting, DisplayIndexProps, DisplayPresentationProps } from "../../../types/contract";
import DisplayEntryForm from "./EntryForm";
import DisplayIndex from "./Index";
import DisplayPresentation from "./Presentation";

const SUBTYPE = subtype({
  fields: [
    field({ name: "body", label: "Body", field_type: "long_text" }),
    field({ name: "rating", label: "Rating", field_type: "integer" }),
    field({ name: "title_line", label: "Headline", field_type: "text", required: true }),
  ],
});

function presentationProps(overrides: Partial<DisplayPresentationProps> = {}): DisplayPresentationProps {
  return {
    subtype: SUBTYPE,
    document: {
      name: "full",
      label: "Full page",
      components: [
        { field: "body", presenter: "plain", settings: {}, label: "top" },
        { field: "rating", presenter: "number", settings: {}, label: "beside" },
      ],
      hidden: ["title_line"],
      sections: [],
      byline: true,
    },
    customised: false,
    built_in: true,
    presenters: {
      body: [{ name: "plain", label: "Plain text", settings: null }, { name: "code", label: "Raw value", settings: null }],
      rating: [{ name: "number", label: "Number", settings: null }],
      title_line: [{ name: "plain", label: "Plain text", settings: null }],
    },
    image_renditions: [],
    ...overrides,
  };
}

describe("Admin/Display/Index", () => {
  const props: DisplayIndexProps = {
    subtype: SUBTYPE,
    presentations: [
      { name: "full", customised: true },
      { name: "summary", customised: false },
      { name: "card", customised: true },
    ],
    entry_forms: [{ name: "default", customised: false }],
    max_documents: 20,
  };

  it("lists presentations and forms, offering reset for changed built-ins and delete for custom ones", () => {
    renderPage(DisplayIndex, props);
    const presentations = screen.getByRole("table", { name: "Presentations" });
    expect(within(presentations).getByRole("link", { name: "Full" })).toHaveAttribute("href", "/admin/structure/content/article/presentations/full");
    expect(within(presentations).getByRole("button", { name: "Reset the presentation Full" })).toBeInTheDocument();
    expect(within(presentations).getByRole("button", { name: "Delete the presentation Card" })).toBeInTheDocument();
    expect(within(presentations).queryByRole("button", { name: /Summary/ })).not.toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Entry forms" })).toBeInTheDocument();
  });

  it("adds a presentation under a key derived from its label", async () => {
    const visits = spyVisits();
    renderPage(DisplayIndex, props);
    await userEvent.type(screen.getByRole("textbox", { name: /^Name shown/ }), "Teaser card");
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/structure/content/article/presentations/teaser_card", method: "put" });
    expect(sent.data).toEqual({ label: "Teaser card", components: [], hidden: [], sections: [] });
  });
});

describe("Admin/Display/Presentation", () => {
  it("turns the line of type, author and date off, except for summaries, which have none", async () => {
    const visits = spyVisits();
    const { unmount } = renderPage(DisplayPresentation, presentationProps());
    await userEvent.click(screen.getByRole("checkbox", { name: "Show type, author and date" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ byline: false });
    unmount();
    const { document } = presentationProps();
    renderPage(DisplayPresentation, presentationProps({ document: { ...document, name: "summary" } }));
    expect(screen.queryByRole("checkbox", { name: "Show type, author and date" })).not.toBeInTheDocument();
  });

  it("reorders and hides fields with the keyboard and saves the document", async () => {
    const visits = spyVisits();
    renderPage(DisplayPresentation, presentationProps());
    await userEvent.click(screen.getByRole("button", { name: "Move Rating up" }));
    expect(screen.getByText("Rating moved to position 1 of 2.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove Body" }));
    await userEvent.click(screen.getByRole("button", { name: "Show Headline" }));
    await userEvent.selectOptions(screen.getAllByRole("combobox", { name: "Label" })[0]!, "none");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/structure/content/article/presentations/full", method: "put" });
    expect(sent.data).toMatchObject({
      label: "Full page",
      components: [
        { field: "rating", presenter: "number", label: "none" },
        { field: "title_line", presenter: "plain", label: "top" },
      ],
      hidden: ["body"],
    });
  });

  it("shows the server's errors beside the component", () => {
    renderPage(DisplayPresentation, presentationProps(), { errors: { "components.body.settings": "invalid settings: unknown field `template`" } });
    expect(screen.getByText("invalid settings: unknown field `template`")).toBeInTheDocument();
  });
});

describe("Admin/Display/EntryForm", () => {
  const props: DisplayEntryFormProps = {
    subtype: SUBTYPE,
    document: {
      name: "default",
      label: "Default",
      components: [
        { field: "title_line", input: "text_line", settings: {}, required: false, help: "" },
        { field: "body", input: "text_area", settings: {}, required: false, help: "" },
      ],
      hidden: ["rating"],
      sections: [],
    },
    customised: false,
    built_in: true,
    image_renditions: [],
    inputs: {
      title_line: [{ name: "text_line", label: "Text line", control: "text_line", settings: null }],
      body: [{ name: "text_area", label: "Text area", control: "text_area", settings: null }],
      rating: [{ name: "number", label: "Number", control: "number", settings: null }],
    },
  };

  it("keeps required fields required and visible, and tightens others", async () => {
    const visits = spyVisits();
    renderPage(DisplayEntryForm, props);
    const required = screen.getAllByRole("checkbox", { name: "Required in this form" });
    expect(required[0]).toBeChecked();
    expect(required[0]).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Remove Headline" }));
    expect(screen.getByText("Headline is required and cannot be hidden.")).toBeInTheDocument();
    await userEvent.click(required[1]!);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({
      components: [{ field: "title_line" }, { field: "body", required: true }],
      hidden: ["rating"],
    });
  });

  it("changes an input, help, section and settings, and saves them", async () => {
    const visits = spyVisits();
    renderPage(DisplayEntryForm, {
      ...props,
      built_in: false,
      inputs: { ...props.inputs, body: [{ name: "text_area", label: "Text area", control: "text_area", settings: null }, { name: "formatted_editor", label: "Editor", control: "formatted_editor", settings: null }] },
    });
    await userEvent.clear(screen.getByRole("textbox", { name: /^Name shown/ }));
    await userEvent.type(screen.getByRole("textbox", { name: /^Name shown/ }), "Short form");
    await userEvent.type(screen.getByRole("textbox", { name: "New section" }), "Details");
    await userEvent.click(screen.getByRole("button", { name: "Add section" }));
    const body = within(screen.getByRole("group", { name: "Body" }));
    fireEvent.change(body.getByRole("textbox", { name: "Settings of Body (JSON)" }), { target: { value: '{"rows": 3}' } });
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Edited with" }), "formatted_editor");
    expect(body.getByRole("textbox", { name: "Settings of Body (JSON)" })).toHaveValue("{}");
    await userEvent.type(body.getByRole("textbox", { name: "Help text" }), "Say it all");
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Section" }), "details");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({
      label: "Short form",
      sections: [{ name: "details", label: "Details" }],
      components: [{ field: "title_line" }, { field: "body", input: "formatted_editor", settings: {}, help: "Say it all", section: "details" }],
    });
    // Removing the section puts its fields back at the top level.
    await userEvent.click(screen.getByRole("button", { name: "Remove section Details" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ sections: [], components: [{ field: "title_line" }, { field: "body", section: null }] });
  });

  it("shows a hidden field again with its first input, and the server's errors", async () => {
    const visits = spyVisits();
    renderPage(DisplayEntryForm, props, { errors: { hidden: "title_line cannot be hidden", "components.body.input": "unknown input" } });
    expect(screen.getByText("title_line cannot be hidden")).toBeInTheDocument();
    expect(screen.getByText("unknown input")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show Rating" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({
      components: [{ field: "title_line" }, { field: "body" }, { field: "rating", input: "number", required: false, section: null }],
      hidden: [],
    });
  });

  it("copes with a field the type no longer has", async () => {
    const visits = spyVisits();
    renderPage(DisplayEntryForm, { ...props, inputs: {}, document: { ...props.document, components: [], hidden: ["gone"] } });
    await userEvent.click(screen.getByRole("button", { name: "Show gone" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ components: [{ field: "gone", input: "json" }], hidden: [] });
  });
});

describe("Admin/Display/Presentation sections and settings", () => {
  it("files a field under a section, changes how it is shown and saves", async () => {
    const visits = spyVisits();
    const { document } = presentationProps();
    renderPage(DisplayPresentation, presentationProps({ built_in: false, document: { ...document, name: "teaser" } }));
    await userEvent.type(screen.getByRole("textbox", { name: /^Name shown/ }), "!");
    await userEvent.type(screen.getByRole("textbox", { name: "New section" }), "Facts");
    await userEvent.click(screen.getByRole("button", { name: "Add section" }));
    const body = within(screen.getByRole("group", { name: "Body" }));
    fireEvent.change(body.getByRole("textbox", { name: "Settings of Body (JSON)" }), { target: { value: '{"length": 3}' } });
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Shown as" }), "code");
    expect(body.getByRole("textbox", { name: "Settings of Body (JSON)" })).toHaveValue("{}");
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Section" }), "facts");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({
      label: "Full page!",
      sections: [{ name: "facts", label: "Facts" }],
      components: [{ field: "body", presenter: "code", settings: {}, section: "facts" }, { field: "rating" }],
    });
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Section" }), "");
    await userEvent.selectOptions(body.getByRole("combobox", { name: "Section" }), "facts");
    await userEvent.click(screen.getByRole("button", { name: "Remove section Facts" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ sections: [], components: [{ field: "body", section: null }, { field: "rating" }] });
  });

  it("offers the renditions an image can be shown in, and shows a hidden field again plainly", async () => {
    const visits = spyVisits();
    const { document } = presentationProps();
    renderPage(DisplayPresentation, presentationProps({
      image_renditions: ["thumb", "wide"],
      presenters: { body: [{ name: "image", label: "Image", settings: [{ name: "rendition", label: "Image size", help: "A rendition.", kind: "image_rendition" }] }] },
      document: { ...document, components: [{ field: "body", presenter: "image", settings: {}, label: "top" }], hidden: ["rating"] },
    }));
    const size = screen.getByRole("combobox", { name: "Image size" });
    expect(within(size).getAllByRole("option").map((option) => option.textContent)).toEqual(["The original", "thumb", "wide"]);
    await userEvent.selectOptions(size, "wide");
    await userEvent.click(screen.getByRole("button", { name: "Show Rating" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ components: [{ field: "body", settings: { rendition: "wide" } }, { field: "rating", presenter: "code", label: "top", section: null }], hidden: [] });
    await userEvent.selectOptions(size, "");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ components: [{ field: "body", settings: {} }, { field: "rating" }] });
  });

  it("gives each described setting a field, and stores only what was chosen", async () => {
    const visits = spyVisits();
    const { document } = presentationProps();
    const described: DisplaySetting[] = [
      { name: "decimals", label: "Decimal places", help: "Empty: as many.", kind: "integer", min: 0, max: 10, default: null },
      { name: "thousands", label: "Group thousands", help: "1,000.", kind: "boolean", default: true },
      { name: "prefix", label: "Text before", help: "A sign.", kind: "text", max: 16, default: "" },
      { name: "style", label: "Style", help: "How.", kind: "choice", default: "b", choices: [{ value: "a", label: "First" }, { value: "b", label: "Second" }] },
    ];
    renderPage(DisplayPresentation, presentationProps({
      presenters: { rating: [{ name: "number", label: "Number", settings: described }] },
      document: { ...document, components: [{ field: "rating", presenter: "number", settings: {}, label: "top" }], hidden: [] },
    }));
    const group = within(screen.getByRole("group", { name: "Settings of Rating" }));
    const decimals = group.getByRole("spinbutton", { name: "Decimal places" });
    expect(decimals).toHaveAttribute("min", "0");
    expect(decimals).toHaveAttribute("max", "10");
    expect(decimals).toHaveAccessibleDescription("Empty: as many.");
    expect(group.getByRole("combobox", { name: "Style" })).toHaveValue("b");
    expect(group.getByRole("checkbox", { name: "Group thousands" })).toBeChecked();
    await userEvent.type(decimals, "2");
    await userEvent.click(group.getByRole("checkbox", { name: "Group thousands" }));
    await userEvent.type(group.getByRole("textbox", { name: "Text before" }), "$");
    await userEvent.selectOptions(group.getByRole("combobox", { name: "Style" }), "a");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ components: [{ settings: { decimals: 2, thousands: false, prefix: "$", style: "a" } }] });
    await userEvent.clear(decimals);
    await userEvent.click(group.getByRole("checkbox", { name: "Group thousands" }));
    await userEvent.clear(group.getByRole("textbox", { name: "Text before" }));
    await userEvent.selectOptions(group.getByRole("combobox", { name: "Style" }), "b");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect((visit(visits).data as { components: { settings: unknown }[] }).components[0]?.settings).toEqual({});
  });
});
