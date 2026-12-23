import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { subtype, field } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { DisplayEntryFormProps, DisplayIndexProps, DisplayPresentationProps } from "../../../types/contract";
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
      body: [{ name: "plain", label: "Plain text" }, { name: "code", label: "Raw value" }],
      rating: [{ name: "number", label: "Number" }],
      title_line: [{ name: "plain", label: "Plain text" }],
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
    inputs: {
      title_line: [{ name: "text_line", label: "Text line", control: "text_line" }],
      body: [{ name: "text_area", label: "Text area", control: "text_area" }],
      rating: [{ name: "number", label: "Number", control: "number" }],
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
});
