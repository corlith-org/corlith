import { router } from "@inertiajs/react";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StreamError } from "../../../lib/stream";
import { FILE_ID, fileView, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { FileView, MediaIndexProps, MediaRow, MediaShowProps } from "../../../types/contract";
import MediaIndex from "./Index";
import MediaShow from "./Show";

const uploadFile = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/upload", async (original) => ({ ...(await original<Record<string, unknown>>()), uploadFile }));

const row = (overrides: Partial<MediaRow> = {}): MediaRow => ({ ...fileView(), owner: "editor", usage: 2, ...overrides });

function indexProps(overrides: Partial<MediaIndexProps> = {}): MediaIndexProps {
  return {
    files: {
      items: [
        row(),
        row({ id: "0190a000-0000-7000-8000-0000000000f2", filename: "report.pdf", mime: "application/pdf", image: false, size: 3 * 1024 * 1024, visibility: "private", owner: null, usage: 1 }),
      ],
      total: 2,
      limit: 20,
      offset: 0,
    },
    upload: uploadRules(),
    all_files: true,
    suggested_renditions: null,
    films: null,
    ...overrides,
  };
}

beforeEach(() => {
  uploadFile.mockReset();
});

describe("Admin/Media/Index", () => {
  it("allows films of outside services one by one", async () => {
    const visits = spyVisits();
    renderPage(
      MediaIndex,
      indexProps({
        films: [
          { id: "youtube", name: "YouTube", host: "www.youtube-nocookie.com", allowed: false },
          { id: "vimeo", name: "Vimeo", host: "player.vimeo.com", allowed: true },
        ],
      }),
    );
    const form = screen.getByRole("form", { name: "Films of outside services" });
    expect(within(form).getByRole("checkbox", { name: "Vimeo" })).toBeChecked();
    await userEvent.click(within(form).getByRole("checkbox", { name: "YouTube" }));
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ method: "put", url: "/admin/media/films", data: { services: ["vimeo", "youtube"] } });
  });
  it("suggests smaller copies of pictures where the site makes none", () => {
    renderPage(MediaIndex, indexProps({ suggested_renditions: "[media]\nrenditions = []" }));
    expect(screen.getByText("Visitors load every picture in full size")).toBeInTheDocument();
    expect(screen.getByText(/renditions = \[\]/)).toBeInTheDocument();
  });

  it("lists the library with previews, sizes, visibility, owners and usage", () => {
    renderPage(MediaIndex, indexProps());
    expect(document.title).toBe("Media");
    expect(screen.getByText("Every uploaded file.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "photo.png" })).toHaveAttribute("href", `/admin/media/${FILE_ID}`);
    const photo = screen.getByRole("row", { name: /photo\.png/ });
    expect(photo.querySelector("img")).toHaveAttribute("src", `/files/${FILE_ID}`);
    expect(within(photo).getByText("2 times")).toBeInTheDocument();
    expect(within(photo).getByText("2 KB")).toBeInTheDocument();
    const report = screen.getByRole("row", { name: /report\.pdf/ });
    expect(report.querySelector("img")).toBeNull();
    expect(within(report).getByText("private")).toBeInTheDocument();
    expect(within(report).getByText("3 MB")).toBeInTheDocument();
    expect(within(report).getByText("1 time")).toBeInTheDocument();
    expect(within(report).getByText("—")).toBeInTheDocument();
  });

  it("describes a user's own library, and an empty one, and pages through the rest", () => {
    renderPage(MediaIndex, indexProps({ all_files: false, files: { items: [], total: 0, limit: 20, offset: 0 } }));
    expect(screen.getByText("The files you uploaded.")).toBeInTheDocument();
    expect(screen.getByText("No files have been uploaded yet.")).toBeInTheDocument();
  });

  it("links the next page", () => {
    renderPage(MediaIndex, indexProps({ files: { ...indexProps().files, total: 40 } }));
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/media?offset=20");
  });

  it("uploads with the chosen visibility, shows progress and reloads the page", async () => {
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    let finish: (view: FileView) => void = () => undefined;
    let progress: (fraction: number) => void = () => undefined;
    uploadFile.mockImplementation((_rules: unknown, _file: File, options: { onProgress: (fraction: number) => void }) => {
      progress = options.onProgress;
      return new Promise<FileView>((resolve) => {
        finish = resolve;
      });
    });
    renderPage(MediaIndex, indexProps());
    const file = new File([new Uint8Array(3)], "new.png", { type: "image/png" });
    expect(screen.getByLabelText("File")).toHaveAttribute("accept", ".png,.jpg,.pdf");
    await userEvent.upload(screen.getByLabelText("File"), file);
    await userEvent.selectOptions(screen.getByLabelText("Visibility"), "private");
    await userEvent.click(screen.getByRole("button", { name: "Upload" }));
    const bar = await screen.findByRole("progressbar", { name: "Upload progress" });
    expect(uploadFile.mock.lastCall?.[2]).toMatchObject({ visibility: "private" });
    expect(screen.getByRole("button", { name: "Upload" })).toBeDisabled();
    act(() => {
      progress(0.25);
    });
    expect(bar).toHaveAttribute("value", "0.25");
    await act(async () => {
      finish(fileView({ filename: "new.png" }));
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(reload).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Uploaded new.png.");
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
  });

  it("asks for a file, refuses plain mistakes locally and shows the server's reason", async () => {
    const user = userEvent.setup({ applyAccept: false });
    const reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
    renderPage(MediaIndex, indexProps({ upload: uploadRules({ max_bytes: 3 }) }));
    fireEvent.submit(screen.getByRole("form", { name: "Upload a file" }));
    expect(await screen.findByText("Choose a file to upload.")).toBeInTheDocument();

    await user.upload(screen.getByLabelText("File"), new File([new Uint8Array(9)], "big.png"));
    await user.click(screen.getByRole("button", { name: "Upload" }));
    expect(await screen.findByText(/accepts files up to 3 bytes/)).toBeInTheDocument();

    await user.upload(screen.getByLabelText("File"), new File(["x"], "a.png"));
    uploadFile.mockRejectedValueOnce(new StreamError("Refused.", 422, { file: ["The contents are not a PNG."] }));
    await user.click(screen.getByRole("button", { name: "Upload" }));
    expect(await screen.findByText("The contents are not a PNG.")).toBeInTheDocument();
    expect(screen.getByLabelText("File")).toHaveAccessibleDescription(/The contents are not a PNG\./);
    expect(reload).not.toHaveBeenCalled();
  });

  it("offers no upload form to someone who may only view", () => {
    renderPage(MediaIndex, indexProps({ upload: uploadRules({ allowed: false }) }));
    expect(screen.queryByRole("form", { name: "Upload a file" })).not.toBeInTheDocument();
    expect(screen.getByText(/You may not upload files/)).toBeInTheDocument();
  });
});

function showProps(overrides: Partial<MediaShowProps> = {}): MediaShowProps {
  return {
    file: fileView(),
    owner: "editor",
    status: "permanent",
    sha256: "ab".repeat(32),
    usage: [
      { kind: "field", live: true, field: "Hero image", name: null, entity: { id: "0190a000-0000-7000-8000-0000000000aa", title: "Hello world", entity_type: "content" } },
      { kind: "hidden", live: true, field: null, name: null, entity: null },
    ],
    can_delete: false,
    can_purge: false,
    usage_more: 0,
    cache_minutes: 5,
    same_content: [],
    ...overrides,
  };
}

describe("Admin/Media/Show", () => {
  it("shows the metadata, a preview and where the file is used", () => {
    renderPage(MediaShow, showProps());
    expect(document.title).toBe("photo.png");
    expect(screen.getByRole("img", { name: "Preview of photo.png" })).toHaveAttribute("src", `/files/${FILE_ID}`);
    expect(screen.getByText("640 × 480 pixels")).toBeInTheDocument();
    expect(screen.getByText("Permanent")).toBeInTheDocument();
    expect(screen.getByText("ab".repeat(32))).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Hello world" })).toHaveAttribute("href", "/admin/content/content/0190a000-0000-7000-8000-0000000000aa/edit");
    expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual(["Hello world (field Hero image)", "Something you may not see uses the file"]);
    expect(screen.getByRole("link", { name: "Back to the media library" })).toHaveAttribute("href", "/admin/media");
  });

  it("disables deleting while content uses the file, and says why", () => {
    renderPage(MediaShow, showProps());
    expect(screen.getByRole("button", { name: "Delete photo.png" })).toBeDisabled();
    expect(screen.getByRole("note")).toHaveTextContent("cannot be deleted while content uses it");
  });

  it("deletes after confirmation through Inertia", async () => {
    const visits = spyVisits();
    renderPage(
      MediaShow,
      showProps({ can_delete: true, usage: [], status: "temporary", owner: null, file: fileView({ image: false, width: null, height: null, filename: "a.pdf", mime: "application/pdf" }) }),
    );
    expect(screen.getByText("Nothing uses this file.")).toBeInTheDocument();
    expect(screen.getByText(/^Temporary/)).toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(screen.queryByText("Dimensions")).not.toBeInTheDocument();
    expect(screen.queryByRole("note")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete a.pdf" }));
    await userEvent.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Delete", hidden: true }));
    expect(visit(visits)).toMatchObject({ url: `/admin/media/${FILE_ID}`, method: "delete" });
    expect(screen.queryByRole("button", { name: /^Erase/ })).not.toBeInTheDocument();
  });

  it("names every kind of place as the user may see it, and says which keep the file only", () => {
    const item = { id: "0190a000-0000-7000-8000-0000000000aa", title: "Hello world", entity_type: "content" };
    renderPage(
      MediaShow,
      showProps({
        usage: [
          { kind: "text", live: true, field: null, name: null, entity: item },
          { kind: "text", live: false, field: null, name: null, entity: item },
          { kind: "revision", live: false, field: null, name: null, entity: item },
          { kind: "working_copy", live: false, field: null, name: null, entity: item },
          { kind: "working_copy", live: false, field: null, name: null, entity: null },
          { kind: "configuration", live: true, field: null, name: "theme.settings.plain", entity: null },
          { kind: "configuration", live: true, field: null, name: null, entity: null },
          { kind: "key_value", live: true, field: null, name: null, entity: null },
          { kind: "redirect", live: true, field: null, name: "/leaflet", entity: null },
          { kind: "redirect", live: true, field: null, name: null, entity: null },
          { kind: "hidden", live: false, field: null, name: null, entity: null },
          { kind: "field", live: true, field: null, name: null, entity: item },
        ],
      }),
    );
    expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "Hello world (its text names the file)",
      "Hello world (its text names the file; written by someone who could not attach it, so it does not stop deleting it)",
      "Hello world (one of its revisions names the file; it does not stop deleting it)",
      "Hello world (an unsaved working copy names the file; it does not stop deleting it)",
      "Your unsaved working copy of a new item (it does not stop deleting the file)",
      "The site's configuration: theme.settings.plain",
      "The site's configuration",
      "Data a module or plugin stored",
      "A redirect from /leaflet",
      "A redirect",
      "Something you may not see names the file (it does not stop deleting it)",
      "Hello world (field )",
    ]);
  });

  it("erases after confirmation, saying what is left without it and how long caches keep it", async () => {
    const visits = spyVisits();
    renderPage(MediaShow, showProps({ can_purge: true }));
    await userEvent.click(screen.getByRole("button", { name: "Erase photo.png whatever names it" }));
    const dialog = within(screen.getByRole("dialog", { hidden: true, name: "Erase “photo.png”?" }));
    expect(dialog.getByText(/The 2 places listed below will show a missing image or a link that leads nowhere where it was/)).toBeInTheDocument();
    expect(dialog.getByText(/may be shown for up to 5 minutes more; backups are not reached/)).toBeInTheDocument();
    expect(dialog.queryByText(/for good/)).not.toBeInTheDocument();
    await userEvent.click(dialog.getByRole("button", { name: "Erase", hidden: true }));
    expect(visit(visits)).toMatchObject({ url: `/admin/media/${FILE_ID}/purge`, method: "post" });
  });

  it("says when nothing names the file it erases", async () => {
    renderPage(MediaShow, showProps({ can_purge: true, can_delete: true, usage: [], cache_minutes: 1 }));
    await userEvent.click(screen.getByRole("button", { name: "Erase photo.png whatever names it" }));
    const dialog = within(screen.getByRole("dialog", { hidden: true, name: "Erase “photo.png”?" }));
    expect(dialog.getByText(/Nothing names it now/)).toBeInTheDocument();
    expect(dialog.getByText(/for up to 1 minute more/)).toBeInTheDocument();
  });

  it("says when one place names the file it erases", async () => {
    renderPage(MediaShow, showProps({ can_purge: true, usage: [{ kind: "hidden", live: true, field: null, name: null, entity: null }] }));
    await userEvent.click(screen.getByRole("button", { name: "Erase photo.png whatever names it" }));
    expect(within(screen.getByRole("dialog", { hidden: true, name: "Erase “photo.png”?" })).getByText(/The place listed below will show a missing image/)).toBeInTheDocument();
  });

  it("tells the deleter how many places they may not see name the file", async () => {
    renderPage(
      MediaShow,
      showProps({
        can_delete: true,
        usage: [
          { kind: "hidden", live: false, field: null, name: null, entity: null },
          { kind: "hidden", live: false, field: null, name: null, entity: null },
        ],
      }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Delete photo.png" }));
    expect(within(screen.getByRole("dialog", { hidden: true })).getByText(/2 places you may not see name this file; they will be left without it/)).toBeInTheDocument();
  });

  it("counts the places past those listed among those the deleter may not see", async () => {
    renderPage(
      MediaShow,
      showProps({ can_delete: true, usage: [{ kind: "hidden", live: false, field: null, name: null, entity: null }], usage_more: 150 }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Delete photo.png" }));
    expect(within(screen.getByRole("dialog", { hidden: true })).getByText(/151 places you may not see name this file/)).toBeInTheDocument();
  });

  it("tells the deleter of one place they may not see", async () => {
    renderPage(MediaShow, showProps({ can_delete: true, usage: [{ kind: "hidden", live: false, field: null, name: null, entity: null }] }));
    await userEvent.click(screen.getByRole("button", { name: "Delete photo.png" }));
    expect(within(screen.getByRole("dialog", { hidden: true })).getByText(/One place you may not see names this file/)).toBeInTheDocument();
  });

  it("says how many more places name the file than are listed, and counts them when erasing", async () => {
    renderPage(MediaShow, showProps({ can_purge: true, usage_more: 120 }));
    expect(screen.getByText("…and 120 more places.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Erase photo.png whatever names it" }));
    expect(within(screen.getByRole("dialog", { hidden: true, name: "Erase “photo.png”?" })).getByText(/The 122 places listed below/)).toBeInTheDocument();
  });

  it("lists identical files to erase each from its own page", () => {
    renderPage(
      MediaShow,
      showProps({
        can_purge: true,
        same_content: [
          { id: "0190a000-0000-7000-8000-0000000000bb", filename: "copy.png", owner: "bob" },
          { id: "0190a000-0000-7000-8000-0000000000cc", filename: "orphan.png", owner: null },
        ],
      }),
    );
    const section = within(screen.getByRole("region", { name: "Identical files" }));
    expect(section.getByRole("link", { name: "copy.png" })).toHaveAttribute("href", "/admin/media/0190a000-0000-7000-8000-0000000000bb");
    expect(section.getAllByRole("listitem").map((item) => item.textContent)).toEqual(["copy.png (bob)", "orphan.png"]);
  });
});
