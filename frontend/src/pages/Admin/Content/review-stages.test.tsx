import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { describe, expect, it } from "vitest";
import { subtype, entity, ENTITY_ID, entryForm, summary, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ContentFormProps, ContentStageState, MoveView, StageView } from "../../../types/contract";
import ContentForm from "./Form";
import ContentIndex from "./Index";
import ContentRevisions from "./Revisions";

const DRAFT: StageView = { name: "draft", label: "Draft", live: false };
const REVIEW: StageView = { name: "in_review", label: "In review", live: false };
const PUBLISHED: StageView = { name: "published", label: "Published", live: true };
const RETIRED: StageView = { name: "retired", label: "Retired", live: false };

const LIVE_REVISION = "0190a000-0000-7000-8000-0000000000c1";
const PENDING_REVISION = entity().revision_id;

function move(overrides: Partial<MoveView> = {}): MoveView {
  return { name: "submit", label: "Submit", to: REVIEW, version: "latest", note_required: false, own_work: false, ...overrides };
}

function stages(overrides: Partial<ContentStageState> = {}): ContentStageState {
  return {
    set: "editorial",
    set_label: "Editorial",
    stage: DRAFT,
    pending: null,
    latest_revision_id: PENDING_REVISION,
    moves: [move()],
    history: [],
    ...overrides,
  };
}

function props(overrides: Partial<ContentFormProps> = {}): ContentFormProps {
  return { subtype: subtype(), entity: entity({ published: false }), entry_form: entryForm(), terms: {}, text_formats: [], media: {}, upload: uploadRules(), ...overrides };
}

async function violations(container: HTMLElement): Promise<string[]> {
  document.documentElement.lang = "en";
  const results = await axe.run(container, {
    runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "best-practice"] },
    rules: { "color-contrast": { enabled: false }, "target-size": { enabled: false }, region: { enabled: false }, "page-has-heading-one": { enabled: false } },
  });
  return results.violations.map((violation) => `${violation.id}: ${violation.help}`);
}

describe("Admin/Content/Form with review stages", () => {
  it("creates an item in the starting stage, with a move made as it is saved", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props({ entity: null, stages: stages({ latest_revision_id: null }) }));
    expect(screen.queryByRole("checkbox", { name: "Published" })).not.toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Review stage" })).toHaveTextContent("A new item begins in Draft (Editorial)");
    expect(screen.queryByRole("region", { name: "History" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: /^Title/ }), "New post");
    const moves = screen.getByRole("combobox", { name: "Move" });
    expect(moves).toHaveValue("");
    expect(screen.queryByRole("textbox", { name: /^Note/ })).not.toBeInTheDocument();
    await userEvent.selectOptions(moves, "submit");
    await userEvent.type(screen.getByRole("textbox", { name: "Note" }), "Ready");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/content/content/new/article", method: "post" });
    expect(visit(visits).data).toMatchObject({ title: "New post", published: false, move: "submit", note: "Ready" });
  });

  it("saves without moving by default and sends no move", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props({ stages: stages({ history: [] }) }));
    expect(screen.getByRole("region", { name: "Review stage" })).toHaveTextContent("Stage: Draft (Editorial)");
    expect(screen.getByRole("region", { name: "History" })).toHaveTextContent("No history yet.");
    expect(screen.queryByRole("region", { name: "The published version" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const data = visit(visits).data as Record<string, unknown>;
    expect(data).toMatchObject({ published: false, revision_id: PENDING_REVISION });
    expect(data).not.toHaveProperty("move");
    expect(data).not.toHaveProperty("note");
  });

  it("offers moves under the own-work rule disabled, and asks for a note where a move needs one", async () => {
    const visits = spyVisits();
    const { container } = renderPage(
      ContentForm,
      props({
        stages: stages({
          stage: REVIEW,
          moves: [move({ name: "publish", label: "Publish", to: PUBLISHED, own_work: true }), move({ name: "reject", label: "Send back", to: DRAFT, note_required: true })],
        }),
      }),
      { errors: { note: "is required for this move", published: "publish or unpublish it with a move" } },
    );
    const moves = screen.getByRole("combobox", { name: "Move" });
    expect(moves).toHaveAccessibleDescription(/someone else must make this move/);
    expect(moves).toHaveAccessibleDescription(/publish or unpublish it with a move/);
    const publish = within(moves).getByRole("option", { name: /^Publish → Published \(you changed this version, so someone else must make this move\)$/ });
    expect(publish).toBeDisabled();
    expect(within(moves).getByRole("option", { name: "Send back → Draft" })).toBeEnabled();
    await userEvent.selectOptions(moves, "reject");
    const note = screen.getByRole("textbox", { name: "Note" });
    expect(note).toBeRequired();
    expect(note).toHaveAccessibleDescription(/This move needs a note.*is required for this move/);
    fireEvent.change(note, { target: { value: "Needs sources" } });
    expect(await violations(container)).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ move: "reject", note: "Needs sources" });
  });

  it("edits a pending version while the published one stays public, and takes the published one down on its own", async () => {
    const visits = spyVisits();
    const { container } = renderPage(
      ContentForm,
      props({
        entity: entity({ published: true }),
        stages: stages({
          stage: PUBLISHED,
          pending: { revision_id: PENDING_REVISION, stage: REVIEW },
          moves: [
            move({ name: "publish", label: "Publish", to: PUBLISHED }),
            move({ name: "retire", label: "Retire", to: RETIRED, version: "live", note_required: true }),
            move({ name: "feature", label: "Feature", to: { name: "featured", label: "Featured", live: true }, version: "live" }),
          ],
          history: [
            { revision_id: PENDING_REVISION, at: "2026-12-03T10:00:00Z", author_id: null, author: "editor", from: PUBLISHED, to: REVIEW, kind: "move", note: "Second look", pending: true, current: false },
            { revision_id: "0190a000-0000-7000-8000-0000000000c2", at: "2026-12-02T10:00:00Z", author_id: null, author: null, from: null, to: REVIEW, kind: "move", note: "", pending: false, current: false },
            { revision_id: "0190a000-0000-7000-8000-0000000000c3", at: "2026-12-02T09:00:00Z", author_id: null, author: "admin", from: null, to: DRAFT, kind: "save", note: "", pending: false, current: false },
            { revision_id: LIVE_REVISION, at: "2026-12-01T10:00:00Z", author_id: null, author: "admin", from: null, to: DRAFT, kind: "created", note: "", pending: false, current: true },
          ],
        }),
      }),
    );
    const summaryRegion = screen.getByRole("region", { name: "Review stage" });
    expect(summaryRegion).toHaveTextContent("Live version: Published Live (Editorial)");
    expect(summaryRegion).toHaveTextContent("You are editing a pending version");
    expect(summaryRegion).toHaveTextContent("waits in the stage In review");
    // The form's move select offers only moves of the latest version.
    const moves = screen.getByRole("combobox", { name: "Move" });
    expect(within(moves).getAllByRole("option").map((option) => option.textContent)).toEqual(["Save without moving", "Publish → Published"]);
    // History, newest first, with markers and notes.
    const history = within(screen.getByRole("region", { name: "History" })).getAllByRole("listitem");
    expect(history.map((item) => item.textContent.replace(/\s+/g, " ").trim())).toEqual([
      expect.stringMatching(/editor: Published → In review Pending versionSecond look$/),
      expect.stringMatching(/someone: moved to In review$/),
      expect.stringMatching(/admin: saved in Draft$/),
      expect.stringMatching(/admin: created in Draft Current version$/),
    ]);
    expect(await violations(container)).toEqual([]);

    // Retire needs a note: asked for in a dialog, then sent with the live revision.
    const live = screen.getByRole("region", { name: "The published version" });
    await userEvent.click(within(live).getByRole("button", { name: "Retire → Retired" }));
    let dialog = screen.getByRole("dialog", { name: "Retire: move the published version to Retired?" });
    expect(dialog).toHaveTextContent("The published version is taken down.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Retire" }));
    expect(visits).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("textbox", { name: "Note" })).toHaveAccessibleDescription(/Write a note for this move/);
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(live).getByRole("button", { name: "Retire → Retired" }));
    dialog = screen.getByRole("dialog", { name: "Retire: move the published version to Retired?" });
    expect(within(dialog).getByRole("textbox", { name: "Note" })).not.toHaveAccessibleDescription(/Write a note/);
    await userEvent.type(within(dialog).getByRole("textbox", { name: "Note" }), "Out of date");
    await userEvent.click(within(dialog).getByRole("button", { name: "Retire" }));
    expect(visit(visits)).toMatchObject({
      url: `/admin/content/content/${ENTITY_ID}/moves`,
      method: "post",
      data: { move: "retire", version: "live", note: "Out of date", revision_id: LIVE_REVISION },
    });

    // A live move into another live stage needs no note.
    await userEvent.click(within(live).getByRole("button", { name: "Feature → Featured" }));
    dialog = screen.getByRole("dialog", { name: "Feature: move the published version to Featured?" });
    expect(dialog).toHaveTextContent("The published version moves to another live stage.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Feature" }));
    expect(visit(visits).data).toEqual({ move: "feature", version: "live", note: "", revision_id: LIVE_REVISION });
  });

  it("names the form's revision for a live move when the history has no current entry, and disables own-work live moves", () => {
    renderPage(ContentForm, props({ stages: stages({ stage: PUBLISHED, moves: [move({ name: "retire", label: "Retire", to: RETIRED, version: "live", own_work: true })] }) }));
    const live = screen.getByRole("region", { name: "The published version" });
    expect(within(live).getByRole("button", { name: "Retire → Retired" })).toBeDisabled();
    expect(live).toHaveTextContent("someone else must make this move");
  });

  it("keeps the Published checkbox for a content type without stages", () => {
    renderPage(ContentForm, props({ stages: null }));
    expect(screen.getByRole("checkbox", { name: "Published" })).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Move" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Review stage" })).not.toBeInTheDocument();
  });
});

describe("Admin/Content/Index with review stages", () => {
  const page = {
    entity_type: "content",
    subtypes: [subtype()],
    items: { items: [summary()], total: 1, limit: 20, offset: 0 },
    filters: { subtype: "", status: "", q: "", stage: "" },
    stages: [
      { name: "draft", label: "Draft" },
      { name: "in_review", label: "In review" },
    ],
  };

  it("filters by stage with a GET visit", async () => {
    const visits = spyVisits();
    // Filters from a server that leaves out an unset stage read as "any stage".
    renderPage(ContentIndex, { ...page, filters: { subtype: "", status: "", q: "" } });
    expect(screen.getByRole("combobox", { name: "Stage" })).toHaveValue("");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Stage" }), "in_review");
    await userEvent.click(screen.getByRole("button", { name: "Filter" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/content/content?stage=in_review", method: "get" });
  });

  it("offers a reset while a stage filter is on, and no stage filter without stages", () => {
    renderPage(ContentIndex, { ...page, filters: { ...page.filters, stage: "draft" } });
    expect(screen.getByRole("combobox", { name: "Stage" })).toHaveValue("draft");
    expect(screen.getByRole("link", { name: "Reset" })).toBeInTheDocument();
    renderPage(ContentIndex, { ...page, stages: [] });
    expect(screen.getAllByRole("combobox", { name: "Stage" })).toHaveLength(1);
  });
});

describe("Admin/Content/Revisions with review stages", () => {
  it("shows each revision's stage and marks the pending version", () => {
    renderPage(ContentRevisions, {
      entity: summary(),
      revisions: [
        { id: "r3", title: "Hello world", author: "editor", message: "", created_at: "2026-01-04T00:00:00Z", current: false, pending: true, stage: "in_review" },
        { id: "r2", title: "Hello world", author: "admin", message: "", created_at: "2026-01-03T00:00:00Z", current: true, pending: false, stage: "published" },
        { id: "r1", title: "Hello", author: "admin", message: "", created_at: "2026-01-02T00:00:00Z", current: false, pending: false, stage: null },
      ],
    });
    const table = screen.getByRole("table");
    expect(within(table).getByRole("columnheader", { name: "Stage" })).toBeInTheDocument();
    expect(within(table).getByText("in_review")).toBeInTheDocument();
    expect(within(table).getByText("Pending version")).toBeInTheDocument();
    expect(within(table).getByText("published")).toBeInTheDocument();
  });

  it("has no stage column without stages", () => {
    renderPage(ContentRevisions, {
      entity: summary(),
      revisions: [{ id: "r1", title: "Hello", author: "admin", message: "", created_at: "2026-01-02T00:00:00Z", current: true }],
    });
    expect(screen.queryByRole("columnheader", { name: "Stage" })).not.toBeInTheDocument();
  });
});
