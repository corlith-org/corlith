import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { LanguagesProps } from "../../../types/contract";
import Languages from "./Index";

const PROPS: LanguagesProps = {
  settings: {
    default: "en",
    languages: [
      { code: "en", name: "English", direction: "ltr", enabled: true },
      { code: "ar", name: "العربية", direction: "rtl", enabled: true, prefix: "arabic", domain: "ar.example.org" },
    ],
    resolution: { url_prefix: true, domain: false, accept_language: false },
  },
};

describe("Admin/Languages/Index", () => {
  it("edits, adds and removes languages and sends the settings", async () => {
    const visits = spyVisits();
    renderPage(Languages, PROPS);
    const arabic = screen.getByRole("group", { name: "العربية" });
    expect(within(arabic).getByRole("combobox", { name: "Writing direction" })).toHaveValue("rtl");
    await userEvent.clear(within(arabic).getByRole("textbox", { name: "Address prefix" }));
    await userEvent.click(screen.getByRole("button", { name: "Add a language" }));
    const added = screen.getByRole("group", { name: "Language 3" });
    await userEvent.type(within(added).getByRole("textbox", { name: /Code/ }), "FR");
    await userEvent.type(within(added).getByRole("textbox", { name: /Name/ }), "Français");
    await userEvent.selectOptions(within(screen.getByRole("group", { name: "Français" })).getByRole("combobox", { name: "Writing direction" }), "ltr");
    await userEvent.click(within(screen.getByRole("group", { name: "Français" })).getByRole("checkbox", { name: "Enabled" }));
    await userEvent.type(within(screen.getByRole("group", { name: "Français" })).getByRole("textbox", { name: "Address prefix" }), "francais");
    await userEvent.click(screen.getByRole("checkbox", { name: "By the browser's preferred languages" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "By host name" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: /Site language/ }), "ar");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/languages", method: "put" });
    expect(sent.data).toMatchObject({
      default: "ar",
      languages: [
        { code: "en", name: "English", direction: "ltr", enabled: true },
        { code: "ar", name: "العربية", direction: "rtl", enabled: true, domain: "ar.example.org" },
        { code: "fr", name: "Français", direction: "ltr", enabled: false, prefix: "francais" },
      ],
      resolution: { url_prefix: true, domain: true, accept_language: true },
    });
    expect((sent.data as { languages: Record<string, unknown>[] }).languages[1]).not.toHaveProperty("prefix");
  });

  it("removes a language", async () => {
    const visits = spyVisits();
    renderPage(Languages, PROPS);
    await userEvent.click(screen.getByRole("button", { name: "Remove العربية" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect((visit(visits).data as { languages: unknown[] }).languages).toHaveLength(1);
  });
});
