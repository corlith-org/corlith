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
    ...overrides,
  };
}

beforeEach(() => {
  uploadFile.mockReset();
});

describe("Admin/Media/Index", () => {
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
      { entity_type: "content", field: "hero", entity: { id: "0190a000-0000-7000-8000-0000000000aa", title: "Hello world", entity_type: "content" } },
      { entity_type: "content", field: "gallery", entity: null },
    ],
    can_delete: false,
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
    expect(screen.getByText(/An item you may not view/)).toBeInTheDocument();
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
  });
});
