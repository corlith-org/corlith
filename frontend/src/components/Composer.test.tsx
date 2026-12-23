import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { select } from "../lib/composition";
import type { CompositionRules, OfferedKind, Part, UploadRules } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Composer } from "./Composer";

const KINDS: OfferedKind[] = [
  { name: "paragraph", label: "Paragraph", container: false, inline: true, settings: null },
  { name: "heading", label: "Heading", container: false, inline: true, settings: { levels: [2, 3] } },
  { name: "list", label: "List", container: false, inline: true, settings: null },
  { name: "quote", label: "Quote", container: false, inline: true, settings: null },
  { name: "code", label: "Code", container: false, inline: false, settings: null },
  { name: "separator", label: "Separator", container: false, inline: false, settings: null },
  { name: "table", label: "Table", container: false, inline: true, settings: null },
  { name: "group", label: "Group", container: true, inline: false, settings: null },
  { name: "columns", label: "Columns", container: true, inline: false, settings: null },
];

const RULES: CompositionRules = {
  kinds: KINDS,
  format: "basic",
  permitted: true,
  marks: { strong: true, emphasis: true, code: false },
  links: { schemes: ["https"], relative: true },
  max_parts: 50,
  max_depth: 3,
};

const UPLOAD: UploadRules = { allowed: false, max_bytes: 0, types: [], extensions: [], url: "" };

function Harness({ initial, rules = RULES, onValue }: { initial: Part[]; rules?: CompositionRules; onValue?: (value: JsonValue) => void }) {
  const [value, setValue] = useState<JsonValue>({ parts: initial } as unknown as JsonValue);
  return (
    <Composer
      id="body"
      label="Body"
      value={value}
      rules={rules}
      media={{}}
      upload={UPLOAD}
      onChange={(next) => {
        setValue(next);
        onValue?.(next);
      }}
    />
  );
}

const paragraph = (id: string, text: string): Part => ({ kind: "paragraph", id, text: text === "" ? [] : [{ text }] });

function lastParts(spy: ReturnType<typeof vi.fn>): Part[] {
  const value = spy.mock.calls.at(-1)?.[0] as { parts: Part[] } | null;
  return value?.parts ?? [];
}

describe("Composer", () => {
  it("places a plugin's piece with its settings", async () => {
    const onValue = vi.fn();
    const pieces = [
      {
        plugin: "shop",
        plugin_name: "Shop",
        name: "offers",
        title: "Offers",
        description: "What is on offer.",
        settings: { count: { type: "integer", title: "How many", description: "", default: 3 }, tags: { type: "list", title: "Tags", description: "" }, dear: { type: "boolean", title: "Dear ones", description: "" } },
      },
    ];
    const rules = { ...RULES, kinds: [...KINDS, { name: "piece", label: "From a plugin", container: false, inline: false, settings: { pieces } } as OfferedKind] };
    render(<Harness initial={[{ kind: "piece", id: "p", plugin: "", name: "" }]} rules={rules} onValue={onValue} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Piece" }), "Shop: Offers");
    expect(screen.getByRole("textbox", { name: "How many" })).toHaveValue("3");
    fireEvent.change(screen.getByRole("textbox", { name: "How many" }), { target: { value: "5" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Tags" }), { target: { value: "a\n\nb" } });
    await userEvent.click(screen.getByRole("checkbox", { name: "Dear ones" }));
    expect(lastParts(onValue)).toEqual([{ kind: "piece", id: "p", plugin: "shop", name: "offers", settings: { count: 5, tags: ["a", "b"], dear: true } }]);
  });

  it("adds parts from a keyboard-operated menu and focuses the new part", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[]} onValue={onValue} />);
    const add = screen.getByRole("button", { name: "Add part" });
    add.focus();
    await user.keyboard("{Enter}");
    const menu = screen.getByRole("menu", { name: "Add part: choose a kind of part" });
    expect(within(menu).getByRole("menuitem", { name: "Paragraph" })).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(within(menu).getByRole("menuitem", { name: "Heading" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(lastParts(onValue)).toEqual([expect.objectContaining({ kind: "heading", level: 2, text: [] })]);
    await waitFor(() => {
      expect(screen.getByRole("textbox", { name: "Heading" })).toHaveFocus();
    });
    expect(screen.getByRole("status")).toHaveTextContent("Heading added.");
    // Escape closes the menu and gives focus back to its button.
    const again = screen.getByRole("button", { name: "Add part" });
    await user.click(again);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(again).toHaveFocus();
  });

  it("moves and removes parts with buttons, keeping focus and announcing where they went", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "First"), paragraph("b", "Second"), { kind: "group", id: "g", parts: [] }]} onValue={onValue} />);
    expect(screen.getByRole("button", { name: "Move up: Paragraph “First”" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Move down: Paragraph “First”" }));
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["b", "a", "g"]);
    expect(screen.getByRole("status")).toHaveTextContent("Paragraph “First” moved down: now 2 of 3.");
    // Into the group that follows? No: into the container *above*. Move the group up first.
    await user.click(screen.getByRole("button", { name: "Move up: Group" }));
    await user.click(screen.getByRole("button", { name: "Move into the container above: Paragraph “First”" }));
    expect(lastParts(onValue)).toEqual([paragraph("b", "Second"), { kind: "group", id: "g", parts: [paragraph("a", "First")] }]);
    await user.click(screen.getByRole("button", { name: "Move out of its container: Paragraph “First”" }));
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["b", "g", "a"]);
    await user.click(screen.getByRole("button", { name: "Remove: Paragraph “Second”" }));
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["g", "a"]);
    expect(screen.getByRole("status")).toHaveTextContent("Paragraph “Second” removed.");
  });

  it("undoes and redoes with buttons and Ctrl+Z / Ctrl+Shift+Z", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "One"), paragraph("b", "Two")]} onValue={onValue} />);
    await user.click(screen.getByRole("button", { name: "Remove: Paragraph “One”" }));
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["b"]);
    const undo = screen.getByRole("button", { name: "Undo (Ctrl+Z)" });
    undo.focus();
    await user.keyboard("{Control>}z{/Control}");
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["a", "b"]);
    await user.keyboard("{Control>}{Shift>}z{/Shift}{/Control}");
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["b"]);
    await user.click(undo);
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["a", "b"]);
    await user.click(screen.getByRole("button", { name: "Redo (Ctrl+Shift+Z)" }));
    expect(lastParts(onValue).map((part) => part.id)).toEqual(["b"]);
    await user.click(screen.getByRole("button", { name: "Redo (Ctrl+Shift+Z)" }));
    expect(screen.getByRole("status")).toHaveTextContent("Nothing to redo.");
  });

  it("marks selected text from the keyboard, only as the format allows", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "Hello world")]} onValue={onValue} />);
    const text = screen.getByRole("textbox", { name: "Paragraph “Hello world”" });
    text.focus();
    select(text, 6, 11);
    await user.keyboard("{Control>}b{/Control}");
    expect(lastParts(onValue)).toEqual([{ kind: "paragraph", id: "a", text: [{ text: "Hello " }, { text: "world", marks: ["strong"] }] }]);
    expect(text.querySelector("strong")?.textContent).toBe("world");
    // `code` is not kept by this format: the shortcut does nothing, the button is disabled.
    select(text, 0, 5);
    const before = onValue.mock.calls.length;
    await user.keyboard("{Control>}e{/Control}");
    expect(onValue.mock.calls.length).toBe(before);
    expect(screen.getAllByRole("button", { name: "Code (Ctrl+E)" })[0]).toBeDisabled();
  });

  it("links selected text after checking the address", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "Read more")]} onValue={onValue} />);
    const text = screen.getByRole("textbox", { name: "Paragraph “Read more”" });
    text.focus();
    select(text, 5, 9);
    await user.keyboard("{Control>}k{/Control}");
    const address = screen.getByRole("textbox", { name: "Link address" });
    await waitFor(() => {
      expect(address).toHaveFocus();
    });
    await user.type(address, "javascript:alert(1){Enter}");
    expect(screen.getByRole("alert")).toHaveTextContent(/not allowed|valid address|Use a web address/);
    await user.clear(address);
    await user.type(address, "/about{Enter}");
    expect(lastParts(onValue)).toEqual([{ kind: "paragraph", id: "a", text: [{ text: "Read " }, { text: "more", link: "/about" }] }]);
    expect(screen.getByRole("status")).toHaveTextContent("Link added.");
  });

  it("pastes plain text only, never the clipboard's markup", () => {
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "ab")]} onValue={onValue} />);
    const text = screen.getByRole("textbox", { name: "Paragraph “ab”" });
    text.focus();
    select(text, 1);
    const data = {
      getData: (type: string) => (type === "text/plain" ? "<b>X</b>" : '<img src=x onerror="alert(1)">'),
    };
    fireEvent.paste(text, { clipboardData: data });
    expect(lastParts(onValue)).toEqual([{ kind: "paragraph", id: "a", text: [{ text: "a<b>X</b>b" }] }]);
    expect(text.querySelector("img, b")).toBeNull();
  });

  it("splits a paragraph on Enter, removes an empty one on Backspace and opens the menu on /", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(<Harness initial={[paragraph("a", "HelloWorld")]} onValue={onValue} />);
    const text = screen.getByRole("textbox", { name: "Paragraph “HelloWorld”" });
    text.focus();
    select(text, 5);
    await user.keyboard("{Enter}");
    const parts = lastParts(onValue);
    expect(parts).toHaveLength(2);
    expect(parts[0]).toEqual({ kind: "paragraph", id: "a", text: [{ text: "Hello" }] });
    expect(parts[1]).toEqual(expect.objectContaining({ kind: "paragraph", text: [{ text: "World" }] }));
    const second = screen.getByRole("textbox", { name: "Paragraph “World”" });
    await waitFor(() => {
      expect(second).toHaveFocus();
    });
    // An empty paragraph: `/` opens the menu that changes it into another kind.
    await user.click(screen.getByRole("button", { name: "Add part" }));
    await user.click(screen.getByRole("menuitem", { name: "Paragraph" }));
    const empty = await screen.findByRole("textbox", { name: "Paragraph" });
    await waitFor(() => {
      expect(empty).toHaveFocus();
    });
    await user.keyboard("/");
    const menu = screen.getByRole("menu", { name: "Change to: choose a kind of part" });
    await user.keyboard("q");
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Quote"]);
    await user.keyboard("{Enter}");
    expect(lastParts(onValue).at(-1)).toEqual(expect.objectContaining({ kind: "quote" }));
    // Backspace in an empty paragraph removes it.
    await user.click(screen.getByRole("button", { name: "Add part" }));
    await user.click(screen.getByRole("menuitem", { name: "Paragraph" }));
    const another = await screen.findByRole("textbox", { name: "Paragraph" });
    await waitFor(() => {
      expect(another).toHaveFocus();
    });
    const count = lastParts(onValue).length;
    await user.keyboard("{Backspace}");
    expect(lastParts(onValue)).toHaveLength(count - 1);
  });

  it("edits every kind of part and refuses more parts than the field holds", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(
      <Harness
        rules={{ ...RULES, max_parts: 6 }}
        initial={[
          { kind: "heading", id: "h", level: 2, text: [] },
          { kind: "list", id: "l", ordered: false, items: [[]] },
          { kind: "code", id: "c", text: "" },
          { kind: "table", id: "t", header: false, rows: [[[]]] },
          { kind: "quote", id: "q", text: [] },
        ]}
        onValue={onValue}
      />,
    );
    await user.selectOptions(screen.getByRole("combobox", { name: "Heading level" }), "3");
    expect(lastParts(onValue)[0]).toEqual(expect.objectContaining({ level: 3 }));
    await user.click(screen.getByRole("checkbox", { name: "Numbered" }));
    await user.click(screen.getByRole("button", { name: "Add item" }));
    expect(lastParts(onValue)[1]).toEqual({ kind: "list", id: "l", ordered: true, items: [[], []] });
    await user.type(screen.getByRole("textbox", { name: "Language" }), "Rust");
    expect(lastParts(onValue)[2]).toEqual(expect.objectContaining({ language: "rust" }));
    await user.click(screen.getByRole("button", { name: "Add row" }));
    await user.click(screen.getByRole("button", { name: "Add column" }));
    await user.click(screen.getByRole("checkbox", { name: "First row is a header" }));
    expect(lastParts(onValue)[3]).toEqual({ kind: "table", id: "t", header: true, rows: [[[], []], [[], []]] });
    await user.type(screen.getByRole("textbox", { name: "Citation" }), "Me");
    expect(lastParts(onValue)[4]).toEqual(expect.objectContaining({ citation: "Me" }));
    await user.click(screen.getByRole("button", { name: "Add part" }));
    await user.click(screen.getByRole("menuitem", { name: "Separator" }));
    expect(screen.getByText("6 of 6 parts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add part" })).toBeDisabled();
  });

  it("warns when the user may not write in the field's format", () => {
    render(<Harness initial={[]} rules={{ ...RULES, permitted: false }} />);
    expect(screen.getByRole("alert")).toHaveTextContent("may not write in this field's text format (basic)");
  });

  it("edits the controls of lists, tables, quotes, code, headings and images", async () => {
    const user = userEvent.setup();
    const onValue = vi.fn();
    render(
      <Harness
        onValue={onValue}
        initial={[
          { kind: "heading", id: "h", level: 2, text: [{ text: "Title" }] },
          { kind: "list", id: "l", ordered: false, items: [[{ text: "one" }], [{ text: "two" }]] },
          { kind: "quote", id: "q", text: [{ text: "Said" }] },
          { kind: "code", id: "c", text: "let x;" },
          {
            kind: "table",
            id: "t",
            header: false,
            rows: [
              [[{ text: "a" }], [{ text: "b" }]],
              [[{ text: "c" }], [{ text: "d" }]],
            ],
          },
          { kind: "image", id: "i", file: "", alt: "" },
          { kind: "file", id: "f", file: "", description: "d" },
        ]}
      />,
    );
    await user.selectOptions(screen.getByRole("combobox", { name: "Heading level" }), "3");
    expect(lastParts(onValue)[0]).toMatchObject({ kind: "heading", level: 3 });

    await user.click(screen.getByRole("checkbox", { name: "Numbered" }));
    expect(lastParts(onValue)[1]).toMatchObject({ ordered: true });
    await user.click(screen.getByRole("button", { name: "Add item" }));
    expect(lastParts(onValue)[1]).toMatchObject({ items: [[{ text: "one" }], [{ text: "two" }], []] });
    const second = screen.getByRole("textbox", { name: /^Item 2 of/ });
    second.focus();
    select(second, 1);
    fireEvent.keyDown(second, { key: "Enter" });
    expect(lastParts(onValue)[1]).toMatchObject({ items: [[{ text: "one" }], [{ text: "t" }], [{ text: "wo" }], []] });
    const empty = screen.getByRole("textbox", { name: /^Item 4 of/ });
    fireEvent.keyDown(empty, { key: "Backspace" });
    expect(screen.getByText("Item removed.")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox", { name: "Citation" }), "Me");
    expect(lastParts(onValue)[2]).toMatchObject({ citation: "Me" });
    await user.clear(screen.getByRole("textbox", { name: "Citation" }));
    expect(lastParts(onValue)[2]).not.toHaveProperty("citation");

    await user.type(screen.getByRole("textbox", { name: "Language" }), " Rust ");
    expect(lastParts(onValue)[3]).toMatchObject({ language: "rust" });
    await user.clear(screen.getByRole("textbox", { name: "Language" }));
    expect(lastParts(onValue)[3]).not.toHaveProperty("language");
    await user.type(screen.getByRole("textbox", { name: /^Code of/ }), "!");
    expect(lastParts(onValue)[3]).toMatchObject({ text: "let x;!" });

    await user.click(screen.getByRole("checkbox", { name: "First row is a header" }));
    expect(lastParts(onValue)[4]).toMatchObject({ header: true });
    await user.click(screen.getByRole("button", { name: "Add row" }));
    await user.click(screen.getByRole("button", { name: "Add column" }));
    expect(lastParts(onValue)[4]).toMatchObject({ rows: [[[{ text: "a" }], [{ text: "b" }], []], [[{ text: "c" }], [{ text: "d" }], []], [[], [], []]] });
    await user.click(screen.getByRole("button", { name: "Remove last row" }));
    await user.click(screen.getByRole("button", { name: "Remove last column" }));
    expect(lastParts(onValue)[4]).toMatchObject({ rows: [[[{ text: "a" }], [{ text: "b" }]], [[{ text: "c" }], [{ text: "d" }]]] });
    const cell = screen.getByRole("textbox", { name: /^Row 1, column 1 of/ });
    cell.textContent = "A";
    fireEvent.input(cell);
    expect(lastParts(onValue)[4]).toMatchObject({ rows: [[[{ text: "A" }], [{ text: "b" }]], [[{ text: "c" }], [{ text: "d" }]]] });
  });
});
