import { router } from "@inertiajs/react";
import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, ENTITY_ID, entryForm, field, renderTree, summary, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ContentFormProps } from "../../../types/contract";
import ContentForm from "./Form";
import ContentShow from "./Show";

const STORY = subtype({
  fields: [
    field({ name: "body", label: "Body", field_type: "long_text" }),
    field({ name: "secret", label: "Secret", field_type: "text" }),
    field({ name: "mood", label: "Mood", field_type: "list", settings: { allowed_values: ["calm", "loud"] } }),
    field({ name: "topic", label: "Topic", field_type: "entity_reference", settings: { target_type: "term", target_subtypes: ["topics"] } }),
  ],
});

function props(overrides: Partial<ContentFormProps> = {}): ContentFormProps {
  const offer = entryForm(STORY);
  return {
    subtype: STORY,
    entity: entity({ fields: { body: "Stored", secret: "kept", mood: "calm", topic: "t1" } }),
    entry_form: {
      ...offer,
      name: "quick",
      label: "Quick",
      choices: [{ name: "default" }, { name: "quick" }],
      sections: [{ name: "about", label: "About it" }],
      components: [
        { ...offer.components[0]!, label: "Story", help: "Tell it", required: true, section: "about" },
        { ...offer.components[2]!, control: "radios", input: "radios" },
        { ...offer.components[3]!, control: "term_select", input: "term_select" },
      ],
    },
    terms: { topic: { set: "topics", tree: [{ id: "t1", title: "Rust", published: true, position: 0, children: [] }], can_create: false } },
    text_formats: [],
    media: {},
    upload: uploadRules(),
    ...overrides,
  };
}

describe("Admin/Content/Form with an entry form", () => {
  it("offers only the form's fields, in order, with its texts and controls, and sends only those", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props());
    expect(screen.queryByRole("textbox", { name: "Secret" })).not.toBeInTheDocument();
    const story = screen.getByRole("textbox", { name: /^Story/ });
    expect(story).toBeRequired();
    expect(story).toHaveAccessibleDescription("Tell it");
    expect(screen.getByRole("group", { name: "About it" })).toContainElement(story);
    expect(screen.getByRole("radio", { name: "loud" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Topic" })).toHaveValue("t1");
    await userEvent.click(screen.getByRole("radio", { name: "loud" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: `/admin/content/content/${ENTITY_ID}`, method: "put" });
    expect(sent.data).toMatchObject({ entry_form: "quick", fields: { body: "Stored", mood: "loud", topic: "t1" } });
    expect((sent.data as { fields: Record<string, unknown> }).fields).not.toHaveProperty("secret");
  });

  it("switches to another entry form", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    renderPage(ContentForm, props());
    await userEvent.selectOptions(screen.getByRole("combobox", { name: /^Entry form/ }), "default");
    expect(get).toHaveBeenCalledWith(`/admin/content/content/${ENTITY_ID}/edit`, { form: "default" });
  });
});

describe("Admin/Content/Show", () => {
  it("shows the item as a presentation shows it, with a switch between presentations", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    renderPage(ContentShow, {
      entity: summary(),
      subtype: subtype(),
      presentation: "full",
      presentations: [{ name: "full" }, { name: "summary" }],
      display: renderTree(),
      markup: {},
      urls: {},
      media: {},
      editable: true,
    });
    expect(screen.getByRole("heading", { level: 1, name: "Hello world" })).toBeInTheDocument();
    expect(screen.getByText("Some text")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Edit" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Presentation" }), "summary");
    expect(get).toHaveBeenCalledWith(`/admin/content/content/${ENTITY_ID}`, { presentation: "summary" }, { preserveScroll: true });
  });

  it("says when the presentation shows nothing to the user", () => {
    renderPage(ContentShow, {
      entity: summary(),
      subtype: subtype(),
      presentation: "summary",
      presentations: [{ name: "summary" }],
      display: renderTree({ items: [] }),
      markup: {},
      urls: {},
      media: {},
      editable: false,
    });
    expect(screen.getByText("This presentation shows nothing of this item to you.")).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Edit" })).not.toBeInTheDocument();
  });
});
