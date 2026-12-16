import { router } from "@inertiajs/react";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setPage } from "../../../test/harness";
import type { InterfaceProps } from "../../../types/contract";
import InterfaceIndex from "./Index";

const PROPS: InterfaceProps = {
  interface_language: "fr",
  languages: [
    { code: "en", name: "English", dir: "ltr" },
    { code: "fr", name: "Français", dir: "ltr" },
  ],
  q: "",
  overridden_only: false,
  rows: [
    { id: "common-save", scope: "public", english: "Save", translation: "Enregistrer", override: null, override_revealed: null },
    { id: "common-cancel", scope: "public", english: "Cancel", translation: null, override: "Annuler‏", override_revealed: "Annuler⟨U+200F⟩" },
  ],
  total: 2,
  limit: 50,
  offset: 0,
};

describe("Admin/Interface/Index", () => {
  beforeEach(() => {
    // With the shared `language` prop (the request's own, English here) beside the page's.
    setPage({ ...PROPS, language: { code: "en", name: "English", dir: "ltr" } });
  });

  it("lists messages with their English, translation and override", () => {
    render(<InterfaceIndex {...PROPS} />);
    expect(screen.getByRole("heading", { name: "Interface text" })).toBeInTheDocument();
    expect(screen.getByText("2 messages")).toBeInTheDocument();
    expect(screen.getByText("Enregistrer")).toHaveAttribute("lang", "fr");
    expect(screen.getByText("Not translated: the English is shown.")).toBeInTheDocument();
    expect(screen.getByText("Annuler⟨U+200F⟩")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save override" })).toBeInTheDocument();
  });

  it("saves and removes overrides through their own forms", async () => {
    const put = vi.spyOn(router, "put").mockImplementation(() => undefined);
    render(<InterfaceIndex {...PROPS} />);
    const [first] = screen.getAllByLabelText("Override");
    await userEvent.type(first as HTMLElement, "Garder");
    fireEvent.click(screen.getAllByRole("button", { name: "Save override" })[0] as HTMLElement);
    expect(put).toHaveBeenCalledWith("/admin/interface", expect.objectContaining({ language: "fr", id: "common-save", text: "Garder" }), expect.anything());
    const second = screen.getAllByLabelText("Override")[1] as HTMLElement;
    await userEvent.clear(second);
    expect(screen.getByRole("button", { name: "Remove override" })).toBeInTheDocument();
  });

  it("searches by language, text and overridden messages", async () => {
    const get = vi.spyOn(router, "get").mockImplementation(() => undefined);
    render(<InterfaceIndex {...PROPS} />);
    await userEvent.type(screen.getByRole("searchbox"), "save");
    await userEvent.click(screen.getByLabelText("Only overridden messages"));
    fireEvent.submit(screen.getByRole("search"));
    expect(get).toHaveBeenCalledWith("/admin/interface?language=fr&q=save&overridden=1", {}, { preserveState: true });
  });

  it("writes right-to-left languages right to left", () => {
    render(<InterfaceIndex {...PROPS} interface_language="ar" languages={[{ code: "ar", name: "العربية", dir: "rtl" }]} />);
    expect(screen.getByText("Enregistrer")).toHaveAttribute("dir", "rtl");
  });
});
