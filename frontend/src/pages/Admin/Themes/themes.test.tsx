import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { plugin, pluginCandidate } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ThemeRow, ThemeSettingsProps, ThemesIndexProps } from "../../../types/contract";
import ThemesIndex from "./Index";
import ThemeSettings from "./Settings";

function row(overrides: Partial<ThemeRow> = {}, packageOverrides: Parameters<typeof plugin>[0] = {}): ThemeRow {
  return {
    package: plugin({ id: "harbour", name: "Harbour", capabilities: [], status: "enabled", active: true, trust: "trusted", ...packageOverrides }),
    used: false,
    previewing: false,
    usable: true,
    problems: [],
    zones: ["header", "navigation", "footer"],
    arrangements: { home: "single", item: "sidebar_end", term: "single", listing: "single", search: "single", error: "single", account: "single" },
    stylesheets: ["theme.css"],
    fonts: [],
    options: [],
    ...overrides,
  };
}

function props(overrides: Partial<ThemesIndexProps> = {}): ThemesIndexProps {
  return {
    themes: [],
    site_theme: null,
    previewing: null,
    can_manage_packages: true,
    allow_unsigned: false,
    max_upload_bytes: 1024 * 1024,
    ...overrides,
  };
}

describe("Admin/Themes/Index", () => {
  it("says the built-in look is used and offers the upload of a theme package", () => {
    renderPage(ThemesIndex, props());
    expect(document.title).toBe("Themes");
    expect(screen.getByText("The site uses the built-in look.")).toBeInTheDocument();
    expect(screen.getByText(/No theme is installed/)).toBeInTheDocument();
    expect(screen.getByLabelText(/Theme package/)).toHaveAccessibleDescription(/kind = "theme"/);
  });

  it("uses, previews and opens the settings of a usable theme", async () => {
    const visits = spyVisits();
    renderPage(ThemesIndex, props({ themes: [row()] }));
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.getByText(/Item pages: sidebar_end/)).toBeInTheDocument();
    await userEvent.click(card.getByRole("button", { name: "Use on the site" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/themes/site", method: "put", data: { theme: "harbour" } });
    await userEvent.click(card.getByRole("button", { name: "Preview" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/themes/harbour/preview", method: "post" });
    expect(card.getByRole("link", { name: "Settings" })).toHaveAttribute("href", "/admin/themes/harbour/settings");
    await userEvent.click(card.getByRole("button", { name: "Disable" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/disable", method: "post" });
    visit(visits).options.onStart?.({} as never);
    visit(visits).options.onError?.({ plugin: "It is in use." });
    expect(await card.findByText("It is in use.")).toBeInTheDocument();
  });

  it("shows the site's theme and the preview, which can be ended", async () => {
    const visits = spyVisits();
    renderPage(ThemesIndex, props({ themes: [row({ used: true, previewing: true })], site_theme: "harbour", previewing: "harbour" }));
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.getByText("Used by the site")).toBeInTheDocument();
    expect(card.queryByRole("button", { name: "Use on the site" })).not.toBeInTheDocument();
    expect(card.queryByRole("button", { name: "Preview" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "End preview" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/themes/preview", method: "delete" });
    await userEvent.click(screen.getByRole("button", { name: "Use the built-in look" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/themes/site", method: "put", data: { theme: null } });
  });

  it("explains why a theme cannot be used and enables a disabled one after review", async () => {
    const visits = spyVisits();
    renderPage(
      ThemesIndex,
      props({ themes: [row({ usable: false, problems: ["`theme.css` line 1: the property `behavior` is not allowed"] }, { status: "installed", active: false })] }),
    );
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.getByText(/the property `behavior` is not allowed/)).toBeInTheDocument();
    expect(card.queryByRole("button", { name: "Use on the site" })).not.toBeInTheDocument();
    await userEvent.click(card.getByRole("button", { name: "Review and enable" }));
    const dialog = within(screen.getByRole("dialog"));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: /Enable/ }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/enable", method: "post", data: { capabilities: [], password: "pw" } });
  });

  it("reviews a staged update, switches versions and uninstalls", async () => {
    const visits = spyVisits();
    const candidate = pluginCandidate({ id: "harbour", name: "Harbour", version: "1.1.0", capabilities: [], reasons: ["declares theme stylesheet `extra.css`"] });
    renderPage(
      ThemesIndex,
      props({
        themes: [
          row({}, {
            candidate,
            versions: [
              { version: "0.9.0", current: false, previous: true, trust: "trusted", granted: [], removes: [] },
              { version: "1.0.0", current: true, previous: false, trust: "trusted", granted: [], removes: [] },
            ],
          }),
        ],
      }),
    );
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.getAllByText("declares theme stylesheet `extra.css`").length).toBeGreaterThan(0);
    await userEvent.click(card.getByRole("button", { name: "Review update" }));
    const dialog = within(screen.getByRole("dialog", { name: "Update Harbour to 1.1.0?" }));
    await userEvent.type(dialog.getByLabelText("Your current password"), "pw");
    await userEvent.click(dialog.getByRole("button", { name: "Approve update" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/approve", method: "post", data: { version: "1.1.0" } });
    await userEvent.click(card.getByRole("button", { name: "Discard the Harbour 1.1.0 update" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Discard Harbour 1.1.0?" })).getByRole("button", { name: "Discard update" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/reject", method: "post" });
    await userEvent.click(card.getByRole("button", { name: "Roll back Harbour to 0.9.0" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/rollback", method: "post" });
    await userEvent.click(card.getByRole("button", { name: "Uninstall Harbour" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Uninstall Harbour?" })).getByRole("button", { name: "Uninstall" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour", method: "delete" });
  });

  it("offers only the theme actions without plugin administration", () => {
    renderPage(ThemesIndex, props({ themes: [row({}, { status: "installed" })], can_manage_packages: false, allow_unsigned: true }));
    expect(screen.queryByLabelText(/Theme package/)).not.toBeInTheDocument();
    expect(screen.getByText(/needs the plugin administration permission/)).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Unsigned packages are allowed");
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.queryByRole("button", { name: "Review and enable" })).not.toBeInTheDocument();
    expect(card.queryByRole("button", { name: /Uninstall/ })).not.toBeInTheDocument();
  });
});

function settings(overrides: Partial<ThemeSettingsProps> = {}): ThemeSettingsProps {
  return {
    package: { id: "harbour", version: "1.0.0" },
    tokens: [
      { name: "text", kind: "colour", default: "#1c2430", value: "#1c2430" },
      { name: "background", kind: "colour", default: "#fbfbf8", value: "#fbfbf8" },
      { name: "body_font", kind: "font", default: "system", value: "system" },
    ],
    dark: {},
    dark_declared: false,
    fonts: ["Harbour Sans", "system", "serif"],
    options: [
      { name: "density", title: "Spacing", description: "", kind: "choice", choices: ["comfortable", "compact"], default: "comfortable", value: "comfortable" },
      { name: "banded_header", title: "Coloured header band", description: "", kind: "boolean", choices: [], default: true, value: true },
    ],
    pairs: [{ foreground: "text", background: "background", ratio: 15.06 }],
    minimum_contrast: 4.5,
    logo: null,
    images: [{ id: "f1", filename: "logo.png", url: "/files/f1", width: 2, height: 2 }],
    ...overrides,
  };
}

describe("Admin/Themes/Settings", () => {
  it("gives a dark colour set, checked for contrast like the light one", async () => {
    const visits = spyVisits();
    renderPage(
      ThemeSettings,
      settings({
        tokens: [
          { name: "text", kind: "colour", default: "#1c2430", value: "#1c2430", dark_default: "#e8eaed" },
          { name: "background", kind: "colour", default: "#fbfbf8", value: "#fbfbf8", dark_default: "#15181c" },
        ],
      }),
    );
    expect(screen.queryByRole("textbox", { name: "Text (dark mode)" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: "Set colours for visitors who use dark mode" }));
    const text = screen.getByRole("textbox", { name: "Text (dark mode)" });
    expect(text).toHaveValue("#e8eaed");
    await userEvent.clear(text);
    await userEvent.type(text, "#222222");
    expect(screen.getByText(/Text on Background: 1\.\d+:1 \(too low\)/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Save/ }));
    expect(visit(visits)).toMatchObject({ data: { dark: { text: "#222222", background: "#15181c" } } });
  });

  it("edits colours with live contrast feedback, fonts, options and the logo", async () => {
    const visits = spyVisits();
    renderPage(ThemeSettings, settings());
    expect(document.title).toBe("Settings of harbour");
    expect(screen.getByText(/Text on Background: 15.06:1 \(enough\)/)).toBeInTheDocument();
    const text = screen.getByRole("textbox", { name: "Text" });
    await userEvent.clear(text);
    await userEvent.type(text, "#EEEEEE");
    expect(screen.getByText(/Text on Background: 1\.\d+:1 \(too low\)/)).toBeInTheDocument();
    await userEvent.clear(text);
    await userEvent.type(text, "nope");
    expect(screen.getByText(/not a colour \(too low\)/)).toBeInTheDocument();
    await userEvent.clear(text);
    await userEvent.type(text, "#000000");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Body text" }), "Harbour Sans");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Spacing" }), "compact");
    await userEvent.click(screen.getByRole("checkbox", { name: "Coloured header band" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Logo" }), "f1");
    await userEvent.click(screen.getByRole("button", { name: "Save settings" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/themes/harbour/settings",
      method: "put",
      data: {
        tokens: { text: "#000000", background: "#fbfbf8", body_font: "Harbour Sans" },
        options: { density: "compact", banded_header: false },
        logo: "f1",
      },
    });
  });

  it("clears the logo and shows the server's errors", async () => {
    const visits = spyVisits();
    renderPage(ThemeSettings, settings({ logo: "f1", options: [] }), { errors: { tokens: "`text` on `background` has a contrast of 1.2:1", logo: "must be a public image of the media library" } });
    expect(screen.getByText(/has a contrast of 1.2:1/)).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Logo" })).toHaveAccessibleDescription(/must be a public image/);
    expect(screen.queryByRole("heading", { name: "Options" })).not.toBeInTheDocument();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Logo" }), "");
    const picker = document.querySelector<HTMLInputElement>('input[type="color"]');
    expect(picker).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Save settings" }));
    expect(visit(visits)).toMatchObject({ data: { logo: null } });
  });
});

describe("Admin/Themes edge cases", () => {
  it("reports every kind of refusal and activates an earlier version", async () => {
    const visits = spyVisits();
    renderPage(
      ThemesIndex,
      props({
        themes: [
          row({ used: true }, {
            status: "installed",
            active: false,
            trust: "untrusted_key",
            versions: [
              { version: "0.8.0", current: false, previous: false, trust: "trusted", granted: [], removes: [] },
              { version: "1.0.0", current: true, previous: false, trust: "trusted", granted: [], removes: [] },
            ],
          }),
        ],
      }),
    );
    const card = within(screen.getByRole("article", { name: /Harbour/ }));
    expect(card.getByRole("alert")).toHaveTextContent(/not trusted/);
    await userEvent.click(card.getByRole("button", { name: "Activate Harbour 0.8.0" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/plugins/harbour/activate", method: "post", data: { version: "0.8.0" } });
    const report = visit(visits).options.onError;
    for (const [errors, shown] of [
      [{ theme: "No such theme." }, "No such theme."],
      [{ version: "Unknown version." }, "Unknown version."],
      [{ password: "Wrong password." }, "Wrong password."],
      [{ capabilities: "Not allowed." }, "Not allowed."],
    ] as const) {
      report?.(errors);
      expect(await card.findByText(shown)).toBeInTheDocument();
    }
    report?.({});
    await waitFor(() => {
      expect(card.queryByText("Not allowed.")).not.toBeInTheDocument();
    });
  });
});

describe("Admin/Themes/Settings edge cases", () => {
  it("takes colours from the picker and labels unknown tokens by name", () => {
    const visits = spyVisits();
    renderPage(
      ThemeSettings,
      settings({
        tokens: [
          { name: "text", kind: "colour", default: "#1c2430", value: "#1c2430" },
          { name: "ink", kind: "colour", default: "#000000", value: "red" },
        ],
        options: [{ name: "size", title: "Size", description: "", kind: "choice", choices: ["s", "m"], default: "m", value: "s" }],
        pairs: [{ foreground: "ink", background: "paper", ratio: 0 }],
      }),
    );
    expect(screen.getByRole("textbox", { name: "ink" })).toHaveValue("red");
    const [picker] = Array.from(document.querySelectorAll<HTMLInputElement>('input[type="color"]'));
    fireEvent.change(picker as HTMLInputElement, { target: { value: "#123456" } });
    expect(screen.getByRole("textbox", { name: "Text" })).toHaveValue("#123456");
    expect(screen.getByText(/ink on paper: not a colour/)).toBeInTheDocument();
    // The browser would refuse the pattern; the server checks again whatever arrives.
    fireEvent.submit(screen.getByRole("button", { name: "Save settings" }).closest("form") as HTMLFormElement);
    expect(visit(visits)).toMatchObject({ data: { tokens: { text: "#123456", ink: "red" }, options: { size: "s" } } });
  });
});
