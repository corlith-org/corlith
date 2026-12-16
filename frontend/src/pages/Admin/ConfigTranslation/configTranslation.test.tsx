import { router } from "@inertiajs/react";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TranslateLink, translatesConfiguration } from "../../../components/TranslateLink";
import { setPage, userAuth } from "../../../test/harness";
import type { ConfigTranslationEditProps, ConfigTranslationIndexProps } from "../../../types/contract";
import ConfigTranslationEdit from "./Edit";
import ConfigTranslationIndex from "./Index";

const FRENCH = { code: "fr", name: "Français", dir: "ltr" } as const;
const ARABIC = { code: "ar", name: "العربية", dir: "rtl" } as const;
const ENGLISH = { code: "en", name: "English", dir: "ltr" } as const;

const FAMILIES = ["subtype", "menu", "listing", "theme", "stage_set", "presentation", "entry_form", "system", "other"];

const INDEX: ConfigTranslationIndexProps = {
  target: FRENCH,
  languages: [FRENCH, ARABIC],
  source: ENGLISH,
  documents: FAMILIES.map((family, index) => ({ name: `${family}.doc${index}`, family, title: `Doc ${index}`, texts: 3, translated: 1 })),
};

const EDIT: ConfigTranslationEditProps = {
  document: "subtype.content.article",
  family: "subtype",
  title: "Article",
  target: FRENCH,
  languages: [FRENCH, ARABIC],
  source: ENGLISH,
  rows: [
    { key: "label", kind: "line", max_chars: 255, original: "Article", format: null, translation: "" },
    { key: "fields.body.description", kind: "lines", max_chars: 2000, original: "The body\nof the article", format: null, translation: "Le corps" },
    { key: "intro", kind: "formatted", max_chars: 5000, original: "<p>Hello</p>", format: "basic", translation: "" },
  ],
};

describe("Admin/ConfigTranslation/Index", () => {
  beforeEach(() => {
    setPage(INDEX as unknown as Record<string, unknown>);
  });

  it("lists every document with its kind, progress and a link to translate it", () => {
    render(<ConfigTranslationIndex {...INDEX} />);
    expect(screen.getByRole("heading", { name: "Configuration translation" })).toBeInTheDocument();
    const rows = screen.getAllByRole("row");
    expect(rows).toHaveLength(FAMILIES.length + 1);
    expect(screen.getByText("Content types and term sets")).toBeInTheDocument();
    expect(screen.getByText("Menus")).toBeInTheDocument();
    expect(screen.getByText("Listings")).toBeInTheDocument();
    expect(screen.getByText("Placements")).toBeInTheDocument();
    expect(screen.getByText("Review stages")).toBeInTheDocument();
    expect(screen.getByText("Presentations")).toBeInTheDocument();
    expect(screen.getByText("Entry forms")).toBeInTheDocument();
    expect(screen.getByText("Site settings")).toBeInTheDocument();
    expect(screen.getByText("Other configuration")).toBeInTheDocument();
    const first = rows[1] as HTMLElement;
    expect(within(first).getByText("Doc 0")).toHaveAttribute("lang", "en");
    expect(within(first).getByText("1 of 3 translated")).toBeInTheDocument();
    expect(within(first).getByRole("link", { name: "Translate “Doc 0” into Français" })).toHaveAttribute("href", "/admin/config-translation?language=fr&document=subtype.doc0");
  });

  it("chooses another language with the keyboard", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    render(<ConfigTranslationIndex {...INDEX} />);
    await userEvent.selectOptions(screen.getByLabelText("Language"), "ar");
    fireEvent.submit(screen.getByRole("form", { name: "Choose the language to translate into" }));
    expect(get).toHaveBeenCalledWith("/admin/config-translation?language=ar");
  });

  it("says when there is nothing to translate", () => {
    render(<ConfigTranslationIndex {...INDEX} documents={[]} />);
    expect(screen.getByText("No configuration has text to translate.")).toBeInTheDocument();
  });
});

describe("Admin/ConfigTranslation/Edit", () => {
  beforeEach(() => {
    setPage(EDIT as unknown as Record<string, unknown>);
  });

  it("shows each original beside its translation, each in its own language", () => {
    render(<ConfigTranslationEdit {...EDIT} />);
    expect(screen.getByRole("heading", { name: "Article in Français" })).toBeInTheDocument();
    const original = screen.getByText("Article", { selector: "p" });
    expect(original).toHaveAttribute("lang", "en");
    const label = screen.getByLabelText("Translation into Français", { selector: "input" });
    expect(label).toHaveAttribute("lang", "fr");
    expect(label).toHaveAttribute("dir", "ltr");
    expect(label).toHaveAttribute("maxlength", "255");
    expect(label.getAttribute("aria-describedby")).toContain(original.id);
    const description = screen.getAllByLabelText("Translation into Français", { selector: "textarea" })[0] as HTMLTextAreaElement;
    expect(description.value).toBe("Le corps");
    expect(screen.getByText("Format: basic")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "All configuration" })).toHaveAttribute("href", "/admin/config-translation?language=fr");
  });

  it("saves every text of the document in one form", async () => {
    const put = vi.spyOn(router, "put").mockImplementation(() => undefined);
    render(<ConfigTranslationEdit {...EDIT} />);
    await userEvent.type(screen.getByLabelText("Translation into Français", { selector: "input" }), "Article (fr)");
    await userEvent.click(screen.getByRole("button", { name: "Save translation" }));
    expect(put).toHaveBeenCalledWith(
      "/admin/config-translation",
      expect.objectContaining({ language: "fr", document: "subtype.content.article", texts: { label: "Article (fr)", "fields.body.description": "Le corps", intro: "" } }),
      expect.anything(),
    );
  });

  it("shows the server's problems beside the text they are about", () => {
    setPage({ ...EDIT, errors: { "texts.label": "The translation holds a character that is not allowed (U+202E)." } });
    render(<ConfigTranslationEdit {...EDIT} />);
    const input = screen.getByLabelText("Translation into Français", { selector: "input" });
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByText("The translation holds a character that is not allowed (U+202E).")).toBeInTheDocument();
  });

  it("writes right-to-left languages right to left", () => {
    render(<ConfigTranslationEdit {...EDIT} target={ARABIC} />);
    expect(screen.getByLabelText("Translation into العربية", { selector: "input" })).toHaveAttribute("dir", "rtl");
  });

  it("switches to another language for the same document", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    render(<ConfigTranslationEdit {...EDIT} />);
    await userEvent.selectOptions(screen.getByLabelText("Language"), "ar");
    await userEvent.click(screen.getByRole("button", { name: "Show" }));
    expect(get).toHaveBeenCalledWith("/admin/config-translation?language=ar&document=subtype.content.article");
  });
});

describe("TranslateLink", () => {
  it("links a configuration page to its translation", () => {
    setPage({});
    render(<TranslateLink document="menu.main" />);
    expect(screen.getByRole("link", { name: "Translate" })).toHaveAttribute("href", "/admin/config-translation?document=menu.main");
  });

  it("is shown to translators of configuration only", () => {
    setPage({ auth: userAuth(["language.fr.translate"]) });
    const { unmount } = render(<TranslateLink document="menu.main" />);
    expect(screen.queryByRole("link", { name: "Translate" })).not.toBeInTheDocument();
    unmount();
    setPage({ auth: userAuth(["language.pt_br.translate_configuration"]) });
    render(<TranslateLink document="menu.main" />);
    expect(screen.getByRole("link", { name: "Translate" })).toBeInTheDocument();
    expect(translatesConfiguration("language.fr.translate_configuration.x")).toBe(false);
  });
});
