import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FILE_ID, field, fileView, uploadRules } from "../test/fixtures";
import { StreamError } from "../lib/stream";
import type { FieldDefinition, FileView, UploadRules } from "../types/contract";
import type { JsonValue } from "../types/json";
import { asMediaValue } from "./FileInput";
import { FieldInput } from "./FieldInput";

const uploadFile = vi.hoisted(() => vi.fn());
vi.mock("../lib/upload", async (original) => ({ ...(await original<Record<string, unknown>>()), uploadFile }));

const IMAGE = field({ name: "photo", label: "Photo", field_type: "image" });
const FILE = field({ name: "doc", label: "Document", field_type: "file" });

function Controlled({
  def,
  initial,
  media = {},
  upload = uploadRules(),
  spy,
  errors = {},
}: {
  def: FieldDefinition;
  initial: JsonValue;
  media?: Record<string, FileView>;
  upload?: UploadRules;
  spy?: (value: JsonValue) => void;
  errors?: Record<string, string>;
}) {
  const [value, setValue] = useState<JsonValue>(initial);
  return (
    <FieldInput
      field={def}
      value={value}
      media={media}
      upload={upload}
      errors={errors}
      onChange={(next) => {
        setValue(next);
        spy?.(next);
      }}
    />
  );
}

const png = () => new File([new Uint8Array(4)], "new.png", { type: "image/png" });

beforeEach(() => {
  uploadFile.mockReset();
});

describe("FileInput", () => {
  it("shows an image's thumbnail with its alternative text, and the alt input", async () => {
    const spy = vi.fn();
    render(<Controlled def={IMAGE} initial={{ file_id: FILE_ID, alt: "A cat" }} media={{ [FILE_ID]: fileView() }} spy={spy} />);
    const thumb = screen.getByRole("img", { name: "A cat" });
    expect(thumb).toHaveAttribute("src", `/files/${FILE_ID}`);
    expect(screen.getByRole("link", { name: "photo.png" })).toHaveAttribute("href", `/files/${FILE_ID}`);
    const alt = screen.getByRole("textbox", { name: "Alternative text" });
    expect(alt).toBeRequired();
    await userEvent.type(alt, "!");
    expect(spy).toHaveBeenLastCalledWith({ file_id: FILE_ID, alt: "A cat!" });
    await userEvent.clear(alt);
    expect(spy).toHaveBeenLastCalledWith({ file_id: FILE_ID });
  });

  it("does not require alternative text when the field says so", () => {
    render(<Controlled def={{ ...IMAGE, settings: { alt_required: false } }} initial={{ file_id: FILE_ID }} media={{ [FILE_ID]: fileView() }} />);
    expect(screen.getByRole("textbox", { name: "Alternative text" })).not.toBeRequired();
  });

  it("shows a file as a link with an optional description", async () => {
    const spy = vi.fn();
    const pdf = fileView({ filename: "report.pdf", mime: "application/pdf", image: false, width: null, height: null, size: 5000 });
    render(<Controlled def={FILE} initial={{ file_id: FILE_ID }} media={{ [FILE_ID]: pdf }} spy={spy} />);
    expect(screen.getByRole("link", { name: "report.pdf" })).toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Alternative text" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: "Description" }), "Q3");
    expect(spy).toHaveBeenLastCalledWith({ file_id: FILE_ID, description: "Q3" });
  });

  it("shows the file id when the file is unknown, and nothing for an empty value", () => {
    const { unmount } = render(<Controlled def={FILE} initial={{ file_id: FILE_ID }} />);
    expect(screen.getByText(`File ${FILE_ID}`)).toBeInTheDocument();
    unmount();
    render(<Controlled def={FILE} initial={null} />);
    expect(screen.queryByRole("button", { name: /Remove/ })).not.toBeInTheDocument();
    expect(screen.getByLabelText("Document")).toHaveAttribute("type", "file");
  });

  it("removes the current file", async () => {
    const spy = vi.fn();
    render(<Controlled def={IMAGE} initial={{ file_id: FILE_ID, alt: "x" }} media={{ [FILE_ID]: fileView() }} spy={spy} />);
    await userEvent.click(screen.getByRole("button", { name: "Remove the file from Photo" }));
    expect(spy).toHaveBeenCalledWith(null);
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
  });

  it("uploads a chosen file, shows progress, then the new file, and asks for alt text", async () => {
    const spy = vi.fn();
    let finish: (view: FileView) => void = () => undefined;
    let progress: (fraction: number) => void = () => undefined;
    uploadFile.mockImplementation((_rules: UploadRules, _file: File, options: { onProgress: (fraction: number) => void }) => {
      progress = options.onProgress;
      return new Promise<FileView>((resolve) => {
        finish = resolve;
      });
    });
    render(<Controlled def={IMAGE} initial={null} spy={spy} />);
    const input = screen.getByLabelText("Photo");
    expect(input).toHaveAttribute("accept", ".png,.jpg,.pdf");
    await userEvent.upload(input, png());
    const bar = await screen.findByRole("progressbar", { name: "Uploading new.png" });
    expect(screen.getByRole("status")).toHaveTextContent("Uploading new.png.");
    expect(input).toBeDisabled();
    act(() => {
      progress(0.5);
    });
    expect(bar).toHaveAttribute("value", "0.5");
    const stored = fileView({ id: "0190a000-0000-7000-8000-0000000000f2", filename: "file.png", url: "/files/new" });
    await act(async () => {
      finish(stored);
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(document.querySelector("img")).toHaveAttribute("src", "/files/new");
    });
    expect(spy).toHaveBeenCalledWith({ file_id: stored.id });
    expect(screen.getByRole("status")).toHaveTextContent("Uploaded new.png.");
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Alternative text" })).toBeRequired();
  });

  it("announces the reason on the file when the server refuses it", async () => {
    uploadFile.mockRejectedValue(new StreamError("Refused.", 422, { file: ["This is not a PNG."] }));
    render(<Controlled def={IMAGE} initial={null} />);
    await userEvent.upload(screen.getByLabelText("Photo"), png());
    expect(await screen.findByRole("alert")).toHaveTextContent("This is not a PNG.");
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Photo")).toBeEnabled();
  });

  it("falls back to a generic message for an unexpected failure", async () => {
    uploadFile.mockRejectedValue(new Error("boom"));
    render(<Controlled def={FILE} initial={null} />);
    await userEvent.upload(screen.getByLabelText("Document"), png());
    expect(await screen.findByRole("alert")).toHaveTextContent("The upload failed.");
  });

  it("refuses before sending what is plainly too big or of another kind", async () => {
    const user = userEvent.setup({ applyAccept: false });
    render(<Controlled def={FILE} initial={null} upload={uploadRules({ max_bytes: 3 })} />);
    await user.upload(screen.getByLabelText("Document"), png());
    expect(await screen.findByRole("alert")).toHaveTextContent("accepts files up to 3 bytes");
    await user.upload(screen.getByLabelText("Document"), new File(["x"], "run.exe"));
    expect(screen.getByRole("alert")).toHaveTextContent("not accepted");
    expect(uploadFile).not.toHaveBeenCalled();
  });

  it("does not attach an uploaded file that is not an image to an image field", async () => {
    uploadFile.mockResolvedValue(fileView({ filename: "doc.pdf", image: false }));
    const spy = vi.fn();
    render(<Controlled def={IMAGE} initial={null} spy={spy} />);
    await userEvent.upload(screen.getByLabelText("Photo"), new File(["x"], "doc.pdf"));
    expect(await screen.findByRole("alert")).toHaveTextContent("doc.pdf is not an image");
    expect(spy).not.toHaveBeenCalled();
  });

  it("ignores a cancelled file dialog", async () => {
    render(<Controlled def={FILE} initial={null} />);
    await userEvent.upload(screen.getByLabelText("Document"), []);
    expect(uploadFile).not.toHaveBeenCalled();
  });

  it("offers no upload control to a user who may not upload, but still shows the file", () => {
    render(
      <Controlled
        def={IMAGE}
        initial={{ file_id: FILE_ID, alt: "A cat" }}
        media={{ [FILE_ID]: fileView() }}
        upload={uploadRules({ allowed: false })}
      />,
    );
    expect(screen.getByText(/You may not upload files/)).toBeInTheDocument();
    expect(document.querySelector('input[type="file"]')).toBeNull();
    expect(screen.getByRole("img", { name: "A cat" })).toBeInTheDocument();
  });

  it("marks the picker required only while nothing is attached", () => {
    const { unmount } = render(<Controlled def={{ ...FILE, required: true }} initial={null} />);
    expect(screen.getByLabelText("Document")).toBeRequired();
    unmount();
    render(<Controlled def={{ ...FILE, required: true }} initial={{ file_id: FILE_ID }} />);
    expect(document.querySelector('input[type="file"]')).not.toBeRequired();
  });

  it("works in a multi-valued field", async () => {
    const spy = vi.fn();
    render(
      <Controlled
        def={{ ...IMAGE, cardinality: null }}
        initial={[{ file_id: FILE_ID, alt: "One" }, null]}
        media={{ [FILE_ID]: fileView() }}
        spy={spy}
        errors={{ "fields.photo.1": "Missing." }}
      />,
    );
    expect(screen.getByRole("img", { name: "One" })).toBeInTheDocument();
    expect(screen.getByLabelText("Photo item 2")).toHaveAttribute("type", "file");
    expect(screen.getByLabelText("Photo item 2")).toHaveAccessibleDescription("Missing.");
    expect(screen.getByRole("textbox", { name: "Alternative text of Photo item 1" })).toHaveValue("One");
    await userEvent.click(screen.getByRole("button", { name: "Add another Photo" }));
    expect(spy).toHaveBeenLastCalledWith([{ file_id: FILE_ID, alt: "One" }, null, null]);
  });
});

describe("asMediaValue", () => {
  it("accepts only objects with a file id, keeping the optional text parts", () => {
    expect(asMediaValue({ file_id: "a", alt: "x", title: "t", description: "d", extra: 1 })).toEqual({ file_id: "a", alt: "x", title: "t", description: "d" });
    expect(asMediaValue({ file_id: "a", alt: 3 })).toEqual({ file_id: "a" });
    for (const bad of [null, "a", [], {}, { file_id: "" }, { file_id: 3 }]) {
      expect(asMediaValue(bad)).toBeNull();
    }
  });
});
