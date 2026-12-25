import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { router } from "@inertiajs/react";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, ENTITY_ID, entryForm, fileView, FILE_ID, summary, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, userAuth, visit } from "../../../test/harness";
import ContentForm from "./Form";
import ContentIndex from "./Index";
import ContentReferences from "./References";
import ContentRevisions from "./Revisions";
import type { Revision } from "../../../types/contract";

const page = (overrides = {}) => ({
  entity_type: "content",
  subtypes: [subtype(), subtype({ name: "page", label: "Basic page" })],
  items: { items: [summary(), summary({ id: "id-2", title: "Draft", published: false, owner: null, subtype: "unknown" })], total: 2, limit: 20, offset: 0 },
  filters: { subtype: "", status: "", q: "" },
  ...overrides,
});

describe("Admin/Content/Index", () => {
  it("lists content with links, status and add buttons", () => {
    renderPage(ContentIndex, page());
    expect(document.title).toBe("Content");
    expect(screen.getByRole("link", { name: "Add Article" })).toHaveAttribute("href", "/admin/content/content/new/article");
    expect(screen.getByRole("link", { name: "Add Basic page" })).toBeInTheDocument();
    const table = screen.getByRole("table", { name: "Content items" });
    expect(within(table).getByRole("link", { name: "Hello world" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
    expect(within(table).getByText("Article")).toBeInTheDocument();
    expect(within(table).getByText("unknown")).toBeInTheDocument();
    expect(within(table).getByText("Unpublished")).toBeInTheDocument();
    expect(within(table).getByRole("link", { name: "Revisions of Hello world" })).toHaveAttribute(
      "href",
      `/admin/content/content/${ENTITY_ID}/revisions`,
    );
    expect(screen.queryByRole("link", { name: "Reset" })).not.toBeInTheDocument();
  });

  it("hides add buttons without the create permission", () => {
    renderPage(ContentIndex, page(), { auth: userAuth(["content.page.create"]) });
    expect(screen.queryByRole("link", { name: "Add Article" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Add Basic page" })).toBeInTheDocument();
  });

  it("filters with a GET visit", async () => {
    const visits = spyVisits();
    renderPage(ContentIndex, page());
    await userEvent.type(screen.getByRole("searchbox", { name: "Search titles" }), "hello");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Type" }), "article");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Status" }), "published");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/content/content?subtype=article&status=published&q=hello", method: "get" });
  });

  it("searches the indexed text, keeping it in the page links", async () => {
    const visits = spyVisits();
    renderPage(ContentIndex, page({ items: { items: [summary()], total: 50, limit: 20, offset: 0 }, filters: { subtype: "", status: "", q: "", text: "garden" } }));
    const box = screen.getByRole("searchbox", { name: "Search text" });
    expect(box).toHaveValue("garden");
    expect(screen.getByRole("link", { name: "Reset" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/content/content?text=garden&offset=20");
    await userEvent.clear(box);
    await userEvent.type(box, "rakes");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/content/content?text=rakes", method: "get" });
  });

  it("shows a filtered empty state with reset", () => {
    renderPage(ContentIndex, page({ items: { items: [], total: 0, limit: 20, offset: 0 }, filters: { subtype: "page", status: "", q: "" } }));
    expect(screen.getByText("No content matches these filters.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Reset" })).toHaveAttribute("href", "/admin/content/content");
  });

  it("shows the unfiltered empty state", () => {
    renderPage(ContentIndex, page({ items: { items: [], total: 0, limit: 20, offset: 0 } }));
    expect(screen.getByText("No content yet.")).toBeInTheDocument();
  });

  it("deletes after confirmation", async () => {
    const visits = spyVisits();
    renderPage(ContentIndex, page());
    await userEvent.click(screen.getByRole("button", { name: "Delete Hello world" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog", { name: "Delete “Hello world”?" })).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/content/content/${ENTITY_ID}`, method: "delete" });
  });

  it("paginates keeping filters", () => {
    renderPage(ContentIndex, page({ items: { items: [summary()], total: 50, limit: 20, offset: 0 }, filters: { subtype: "article", status: "", q: "" } }));
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/content/content?subtype=article&offset=20");
  });
});

describe("Admin/Content/Form", () => {
  it("creates content from the subtype's field definitions", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, { subtype: subtype(), entity: null, entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules() });
    expect(document.title).toBe("Create Article");
    expect(screen.getByText("News and posts.")).toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "New post");
    fireEvent.change(screen.getByRole("textbox", { name: "Body" }), { target: { value: "Text" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Tags item 1" }), { target: { value: "news" } });
    await userEvent.click(screen.getByRole("button", { name: "Add another Tags" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Featured" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Published" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/content/content/new/article", method: "post" });
    expect(sent.data).toEqual({
      title: "New post",
      published: true,
      fields: { body: "Text", tags: ["news"], featured: true, rating: null },
      entry_form: "default",
      saved_at: null,
    });
  });

  it("offers a first key to whoever may give it and shows the one an item has", async () => {
    const visits = spyVisits();
    const props = { subtype: subtype(), entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules() };
    const adding = renderPage(ContentForm, { ...props, entity: null, item_key: { value: null, may_set: true } }, { errors: { key: "This key is not free." } });
    const field = screen.getByRole("textbox", { name: "Key" });
    expect(field).toHaveAccessibleDescription(/This key is not free\./);
    await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "About");
    await userEvent.type(field, " about ");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ title: "About", key: "about" });
    adding.unmount();

    const editing = renderPage(ContentForm, { ...props, entity: entity(), item_key: { value: "about", may_set: false } });
    expect(screen.getByRole("textbox", { name: "Key" })).toHaveValue("about");
    expect(screen.getByRole("textbox", { name: "Key" })).toHaveAttribute("readonly");
    editing.unmount();

    renderPage(ContentForm, { ...props, entity: entity(), item_key: { value: null, may_set: false } });
    expect(screen.queryByRole("textbox", { name: "Key" })).not.toBeInTheDocument();
  });

  it("edits with the revision id and shows field errors", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, { subtype: subtype(), entity: entity(), entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules() }, { errors: { "fields.rating": "Must be at most 5." } });
    expect(document.title).toBe("Edit Hello world");
    expect(screen.getByRole("link", { name: "Revisions" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/revisions`);
    expect(screen.getByRole("spinbutton", { name: "Rating" })).toHaveAccessibleDescription("Must be at most 5.");
    expect(screen.getByRole("textbox", { name: "Tags item 2" })).toHaveValue("b");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: `/admin/content/content/${ENTITY_ID}`, method: "put" });
    expect(sent.data).toMatchObject({ title: "Hello world", published: true, revision_id: entity().revision_id, fields: { tags: ["a", "b"], rating: 4 } });
  });

  it("shows the files its image fields reference and submits their values", async () => {
    const visits = spyVisits();
    const hero = { name: "hero", label: "Hero", description: "", field_type: "image", required: false, cardinality: 1, settings: {} };
    renderPage(ContentForm, {
      subtype: subtype({ fields: [hero] }),
      entity: entity({ fields: { hero: { file_id: FILE_ID, alt: "A mountain" } } }),
      entry_form: entryForm(subtype({ fields: [hero] })),
      terms: {},
      text_formats: [],
      media: { [FILE_ID]: fileView() },
      upload: uploadRules(),
    });
    expect(screen.getByRole("textbox", { name: "Alternative text" })).toHaveValue("A mountain");
    expect(screen.getByRole("link", { name: "photo.png" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ fields: { hero: { file_id: FILE_ID, alt: "A mountain" } } });
    await userEvent.click(screen.getByRole("button", { name: "Remove file from Hero" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ fields: { hero: null } });
  });

  it("restores old input after a validation failure", () => {
    renderPage(ContentForm, { subtype: subtype(), entity: null, entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules() }, { old: { title: "Typed before", fields: { body: "Kept" } } });
    expect(screen.getByRole("textbox", { name: /^Title/ })).toHaveValue("Typed before");
    expect(screen.getByRole("textbox", { name: "Body" })).toHaveValue("Kept");
  });

  it("explains an edit conflict and offers a reload", async () => {
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    renderPage(ContentForm, { subtype: subtype({ description: "" }), entity: entity(), entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules() }, { errors: { revision_id: "A newer revision exists." } });
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("This content was changed by someone else");
    expect(alert).toHaveTextContent("A newer revision exists.");
    await userEvent.click(within(alert).getByRole("button", { name: "Reload latest version" }));
    expect(reload).toHaveBeenCalled();
  });
});

describe("Admin/Content/Revisions", () => {
  const revisions = [
    { id: "r2", title: "Hello world", author: "admin", message: "Fixed typo", created_at: "2026-01-03T00:00:00Z", current: true },
    { id: "r1", title: "Hello wrld", author: null, message: "", created_at: "2026-01-02T00:00:00Z", current: false },
  ];

  it("lists revisions and reverts after confirmation", async () => {
    const visits = spyVisits();
    renderPage(ContentRevisions, { entity: summary(), revisions });
    expect(document.title).toBe("Revisions of Hello world");
    expect(screen.getByText("Current")).toBeInTheDocument();
    expect(screen.getByText("Fixed typo")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Edit" })).toHaveAttribute("href", `/admin/content/content/${ENTITY_ID}/edit`);
    await userEvent.click(screen.getByRole("button", { name: /^Revert to the revision saved/ }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Revert" }));
    expect(visit(visits)).toMatchObject({ url: `/admin/content/content/${ENTITY_ID}/revisions/r1/revert`, method: "post" });
  });

  /** A revision that is not the current one, made as `by` says. */
  const madeBy = (id: string, by: Revision["by"]): Revision => ({
    id,
    title: "Hello world",
    author: null,
    message: "",
    created_at: "2026-01-02T00:00:00Z",
    current: false,
    by,
  });

  it("says how each revision was made, as the save recorded it", () => {
    const made: Revision[] = [
      madeBy("r4", { kind: "account", front: "agent", tool: "content.update", token: "0190aaaa-0000-7000-8000-000000000001" }),
      madeBy("r3", { kind: "operator", front: "cli", tool: "content.create", token: null }),
      madeBy("r2", { kind: "unattended", front: null, tool: null, token: null }),
      madeBy("r0", { kind: "agent", front: "api", tool: null, token: null, agent: "release-notes" }),
      madeBy("r1", null),
    ];
    renderPage(ContentRevisions, { entity: summary(), revisions: made });
    expect(screen.getByRole("columnheader", { name: "Made by" })).toBeInTheDocument();
    expect(
      screen.getByText(
        "An account, through agent, with the tool content.update, with the API token 0190aaaa-0000-7000-8000-000000000001",
      ),
    ).toBeInTheDocument();
    expect(screen.getByText("The command line's operator, through cli, with the tool content.create")).toBeInTheDocument();
    expect(screen.getByText("An account, with no one present")).toBeInTheDocument();
    expect(screen.getByText("The agent release-notes, for its owner, through api")).toBeInTheDocument();
    expect(screen.getByText("Not recorded (an earlier version)")).toBeInTheDocument();
  });

  it("names every kind of maker", () => {
    const kinds = ["system", "plugin", "visitor", "self_service"] as const;
    renderPage(ContentRevisions, {
      entity: summary(),
      revisions: kinds.map((kind, at) => madeBy(`k${at}`, { kind, front: null, tool: null, token: null })),
    });
    for (const text of ["The system", "A plugin", "A visitor", "A self-service link"]) {
      expect(screen.getByText(text)).toBeInTheDocument();
    }
  });
});

describe("Admin/Content/References", () => {
  const referrer = {
    id: "ref-1",
    entity_type: "content",
    subtype: "note",
    title: "A note",
    field: "about",
    edit_url: "/admin/content/content/ref-1/edit",
  };

  it("lists what references the item, linking only what may be edited", () => {
    renderPage(ContentReferences, {
      entity: summary(),
      referrers: [referrer, { ...referrer, id: "ref-2", title: "Read only", edit_url: null }],
      hidden: 2,
    });
    expect(document.title).toBe(`What references ${summary().title}`);
    expect(screen.getByRole("link", { name: "A note" })).toHaveAttribute("href", "/admin/content/content/ref-1/edit");
    expect(screen.queryByRole("link", { name: "Read only" })).not.toBeInTheDocument();
    expect(screen.getByRole("rowheader", { name: "Read only" })).toBeInTheDocument();
    expect(screen.getAllByText("about")).toHaveLength(2);
    expect(screen.getByRole("note")).toHaveTextContent("2 more items reference it that you do not have access to.");
    expect(screen.getByRole("link", { name: "Back to the list" })).toHaveAttribute("href", "/admin/content/content");
  });

  it("explains when nothing visible is left", () => {
    renderPage(ContentReferences, { entity: summary(), referrers: [], hidden: 1 });
    expect(screen.getByText("None that you can see.")).toBeInTheDocument();
    expect(screen.getByRole("note")).toHaveTextContent("1 more item references it");
    renderPage(ContentReferences, { entity: summary(), referrers: [], hidden: 0 });
    expect(screen.getByText("Nothing references it any more.")).toBeInTheDocument();
  });
});
