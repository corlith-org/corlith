import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { MediaRenditionProps, MediaRenditionsProps } from "../../../types/contract";
import MediaRendition from "./Rendition";
import MediaRenditions from "./Renditions";

const scale = { op: "scale", width: 800, height: null, upscale: false } as const;

function listProps(overrides: Partial<MediaRenditionsProps> = {}): MediaRenditionsProps {
  return {
    renditions: [
      { name: "medium", label: "medium", operations: [scale], format: null, quality: 82, used: [], sample: { url: "/files/renditions/medium/1?s=x", width: 800, height: 533 } },
      {
        name: "card",
        label: "Card",
        operations: [{ op: "scale_and_crop", width: 300, height: 200 }],
        format: "webp",
        quality: 80,
        used: [{ entity_type: "content", subtype: "album", name: "full", field: "cover", url: "/admin/structure/content/album/presentations/full" }],
        sample: null,
      },
    ],
    sample_file: "harbour.png",
    fixed: false,
    can_add: true,
    ...overrides,
  };
}

function formProps(overrides: Partial<MediaRenditionProps> = {}): MediaRenditionProps {
  return { rendition: null, sample: null, sample_file: null, fixed: false, formats: ["jpeg", "png", "gif", "webp"], max_side: 4096, max_operations: 3, max_label: 100, ...overrides };
}

describe("Admin/Media/Renditions", () => {
  it("shows a sample, where a rendition is used, and deletes only an unused one after asking", async () => {
    const visits = spyVisits();
    renderPage(MediaRenditions, listProps());
    expect(screen.getByRole("img", { name: "“harbour.png” as the rendition “medium” shows it" })).toHaveAttribute("width", "800");
    expect(screen.getByRole("link", { name: "content.album: full (cover)" })).toHaveAttribute("href", "/admin/structure/content/album/presentations/full");
    expect(screen.queryByRole("button", { name: "Delete card" })).not.toBeInTheDocument();
    expect(screen.getByText("In use. Choose another size in each place first.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete medium" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/media/renditions/medium", method: "delete" });
  });

  it("changes nothing where the server's settings decide, and shows the server's refusal", () => {
    renderPage(MediaRenditions, listProps({ fixed: true, can_add: false }), { errors: { rendition: "The rendition is in use." } });
    expect(screen.queryByRole("link", { name: "Add a rendition" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Change medium" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Delete/ })).not.toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("The rendition is in use.");
  });
});

describe("Admin/Media/Rendition", () => {
  it("builds a new rendition from steps, sending only what each operation takes", async () => {
    const visits = spyVisits();
    renderPage(MediaRendition, formProps());
    await userEvent.type(screen.getByRole("textbox", { name: "Name" }), "card");
    await userEvent.click(screen.getByRole("button", { name: "Add a step" }));
    const second = within(screen.getByRole("group", { name: "Step 2" }));
    await userEvent.selectOptions(second.getByRole("combobox", { name: "Operation" }), "crop");
    await userEvent.type(second.getByRole("spinbutton", { name: "Height in pixels" }), "200");
    await userEvent.selectOptions(second.getByRole("combobox", { name: "Part that is kept" }), "top");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Format" }), "webp");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/media/renditions", method: "post" });
    expect(sent.data).toEqual({
      name: "card",
      label: "",
      operations: [
        { op: "scale", width: 800, height: null, upscale: false },
        { op: "crop", width: 800, height: 200, anchor: "top" },
      ],
      format: "webp",
      quality: 82,
    });
  });

  it("changes a saved one, reorders and removes steps, and keeps within the most steps", async () => {
    const visits = spyVisits();
    renderPage(MediaRendition, formProps({
      rendition: { name: "card", label: "Card", operations: [scale, { op: "resize", width: 10, height: 20 }, { op: "crop", width: 5, height: 5, anchor: "bottom" }], format: null, quality: 70 },
      sample: { url: "/files/renditions/card/1?s=x", width: 5, height: 5 },
      sample_file: "harbour.png",
    }));
    expect(screen.queryByRole("textbox", { name: "Name" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a step" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Move Step 2 up" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove Step 3" }));
    expect(screen.getByText("Step 3 removed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a step" })).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/media/renditions/card", method: "put" });
    expect(sent.data).toMatchObject({ operations: [{ op: "resize", width: 10, height: 20 }, { op: "scale" }], format: null, quality: 70 });
    expect(screen.getByRole("img", { name: "“harbour.png” as the rendition “card” shows it" })).toBeInTheDocument();
  });

  it("shows the server's errors beside what they are about", () => {
    renderPage(MediaRendition, formProps(), { errors: { name: "taken", "operations.0": "sides", quality: "range" } });
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveAccessibleDescription(/taken/);
    expect(screen.getByRole("group", { name: "Step 1" })).toHaveAccessibleDescription("sides");
    expect(screen.getByRole("spinbutton", { name: "Quality" })).toHaveAccessibleDescription(/range/);
  });
});
