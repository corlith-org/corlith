import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { QueueItem, StageSet, StagesFormProps } from "../../../types/contract";
import StageSetForm from "./Form";
import StagesIndex from "./Index";
import StagesQueue from "./Queue";

const EDITORIAL: StageSet = {
  name: "editorial",
  label: "Editorial",
  description: "Reviewed before publishing.",
  stages: [
    { name: "draft", label: "Draft", live: false },
    { name: "in_review", label: "In review", live: false },
    { name: "published", label: "Published", live: true },
  ],
  start: "draft",
  moves: [
    { name: "submit", label: "Submit", from: ["draft"], to: "in_review", not_by_author: false, note_required: false },
    { name: "publish", label: "Publish", from: ["in_review"], to: "published", not_by_author: true, note_required: false },
  ],
  subtypes: ["article"],
  scheduled_publish: "publish",
};

const CONTENT_TYPES: StagesFormProps["content_types"] = [
  { name: "article", label: "Article", set: "editorial" },
  { name: "page", label: "Basic page", set: null },
  { name: "event", label: "Event", set: "events" },
];

const LIMITS: StagesFormProps["limits"] = { max_stages: 20, max_moves: 60, max_label: 100 };

async function violations(container: HTMLElement): Promise<string[]> {
  document.documentElement.lang = "en";
  const results = await axe.run(container, {
    runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "best-practice"] },
    // Needs layout; a page component is rendered without its layout's landmarks and heading.
    rules: { "color-contrast": { enabled: false }, "target-size": { enabled: false }, region: { enabled: false }, "page-has-heading-one": { enabled: false } },
  });
  return results.violations.map((violation) => `${violation.id}: ${violation.help}`);
}

describe("Admin/Stages/Index", () => {
  const events: StageSet = { ...EDITORIAL, name: "events", label: "Events", subtypes: [], moves: [EDITORIAL.moves[0] as StageSet["moves"][number]] };

  it("lists the sets with their stages, content types and moves, and deletes one after confirmation", async () => {
    const visits = spyVisits();
    const { container } = renderPage(StagesIndex, { sets: [EDITORIAL, events], max_sets: 50 });
    expect(document.title).toBe("Review stages");
    expect(screen.getByRole("link", { name: "New stage set" })).toHaveAttribute("href", "/admin/stages/new");
    expect(screen.getByRole("link", { name: "Awaiting review" })).toHaveAttribute("href", "/admin/review");
    const table = screen.getByRole("table", { name: "Stage sets" });
    expect(within(table).getByRole("link", { name: "Editorial" })).toHaveAttribute("href", "/admin/stages/editorial");
    expect(within(table).getAllByText("Live")).toHaveLength(2);
    expect(within(table).getByText("article")).toBeInTheDocument();
    expect(within(table).getByText("None")).toBeInTheDocument();
    expect(within(table).getByText("2 moves")).toBeInTheDocument();
    expect(within(table).getByText("1 move")).toBeInTheDocument();
    expect(await violations(container)).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Delete the stage set Editorial" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/stages/editorial", method: "delete" });
  });

  it("offers no new set at the limit, says when there are none and shows why a delete was refused", () => {
    renderPage(StagesIndex, { sets: [EDITORIAL], max_sets: 1 }, { errors: { stages: "“Draft” is in use: move the items in it to another stage first" } });
    expect(screen.queryByRole("link", { name: "New stage set" })).not.toBeInTheDocument();
    expect(screen.getByText("A site has at most 1 stage sets.")).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Problems" })).toHaveTextContent("is in use");
  });

  it("explains the empty state", () => {
    renderPage(StagesIndex, { sets: [], max_sets: 50 });
    expect(screen.getByText(/There are no stage sets yet/)).toBeInTheDocument();
  });
});

const basics = () => within(screen.getByRole("region", { name: "The stage set" }));

function sent(visits: ReturnType<typeof spyVisits>): StageSet {
  return visit(visits).data as StageSet;
}

describe("Admin/Stages/Form", () => {
  it("creates a set: names follow labels, stages are added, live and reordered, moves are defined", { timeout: 30_000 }, async () => {
    const visits = spyVisits();
    const { container } = renderPage(StageSetForm, { set: null, content_types: CONTENT_TYPES, limits: LIMITS });
    expect(document.title).toBe("New stage set");
    // The set's name follows its label until changed by hand.
    fireEvent.change(basics().getByRole("textbox", { name: "Name shown" }), { target: { value: "News desk" } });
    expect(basics().getByRole("textbox", { name: "Machine name" })).toHaveValue("news_desk");
    fireEvent.change(basics().getByRole("textbox", { name: "Machine name" }), { target: { value: "desk" } });
    fireEvent.change(basics().getByRole("textbox", { name: "Name shown" }), { target: { value: "Desk" } });
    expect(basics().getByRole("textbox", { name: "Machine name" })).toHaveValue("desk");
    fireEvent.change(screen.getByRole("textbox", { name: /Description/ }), { target: { value: "For the desk" } });

    // A third stage, between the two the new set starts with.
    await userEvent.click(screen.getByRole("button", { name: "Add a stage" }));
    const third = screen.getByRole("group", { name: "Stage 3" });
    fireEvent.change(within(third).getByRole("textbox", { name: "Name shown" }), { target: { value: "In review" } });
    expect(within(third).getByRole("textbox", { name: "Machine name" })).toHaveValue("in_review");
    await userEvent.click(within(third).getByRole("button", { name: "Move stage 3 up" }));
    expect(within(screen.getByRole("group", { name: "Stage 2" })).getByRole("textbox", { name: "Name shown" })).toHaveValue("In review");
    expect(screen.getByRole("button", { name: "Move stage 1 up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move stage 3 down" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Move stage 1 down" }));
    await userEvent.click(screen.getByRole("button", { name: "Move stage 2 up" }));

    // Renaming a stage renames it in the start and the moves.
    const first = screen.getByRole("group", { name: "Stage 1" });
    fireEvent.change(within(first).getByRole("textbox", { name: "Machine name" }), { target: { value: "writing" } });
    expect(screen.getByRole("combobox", { name: "Starting stage" })).toHaveValue("writing");
    // The starting stage is chosen among stages that are not live.
    const startOptions = within(screen.getByRole("combobox", { name: "Starting stage" })).getAllByRole("option").map((option) => option.textContent);
    expect(startOptions).toEqual(["Choose…", "Draft", "In review"]);

    // A fourth, live stage, then removed again.
    await userEvent.click(screen.getByRole("button", { name: "Add a stage" }));
    const fourth = screen.getByRole("group", { name: "Stage 4" });
    fireEvent.change(within(fourth).getByRole("textbox", { name: "Name shown" }), { target: { value: "Retired" } });
    await userEvent.click(within(fourth).getByRole("checkbox", { name: /Live/ }));
    await userEvent.click(within(fourth).getByRole("checkbox", { name: /Live/ }));
    await userEvent.click(within(fourth).getByRole("button", { name: "Remove stage 4" }));
    expect(screen.queryByRole("group", { name: "Stage 4" })).not.toBeInTheDocument();

    // A new move: from the review stage to the live one, under the own-work rule, with a note.
    await userEvent.click(screen.getByRole("button", { name: "Add a move" }));
    const move = screen.getByRole("group", { name: "Move 3" });
    fireEvent.change(within(move).getByRole("textbox", { name: "Name shown" }), { target: { value: "Approve" } });
    expect(within(move).getByRole("textbox", { name: "Machine name" })).toHaveValue("approve");
    await userEvent.click(within(within(move).getByRole("group", { name: "From" })).getByRole("checkbox", { name: "In review" }));
    await userEvent.click(within(within(move).getByRole("group", { name: "From" })).getByRole("checkbox", { name: "Draft" }));
    await userEvent.click(within(within(move).getByRole("group", { name: "From" })).getByRole("checkbox", { name: "Draft" }));
    await userEvent.selectOptions(within(move).getByRole("combobox", { name: "To" }), "published");
    await userEvent.click(within(move).getByRole("checkbox", { name: /own-work rule/ }));
    await userEvent.click(within(move).getByRole("checkbox", { name: "Needs a note" }));
    // Reorder and remove moves; a schedule move follows a renamed move and is cleared with a removed one.
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Move a publish schedule makes" }), "approve");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Move an unpublish schedule makes" }), "unpublish");
    fireEvent.change(within(move).getByRole("textbox", { name: "Machine name" }), { target: { value: "approve_it" } });
    expect(screen.getByRole("combobox", { name: "Move a publish schedule makes" })).toHaveValue("approve_it");
    await userEvent.click(screen.getByRole("button", { name: "Move move 3 up" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove move 3" }));
    expect(screen.getByRole("combobox", { name: "Move an unpublish schedule makes" })).toHaveValue("");
    await userEvent.click(screen.getByRole("button", { name: "Move move 1 down" }));
    // Edit a move's target from the stored ones.
    await userEvent.click(within(screen.getByRole("group", { name: "Move 2" })).getByRole("checkbox", { name: "Needs a note" }));
    await userEvent.click(within(screen.getByRole("group", { name: "Move 2" })).getByRole("checkbox", { name: /own-work rule/ }));

    // Content types: one already covered by another set cannot be chosen.
    const types = screen.getByRole("group", { name: "Content types" });
    expect(within(types).getByRole("checkbox", { name: "Article" })).toBeDisabled();
    expect(within(types).getByRole("checkbox", { name: "Article" })).toHaveAccessibleDescription("Uses the stage set editorial.");
    expect(within(types).getByRole("checkbox", { name: "Event" })).toBeDisabled();
    await userEvent.click(within(types).getByRole("checkbox", { name: "Basic page" }));

    expect(await violations(container)).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Save the stage set" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/stages", method: "post" });
    expect(sent(visits)).toEqual({
      name: "desk",
      label: "Desk",
      description: "For the desk",
      stages: [
        { name: "writing", label: "Draft", live: false },
        { name: "in_review", label: "In review", live: false },
        { name: "published", label: "Published", live: true },
      ],
      start: "writing",
      moves: [
        { name: "approve_it", label: "Approve", from: ["in_review"], to: "published", not_by_author: true, note_required: true },
        { name: "publish", label: "Publish", from: ["writing"], to: "published", not_by_author: true, note_required: true },
      ],
      subtypes: ["page"],
      scheduled_publish: "approve_it",
    });

    // Unchecking a content type takes it out again.
    await userEvent.click(within(types).getByRole("checkbox", { name: "Basic page" }));
    await userEvent.click(screen.getByRole("button", { name: "Save the stage set" }));
    expect(sent(visits).subtypes).toEqual([]);
  });

  it("removing a stage clears what named it", async () => {
    const visits = spyVisits();
    const { container } = renderPage(StageSetForm, { set: null, content_types: [], limits: LIMITS });
    expect(screen.getByText("There are no content types yet.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove stage 1" }));
    expect(screen.getByRole("combobox", { name: "Starting stage" })).toHaveValue("");
    // The browser would ask for the starting stage first; the server checks it too.
    fireEvent.submit(container.querySelector("form") as HTMLFormElement);
    expect(sent(visits)).toMatchObject({ start: "", moves: [{ from: [] }, { to: "" }] });
  });

  it("edits a set: the name is fixed, its own content types can be chosen, errors are shown in place", async () => {
    const visits = spyVisits();
    const { container } = renderPage(
      StageSetForm,
      { set: EDITORIAL, content_types: CONTENT_TYPES, limits: { max_stages: 3, max_moves: 2, max_label: 100 } },
      {
        errors: {
          "stages.1.name": "is used by another stage",
          "moves.0.from": "names no stage",
          start: "may not be a live stage",
          subtypes: "`event` already uses the stage set `events`",
          scheduled_publish: "is not one of the moves",
          moves: "at most 2 moves",
          "": "is not a stage set",
        },
      },
    );
    expect(document.title).toBe("Stage set: Editorial");
    expect(basics().queryByRole("textbox", { name: "Machine name" })).not.toBeInTheDocument();
    expect(screen.getByText("editorial", { selector: "code" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Problems" })).toHaveTextContent("is not a stage set");
    expect(within(screen.getByRole("group", { name: "Stage 2" })).getByRole("textbox", { name: "Machine name" })).toHaveAccessibleDescription("is used by another stage");
    expect(screen.getByRole("group", { name: "From", description: "names no stage" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Starting stage" })).toHaveAccessibleDescription(/may not be a live stage/);
    expect(screen.getByRole("combobox", { name: "Move a publish schedule makes" })).toHaveAccessibleDescription("is not one of the moves");
    expect(screen.getByText("at most 2 moves", { selector: "p" })).toBeInTheDocument();
    // At the limits nothing more can be added.
    expect(screen.getByRole("button", { name: "Add a stage" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Add a move" })).toBeDisabled();
    // The set's own content type stays editable; another set's does not.
    const types = screen.getByRole("group", { name: "Content types" });
    expect(within(types).getByRole("checkbox", { name: "Article" })).toBeEnabled();
    expect(within(types).getByRole("checkbox", { name: "Article" })).toBeChecked();
    expect(within(types).getByRole("checkbox", { name: "Event" })).toBeDisabled();
    // Changing the label keeps the stored name.
    fireEvent.change(basics().getByRole("textbox", { name: "Name shown" }), { target: { value: "Editorial desk" } });
    // A stage label of a hand-named stage does not rename it.
    fireEvent.change(within(screen.getByRole("group", { name: "Stage 2" })).getByRole("textbox", { name: "Name shown" }), { target: { value: "Checking" } });
    fireEvent.change(within(screen.getByRole("group", { name: "Move 2" })).getByRole("textbox", { name: "Name shown" }), { target: { value: "Go live" } });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Move a publish schedule makes" }), "");
    // A stage removed and one added on a stored set: the new one's name follows its label.
    await userEvent.click(screen.getByRole("button", { name: "Remove stage 1" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Starting stage" }), "in_review");
    await userEvent.click(screen.getByRole("button", { name: "Add a stage" }));
    fireEvent.change(within(screen.getByRole("group", { name: "Stage 3" })).getByRole("textbox", { name: "Name shown" }), { target: { value: "Archived" } });
    expect(within(screen.getByRole("group", { name: "Stage 3" })).getByRole("textbox", { name: "Machine name" })).toHaveValue("archived");
    expect(screen.getByRole("button", { name: "Add a stage" })).toBeDisabled();
    expect(await violations(container)).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Save the stage set" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/stages/editorial", method: "put" });
    const set = sent(visits);
    expect(set).toMatchObject({ name: "editorial", label: "Editorial desk", subtypes: ["article"], start: "in_review" });
    expect(set.stages).toEqual([
      { name: "in_review", label: "Checking", live: false },
      { name: "published", label: "Published", live: true },
      { name: "archived", label: "Archived", live: false },
    ]);
    expect(set.moves[1]).toMatchObject({ name: "publish", label: "Go live" });
    expect(set).not.toHaveProperty("scheduled_publish");
  });

  it("shows a stage without a label by its machine name", () => {
    renderPage(StageSetForm, {
      set: { ...EDITORIAL, stages: [{ name: "draft", label: "", live: false }, ...EDITORIAL.stages.slice(1)], moves: [{ ...EDITORIAL.moves[0], label: "" } as StageSet["moves"][number]] },
      content_types: CONTENT_TYPES,
      limits: LIMITS,
    });
    expect(within(screen.getByRole("combobox", { name: "Starting stage" })).getByRole("option", { name: "draft" })).toBeInTheDocument();
    expect(within(screen.getByRole("combobox", { name: "Move a publish schedule makes" })).getByRole("option", { name: "submit" })).toBeInTheDocument();
  });
});

const QUEUED: QueueItem = {
  id: "0190a000-0000-7000-8000-0000000000aa",
  subtype: "article",
  title: "Hello world",
  langcode: "en",
  translation_of: null,
  set: "editorial",
  stage: { name: "in_review", label: "In review", live: false },
  pending: false,
  updated_at: "2026-12-01T10:00:00Z",
  moves: [
    { name: "publish", label: "Publish", to: { name: "published", label: "Published", live: true }, version: "latest", note_required: false, own_work: true },
    { name: "reject", label: "Send back", to: { name: "draft", label: "Draft", live: false }, version: "latest", note_required: true, own_work: false },
  ],
  edit_url: "/admin/content/content/0190a000-0000-7000-8000-0000000000aa/edit",
};

describe("Admin/Stages/Queue", () => {
  it("lists the items awaiting review with their stage, pending versions and moves", async () => {
    const { container } = renderPage(StagesQueue, {
      items: [
        QUEUED,
        {
          ...QUEUED,
          id: "0190a000-0000-7000-8000-0000000000bb",
          title: "Bonjour",
          langcode: "fr",
          translation_of: QUEUED.id,
          pending: true,
          edit_url: "/admin/content/content/0190a000-0000-7000-8000-0000000000bb/edit",
          moves: [],
        },
      ],
    });
    expect(document.title).toBe("Awaiting review");
    const table = screen.getByRole("table", { name: "Awaiting review" });
    expect(within(table).getByRole("link", { name: "Hello world" })).toHaveAttribute("href", QUEUED.edit_url);
    expect(within(table).getByRole("link", { name: "Review Hello world" })).toHaveAttribute("href", QUEUED.edit_url);
    expect(within(table).getByText("Translation (fr)")).toBeInTheDocument();
    expect(within(table).getAllByText("In review")).toHaveLength(2);
    expect(within(table).getByText("Pending version")).toBeInTheDocument();
    expect(within(table).getByText(/Publish → Published \(you changed this version, so someone else must make this move\)/)).toBeInTheDocument();
    expect(within(table).getByText("Send back → Draft")).toBeInTheDocument();
    expect(await violations(container)).toEqual([]);
  });

  it("says when nothing is awaiting review", () => {
    renderPage(StagesQueue, { items: [] });
    expect(screen.getByText("Nothing is awaiting review.")).toBeInTheDocument();
  });
});
