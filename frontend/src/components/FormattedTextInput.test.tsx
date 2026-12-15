import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { field } from "../test/fixtures";
import type { FieldDefinition, TextFormatChoice } from "../types/contract";
import type { JsonValue } from "../types/json";
import { FormattedTextInput, asFormatted, offeredFormats } from "./FormattedTextInput";

const FORMATS: TextFormatChoice[] = [
  { name: "basic", label: "Basic HTML", permitted: true },
  { name: "plain", label: "Plain text", permitted: true },
  { name: "rich", label: "Rich HTML", permitted: false },
];

function Harness({ initial, definition = field({ name: "body", label: "Body", field_type: "formatted_text" }) }: { initial: JsonValue; definition?: FieldDefinition }) {
  const [value, setValue] = useState<JsonValue>(initial);
  return (
    <>
      <FormattedTextInput field={definition} value={value} onChange={setValue} control={{ id: "body", "aria-label": "Body" }} formats={FORMATS} />
      <output data-testid="value">{JSON.stringify(value)}</output>
    </>
  );
}

function json(response: unknown, status = 200): Response {
  return new Response(JSON.stringify(response), { status, headers: { "Content-Type": "application/json" } });
}

afterEach(() => {
  document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
});

describe("asFormatted and offeredFormats", () => {
  it("read a stored value and the field's formats", () => {
    expect(asFormatted({ value: "x", format: "basic" })).toEqual({ value: "x", format: "basic" });
    for (const value of [null, "x", [], { value: 1, format: "basic" }, { value: "x" }]) {
      expect(asFormatted(value)).toBeNull();
    }
    expect(offeredFormats(field({ settings: { allowed_formats: ["plain"] } }), FORMATS).map((f) => f.name)).toEqual(["plain"]);
    expect(offeredFormats(field(), FORMATS)).toHaveLength(3);
  });
});

describe("FormattedTextInput", () => {
  it("offers the permitted formats and edits text and format", async () => {
    render(<Harness initial={null} />);
    const picker = screen.getByRole("combobox", { name: "Text format" });
    expect(Array.from(picker.querySelectorAll("option")).map((o) => o.textContent)).toEqual(["Basic HTML", "Plain text"]);
    await userEvent.type(screen.getByRole("textbox", { name: "Body" }), "Hi");
    expect(screen.getByTestId("value")).toHaveTextContent('{"value":"Hi","format":"basic"}');
    await userEvent.selectOptions(picker, "plain");
    expect(screen.getByTestId("value")).toHaveTextContent('{"value":"Hi","format":"plain"}');
  });

  it("keeps a stored format the user may not write in, marked", () => {
    render(<Harness initial={{ value: "<p>x</p>", format: "rich" }} />);
    const picker = screen.getByRole("combobox", { name: "Text format" });
    expect(picker).toHaveValue("rich");
    expect(screen.getByRole("option", { name: "Rich HTML (you may not write in it)" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Body" })).toHaveValue("<p>x</p>");
  });

  it("shows the server's preview through FormattedText, and hides it once the text changes", async () => {
    document.cookie = "XSRF-TOKEN=tok; path=/";
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(json({ html: { safe_html: "<p><strong>bold</strong></p>" } }));
    render(<Harness initial={{ value: "<b>bold</b><script>x</script>", format: "basic" }} />);
    await userEvent.click(screen.getByRole("button", { name: "Preview" }));
    const preview = await screen.findByRole("region", { name: "Preview of Body" });
    expect(preview.querySelector("strong")).toHaveTextContent("bold");
    const [url, init] = fetch.mock.calls[0] ?? [];
    expect(url).toBe("/admin/text/preview");
    expect(init?.method).toBe("POST");
    expect(init?.headers).toMatchObject({ "X-XSRF-TOKEN": "tok", Accept: "application/json" });
    expect(init?.body).toBe(JSON.stringify({ format: "basic", value: "<b>bold</b><script>x</script>" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Body" }), "!");
    expect(screen.queryByRole("region", { name: "Preview of Body" })).not.toBeInTheDocument();
  });

  it("reports a refused or malformed preview", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(json({ error: { code: "validation", message: "Invalid", fields: { value: ["Too many previews in a short time; wait a moment."] } } }, 422))
      .mockResolvedValueOnce(json({ error: { code: "forbidden", message: "you may not use it" } }, 403))
      .mockResolvedValueOnce(json({ html: "<p>not SafeHtml</p>" }))
      .mockRejectedValueOnce(new TypeError("offline"));
    render(<Harness initial={{ value: "x", format: "basic" }} />);
    const button = screen.getByRole("button", { name: "Preview" });
    for (const message of [
      "Too many previews in a short time; wait a moment.",
      "you may not use it",
      "The preview could not be loaded.",
      "The preview could not be loaded.",
    ]) {
      await userEvent.click(button);
      await waitFor(() => {
        expect(screen.getByRole("alert")).toHaveTextContent(message);
      });
    }
    expect(screen.queryByRole("region")).not.toBeInTheDocument();
  });

  it("cannot preview without a format", () => {
    render(
      <FormattedTextInput
        field={field({ field_type: "formatted_text", settings: { allowed_formats: ["rich"] } })}
        value={null}
        onChange={() => undefined}
        control={{ id: "x" }}
        formats={FORMATS}
      />,
    );
    expect(screen.getByRole("button", { name: "Preview" })).toBeDisabled();
  });
});
