import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { subtype, entity, entryForm, field } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ContentFormProps, ContentTranslationsProps, TranslationFormState } from "../../../types/contract";
import ContentForm from "./Form";
import ContentTranslations from "./Translations";

const OVERVIEW: ContentTranslationsProps = {
  entity_type: "content",
  item: { id: "item-1", title: "Hello", subtype: "article", language: "en" },
  languages: [
    { code: "en", name: "English", enabled: true, original: true, translation: null, can_add: false },
    {
      code: "fr",
      name: "Français",
      enabled: true,
      original: false,
      translation: {
        id: "tr-fr",
        title: "Bonjour",
        published: true,
        source_langcode: "en",
        outdated: true,
        can_edit: true,
        can_delete: true,
        updated_at: "2026-12-01T10:00:00Z",
      },
      can_add: false,
    },
    { code: "de", name: "Deutsch", enabled: false, original: false, translation: null, can_add: true },
    {
      code: "ar",
      name: "العربية",
      enabled: true,
      original: false,
      translation: {
        id: "tr-ar",
        title: "مرحبا",
        published: false,
        source_langcode: null,
        outdated: false,
        can_edit: false,
        can_delete: false,
        updated_at: "2026-12-01T10:00:00Z",
      },
      can_add: false,
    },
    { code: "es", name: "Español", enabled: true, original: false, translation: null, can_add: false },
  ],
};

describe("Admin/Content/Translations", () => {
  it("lists the original, translations with their state, and what may be added", () => {
    renderPage(ContentTranslations, OVERVIEW);
    expect(screen.getByRole("heading", { name: "Translations of “Hello”" })).toBeInTheDocument();
    const rows = screen.getAllByRole("row");
    const french = rows.find((row) => within(row).queryByText("Bonjour") !== null);
    expect(french).toBeDefined();
    if (french === undefined) {
      return;
    }
    expect(within(french).getByText("outdated")).toBeInTheDocument();
    expect(within(french).getByRole("link", { name: "Edit" })).toHaveAttribute("href", "/admin/content/content/tr-fr/edit");
    const german = rows.find((row) => within(row).queryByText("Deutsch") !== null);
    expect(german && within(german).getByRole("link", { name: "Add" })).toHaveAttribute("href", "/admin/content/content/item-1/translations/de/new");
    expect(german && within(german).getByText("disabled")).toBeInTheDocument();
    const arabic = rows.find((row) => within(row).queryByText("مرحبا") !== null);
    expect(arabic && within(arabic).queryByRole("link", { name: "Edit" })).toBeNull();
    const spanish = rows.find((row) => within(row).queryByText("Español") !== null);
    expect(spanish && within(spanish).getByText("Not translated")).toBeInTheDocument();
    expect(spanish && within(spanish).queryByRole("link", { name: "Add" })).toBeNull();
  });

  it("deletes a translation only after confirming", async () => {
    const visits = spyVisits();
    renderPage(ContentTranslations, OVERVIEW);
    await userEvent.click(screen.getByRole("button", { name: "Delete the Français translation" }));
    expect(visits).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/content/content/tr-fr", method: "delete" });
  });
});

function translated(state: Partial<TranslationFormState> = {}): ContentFormProps {
  const story = subtype({
    fields: [field({ name: "body", label: "Body", field_type: "long_text", per_language: true })],
  });
  return {
    subtype: story,
    entity: entity({ title: "Hello", fields: { body: "Hello there" } }),
    entry_form: entryForm(story),
    terms: {},
    text_formats: [],
    media: {},
    upload: { allowed: false, max_bytes: 0, types: [], extensions: [], url: "/admin/media" },
    path: { alias: "", manual: false, pattern: "" },
    meta: null,
    menus: null,
    menu_link: null,
    translation: {
      mode: "add",
      action: "/admin/content/content/item-1/translations/ar",
      language: { code: "ar", name: "العربية", dir: "rtl" },
      original: { id: "item-1", title: "Hello", language: "en" },
      overview: "/admin/content/content/item-1/translations",
      outdated: false,
      ...state,
    },
  };
}

describe("Admin/Content/Form for a translation", () => {
  it("adds a translation: posts to its action, in its language and direction, without preview", async () => {
    const visits = spyVisits();
    const { container } = renderPage(ContentForm, translated());
    expect(screen.getByRole("heading", { name: "Translate “Hello” into العربية" })).toBeInTheDocument();
    expect(screen.getByText(/Shared fields are changed on the original/)).toBeInTheDocument();
    const form = container.querySelector("form.form");
    expect(form).toHaveAttribute("lang", "ar");
    expect(form).toHaveAttribute("dir", "rtl");
    expect(screen.queryByRole("button", { name: "Preview" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Translations" })).toHaveAttribute("href", "/admin/content/content/item-1/translations");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/content/content/item-1/translations/ar", method: "post" });
    expect(sent.data).not.toHaveProperty("revision_id");
    expect(sent.data).not.toHaveProperty("keep_outdated");
  });

  it("edits an outdated translation, keeping it marked when asked", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, translated({ mode: "edit", action: "/admin/content/content/tr-ar", outdated: true }));
    expect(screen.getByRole("heading", { name: "Edit the العربية translation of “Hello”" })).toBeInTheDocument();
    expect(screen.getByText("The original changed since this translation was saved")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: "Keep it marked as outdated" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/content/content/tr-ar", method: "put" });
    expect(sent.data).toMatchObject({ keep_outdated: true });
  });

  it("offers an original's translations from its edit form", () => {
    renderPage(ContentForm, { ...translated(), translation: null });
    expect(screen.getByRole("link", { name: "Translations" })).toHaveAttribute("href", expect.stringMatching(/\/translations$/));
  });
});
