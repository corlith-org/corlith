import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { select } from "../lib/composition";
import type { Run } from "../types/contract";
import { RunEditor, type RunEditorProps } from "./RunEditor";

const RULES: RunEditorProps["rules"] = {
  marks: { strong: true, emphasis: true, code: false },
  links: { schemes: ["https"], relative: true },
};

function Harness(props: Partial<RunEditorProps> & { initial?: Run[]; seen?: (runs: Run[]) => void }) {
  const [runs, setRuns] = useState<Run[]>(props.initial ?? [{ text: "hello world" }]);
  return (
    <RunEditor
      id="t"
      label="Text"
      rules={RULES}
      {...props}
      runs={runs}
      onChange={(next) => {
        setRuns(next);
        props.seen?.(next);
      }}
    />
  );
}

const box = () => screen.getByRole("textbox", { name: "Text" });

describe("RunEditor", () => {
  it("applies a mark to the selection through the runs, and asks for a selection first", async () => {
    const seen = vi.fn();
    const announce = vi.fn();
    render(<Harness seen={seen} announce={announce} />);
    await userEvent.click(screen.getByRole("button", { name: /Strong/ }));
    expect(announce).toHaveBeenCalledWith("Select some text first.");
    select(box(), 0, 5);
    fireEvent.keyDown(box(), { key: "b", ctrlKey: true });
    expect(seen).toHaveBeenLastCalledWith([{ text: "hello", marks: ["strong"] }, { text: " world" }]);
    expect(screen.getByRole("button", { name: /Code/ })).toBeDisabled();
  });

  it("swallows underline and unknown formatting shortcuts, and formatting input events", () => {
    const seen = vi.fn();
    render(<Harness seen={seen} />);
    expect(fireEvent.keyDown(box(), { key: "u", ctrlKey: true })).toBe(false);
    expect(fireEvent.keyDown(box(), { key: "x", ctrlKey: true })).toBe(true);
    const input = (inputType: string) => box().dispatchEvent(new InputEvent("beforeinput", { inputType, bubbles: true, cancelable: true }));
    expect(["formatBold", "insertFromDrop", "insertFromPaste", "insertParagraph"].map(input)).toEqual([false, false, false, false]);
    expect(input("insertText")).toBe(true);
    expect(seen).not.toHaveBeenCalled();
  });

  it("adds, rejects and removes a link", async () => {
    const seen = vi.fn();
    const announce = vi.fn();
    render(<Harness seen={seen} announce={announce} />);
    fireEvent.keyDown(box(), { key: "k", ctrlKey: true });
    expect(announce).toHaveBeenCalledWith("Select the text to link first.");
    select(box(), 0, 5);
    fireEvent.keyDown(box(), { key: "k", ctrlKey: true });
    const address = screen.getByRole("textbox", { name: "Link address" });
    await userEvent.type(address, "javascript:alert(1){Enter}");
    expect(screen.getByRole("alert")).toHaveTextContent(/Use a web address/);
    expect(seen).not.toHaveBeenCalled();
    await userEvent.clear(address);
    await userEvent.type(address, "https://example.org/{Enter}");
    expect(seen).toHaveBeenLastCalledWith([{ text: "hello", link: "https://example.org/" }, { text: " world" }]);
    expect(announce).toHaveBeenLastCalledWith("Link added.");

    select(box(), 0, 5);
    await userEvent.click(screen.getByRole("button", { name: /Link \(Ctrl\+K\)/ }));
    await userEvent.click(screen.getByRole("button", { name: "Remove link" }));
    expect(announce).toHaveBeenLastCalledWith("Link removed.");
    expect(screen.queryByRole("group", { name: "Link address" })).toBeNull();
  });

  it("closes the link form on Escape and when the form's button applies a value", async () => {
    render(<Harness />);
    select(box(), 0, 5);
    fireEvent.keyDown(box(), { key: "k", ctrlKey: true });
    await userEvent.type(screen.getByRole("textbox", { name: "Link address" }), "x{Escape}");
    expect(screen.queryByRole("group", { name: "Link address" })).toBeNull();
    select(box(), 0, 5);
    fireEvent.keyDown(box(), { key: "k", ctrlKey: true });
    await userEvent.type(screen.getByRole("textbox", { name: "Link address" }), "/about");
    await userEvent.click(screen.getByRole("button", { name: "Apply link" }));
    expect(screen.queryByRole("group", { name: "Link address" })).toBeNull();
  });

  it("offers no link button when the format allows no links", () => {
    render(<Harness rules={{ marks: RULES.marks, links: { schemes: [], relative: false } }} />);
    expect(screen.getByRole("button", { name: /Link \(Ctrl\+K\)/ })).toBeDisabled();
    select(box(), 0, 5);
    fireEvent.keyDown(box(), { key: "k", ctrlKey: true });
    expect(screen.queryByRole("group", { name: "Link address" })).toBeNull();
  });

  it("splits at the caret on Enter, or breaks the line without a handler or with Shift", () => {
    const onEnter = vi.fn();
    const { unmount } = render(<Harness onEnter={onEnter} />);
    select(box(), 5);
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(onEnter).toHaveBeenCalledWith([{ text: "hello" }], [{ text: " world" }]);
    fireEvent.keyDown(box(), { key: "Enter", shiftKey: true });
    expect(onEnter).toHaveBeenCalledTimes(1);
    unmount();

    const seen = vi.fn();
    render(<Harness seen={seen} />);
    select(box(), 5);
    fireEvent.keyDown(box(), { key: "Enter" });
    expect(seen).toHaveBeenLastCalledWith([{ text: "hello\n world" }]);
  });

  it("reports Backspace and slash in an empty text only", () => {
    const onBackspaceEmpty = vi.fn();
    const onSlash = vi.fn();
    const { unmount } = render(<Harness initial={[]} onBackspaceEmpty={onBackspaceEmpty} onSlash={onSlash} />);
    fireEvent.keyDown(box(), { key: "Backspace" });
    fireEvent.keyDown(box(), { key: "/" });
    expect(onBackspaceEmpty).toHaveBeenCalledTimes(1);
    expect(onSlash).toHaveBeenCalledTimes(1);
    unmount();
    const full = vi.fn();
    render(<Harness onBackspaceEmpty={full} onSlash={full} />);
    fireEvent.keyDown(box(), { key: "Backspace" });
    fireEvent.keyDown(box(), { key: "/" });
    expect(full).not.toHaveBeenCalled();
  });

  it("inserts pasted and dropped text as plain text only", () => {
    const seen = vi.fn();
    render(<Harness seen={seen} />);
    select(box(), 5);
    fireEvent.paste(box(), { clipboardData: { getData: (type: string) => (type === "text/plain" ? "<b>X</b>" : "<b>html</b>") } });
    expect(seen).toHaveBeenLastCalledWith([{ text: "hello<b>X</b> world" }]);
    fireEvent.drop(box(), { dataTransfer: { getData: () => "!" } });
    expect(seen.mock.calls.at(-1)?.[0]).toEqual([{ text: expect.stringContaining("!") as string }]);
  });

  it("pastes nothing the server would refuse: no tabs, control characters or foreign line ends", () => {
    const seen = vi.fn();
    render(<Harness seen={seen} />);
    select(box(), 5);
    fireEvent.paste(box(), { clipboardData: { getData: () => "\ta\u0007b\r\nc" } });
    expect(seen).toHaveBeenLastCalledWith([{ text: "hello ab\nc world" }]);
  });

  it("reads typed text back as runs on input and on blur only when it changed", () => {
    const seen = vi.fn();
    render(<Harness seen={seen} />);
    fireEvent.blur(box());
    expect(seen).not.toHaveBeenCalled();
    box().textContent = "typed";
    fireEvent.input(box());
    expect(seen).toHaveBeenLastCalledWith([{ text: "typed" }]);
  });
});
