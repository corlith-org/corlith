import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderWithPage } from "../test/harness";
import { Checkbox, DateTimeInput, JsonInput, NumberInput, Select, TextArea, TextInput } from "./inputs";

describe("inputs", () => {
  it("TextInput reports values and supports types", () => {
    const onChange = vi.fn();
    render(<TextInput aria-label="Email" type="email" value="" onValueChange={onChange} />);
    const input = screen.getByRole("textbox", { name: "Email" });
    expect(input).toHaveAttribute("type", "email");
    fireEvent.change(input, { target: { value: "a@b.c" } });
    expect(onChange).toHaveBeenCalledWith("a@b.c");
  });

  it("TextArea reports values", () => {
    const onChange = vi.fn();
    render(<TextArea aria-label="Body" value="x" onValueChange={onChange} />);
    const area = screen.getByRole("textbox", { name: "Body" });
    expect(area).toHaveAttribute("rows", "4");
    fireEvent.change(area, { target: { value: "y" } });
    expect(onChange).toHaveBeenCalledWith("y");
  });

  it("NumberInput parses numbers and empty input", () => {
    const onChange = vi.fn();
    const { rerender } = render(<NumberInput aria-label="Count" integer value={null} onValueChange={onChange} />);
    const input = screen.getByRole("spinbutton", { name: "Count" });
    expect(input).toHaveAttribute("step", "1");
    expect(input).toHaveAttribute("inputmode", "numeric");
    expect(input).toHaveValue(null);
    fireEvent.change(input, { target: { value: "42" } });
    expect(onChange).toHaveBeenLastCalledWith(42);
    rerender(<NumberInput aria-label="Count" value={1.5} onValueChange={onChange} />);
    expect(input).toHaveAttribute("step", "any");
    expect(input).toHaveValue(1.5);
    fireEvent.change(input, { target: { value: "" } });
    expect(onChange).toHaveBeenLastCalledWith(null);
  });

  it("Checkbox reports checked state", async () => {
    const onChange = vi.fn();
    render(<Checkbox aria-label="Agree" checked={false} onCheckedChange={onChange} />);
    await userEvent.click(screen.getByRole("checkbox", { name: "Agree" }));
    expect(onChange).toHaveBeenCalledWith(true);
  });

  it("Select renders options with an optional placeholder", async () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <Select aria-label="Colour" value="" placeholder="- Pick -" options={[{ value: "red", label: "Red" }]} onValueChange={onChange} />,
    );
    expect(screen.getAllByRole("option")).toHaveLength(2);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Colour" }), "red");
    expect(onChange).toHaveBeenCalledWith("red");
    rerender(<Select aria-label="Colour" value="red" options={[{ value: "red", label: "Red" }]} onValueChange={onChange} />);
    expect(screen.getAllByRole("option")).toHaveLength(1);
  });

  it("DateTimeInput converts between RFC 3339 and local time", () => {
    const onChange = vi.fn();
    render(<DateTimeInput aria-label="When" value="2026-05-06T07:08:00Z" onValueChange={onChange} />);
    const input = screen.getByLabelText("When");
    expect(input).toHaveValue("2026-05-06T07:08");
    fireEvent.change(input, { target: { value: "2026-05-07T09:10" } });
    expect(onChange).toHaveBeenLastCalledWith("2026-05-07T09:10:00.000Z");
    fireEvent.change(input, { target: { value: "" } });
    expect(onChange).toHaveBeenLastCalledWith("");
  });
});

it("DateTimeInput reads and writes on the site's clock once it has a zone", () => {
  const onChange = vi.fn();
  renderWithPage(<DateTimeInput aria-label="When" value="2026-05-06T07:08:00Z" onValueChange={onChange} />, { site: { name: "S", time_zone: "Europe/Berlin" } });
  const input = screen.getByLabelText("When");
  expect(input).toHaveValue("2026-05-06T09:08");
  fireEvent.change(input, { target: { value: "2026-12-07T09:10" } });
  expect(onChange).toHaveBeenLastCalledWith("2026-12-07T08:10:00.000Z");
});

describe("JsonInput", () => {
  it("shows the current value and propagates valid JSON", () => {
    const onChange = vi.fn();
    render(<JsonInput id="data" aria-label="Data" value={{ a: 1 }} onValueChange={onChange} />);
    const area = screen.getByRole("textbox", { name: "Data" });
    expect(area).toHaveValue('{\n  "a": 1\n}');
    fireEvent.change(area, { target: { value: "[1, 2]" } });
    expect(onChange).toHaveBeenLastCalledWith([1, 2]);
    fireEvent.change(area, { target: { value: "  " } });
    expect(onChange).toHaveBeenLastCalledWith(null);
    expect(area).toBeValid();
  });

  it("reports invalid JSON inline and through constraint validation, without propagating", () => {
    const onChange = vi.fn();
    render(<JsonInput id="data" aria-label="Data" aria-describedby="hint" value={null} onValueChange={onChange} />);
    const area = screen.getByRole("textbox", { name: "Data" });
    expect(area).toHaveValue("");
    fireEvent.change(area, { target: { value: "{oops" } });
    expect(onChange).not.toHaveBeenCalled();
    expect(area).toBeInvalid();
    expect(area).toHaveAttribute("aria-invalid", "true");
    expect(area.getAttribute("aria-describedby")).toBe("hint data-json-error");
    expect(screen.getByText(/^Invalid JSON/)).toBeInTheDocument();
    fireEvent.change(area, { target: { value: "{}" } });
    expect(area).toBeValid();
    expect(onChange).toHaveBeenLastCalledWith({});
    expect(area.getAttribute("aria-describedby")).toBe("hint");
  });

  it("can require a JSON object", () => {
    const onChange = vi.fn();
    render(<JsonInput id="s" aria-label="Settings" objectOnly value={{}} onValueChange={onChange} />);
    const area = screen.getByRole("textbox", { name: "Settings" });
    fireEvent.change(area, { target: { value: "[1]" } });
    expect(screen.getByText("Must be a JSON object.")).toBeInTheDocument();
    fireEvent.change(area, { target: { value: "null" } });
    expect(screen.getByText("Must be a JSON object.")).toBeInTheDocument();
    fireEvent.change(area, { target: { value: "3" } });
    expect(onChange).not.toHaveBeenCalled();
  });
});
