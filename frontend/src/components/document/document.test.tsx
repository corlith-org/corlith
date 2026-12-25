import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderWithPage, setPage, spyVisits, visit } from "../../test/harness";
import type { UiDocument, UiFormField, UiNode } from "../../types/ui-document";
import "../parts/basic/atHand";
import { UiDocumentView } from "../UiDocumentView";
import { money, shown, totalOf, fieldSpecs } from "./answers";
import { monthFrom } from "./CalendarView";
import { ticks } from "./ChartView";
import { due } from "./over";
import { destination, submission } from "./values";

const doc = (...body: UiNode[]): UiDocument => ({ version: 1, title: "T", body });
const show = (body: UiNode[], props: Record<string, unknown> = {}, admin = false) => renderWithPage(<UiDocumentView pluginId="shop" document={doc(...body)} admin={admin} />, props);
/** The markup a visitor without scripts gets. */
const still = (body: UiNode[], props: Record<string, unknown> = {}): HTMLElement => {
  setPage(props);
  const markup = renderToString(<UiDocumentView pluginId="shop" document={doc(...body)} />);
  return document.importNode(new DOMParser().parseFromString(markup, "text/html").body, true);
};
const form = (fields: UiFormField[], more: Record<string, unknown> = {}): UiNode =>
  ({ type: "form", action: "/plugins/shop/order", submit_label: "Order", fields, ticket: "sealed", key: "k1", ...more });

// Not in jsdom.
Element.prototype.scrollIntoView = vi.fn();

afterEach(() => {
  vi.useRealTimers();
  localStorage.clear();
  sessionStorage.clear();
});

describe("where a document leads", () => {
  it("sends what changes something only to the plugin's own address", () => {
    expect(submission("shop", "/plugins/shop/order", false)).toBe("/plugins/shop/order");
    expect(submission("shop", "/fr/plugins/shop/order", false)).toBe("/fr/plugins/shop/order");
    expect(submission("shop", "order", false)).toBe("/plugins/shop/order");
    for (const hostile of ["/logout", "/admin/people", "/plugins/other/x", "/a/b/plugins/shop/x", "/plugins/shop/../../logout", "//evil.example", "https://evil.example/plugins/shop/", null, 3]) {
      expect(submission("shop", hostile, false), String(hostile)).toBeNull();
    }
    expect(submission("shop", "/events", true)).toBe("/events");
  });

  it("leads to a heading of the page it is on", () => {
    expect(destination("contents", "#text-first-steps")).toEqual({ href: "#text-first-steps", host: null });
    // Any other fragment is one of the plugin's own page, as before.
    for (const other of ["#main", "#text-", "#text-A b", "#text-x/../y"]) {
      expect(destination("contents", other)?.href ?? "", other).not.toMatch(/^#/);
    }
  });

  it("follows no other scheme", () => {
    for (const hostile of ["javascript:alert(1)", "data:text/html,x", "http://x.example", "https://x.example/ a", "//x.example", "/\\x.example", undefined]) {
      expect(destination("shop", hostile), String(hostile)).toBeNull();
    }
  });
});

describe("a form on the site", () => {
  it("is the browser's own, with the ticket and the trap", () => {
    const visits = spyVisits();
    const { container } = show([form([{ name: "who", label: "Who", input: { kind: "text" } }])]);
    const element = container.querySelector("form");
    expect(element).toHaveAttribute("action", "/plugins/shop/order");
    expect(element).toHaveAttribute("method", "post");
    expect(container.querySelector("input[name=_ticket]")).toHaveValue("sealed");
    const trap = container.querySelector("input[name=contact-website]");
    expect(trap).toHaveAttribute("tabindex", "-1");
    expect(trap?.closest("[aria-hidden=true]")).not.toBeNull();
    const submit = new Event("submit", { bubbles: true, cancelable: true });
    act(() => {
      element?.dispatchEvent(submit);
    });
    expect(submit.defaultPrevented).toBe(false);
    expect(visits).not.toHaveBeenCalled();
  });

  it("shows what was sent and what was wrong, on the form it came from only", () => {
    const field: UiFormField = { name: "who", label: "Who", input: { kind: "text", value: "nobody" } };
    const { container } = show([form([field]), form([field], { key: "k2", submit_label: "Other" })], {
      old: { _form: "k1", who: "Ada" },
      errors: { who: "Too short." },
    });
    const [first, second] = Array.from(container.querySelectorAll("form"));
    expect(first?.querySelector("input[name=who]")).toHaveValue("Ada");
    expect(first).toHaveTextContent("Too short.");
    expect(within(first ?? document.body).getByRole("link", { name: "Who" })).toHaveAttribute("href", `#${first?.querySelector("input[name=who]")?.id ?? ""}`);
    expect(first?.querySelector(".ui-form__summary")).toHaveFocus();
    expect(second?.querySelector("input[name=who]")).toHaveValue("nobody");
    expect(second).not.toHaveTextContent("Too short.");
  });

  it("shows what was wrong at the one of several buttons that was pressed", () => {
    const vote = (value: string) => form([{ name: "comment", label: "", input: { kind: "hidden", value } }]);
    const { container } = show([vote("1"), vote("2"), vote("3")], { old: { _form: "k1", comment: "2" }, errors: { form: "Too late." } });
    const said = Array.from(container.querySelectorAll("form")).map((each) => each.textContent.includes("Too late."));
    expect(said).toEqual([false, true, false]);
    expect(container.querySelector(".ui-form__summary")).toHaveFocus();
  });

  const conditional: UiFormField[] = [
    { name: "gift", label: "A gift?", input: { kind: "checkbox" } },
    { name: "note", label: "Note", required: true, input: { kind: "text" }, show_if: [{ field: "gift", is: "equal", value: "true" }] },
  ];

  it("asks a conditional question when its condition holds", async () => {
    show([form(conditional)]);
    expect(screen.queryByRole("textbox", { name: "Note" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: "A gift?" }));
    const note = screen.getByRole("textbox", { name: "Note" });
    expect(note).toBeRequired();
    expect(note).toBeEnabled();
    await userEvent.type(note, "For Ada");
    await userEvent.click(screen.getByRole("checkbox", { name: "A gift?" }));
    expect(new FormData(document.querySelector("form") ?? undefined).has("note")).toBe(false);
  });

  it("shows every question without scripts, demanding none that may not apply", () => {
    const root = still([form(conditional)]);
    const note = root.querySelector("input[name=note]");
    expect(note?.closest("[hidden]")).toBeNull();
    expect(note).not.toBeRequired();
    expect(root).toHaveTextContent("Only needed if it applies");
  });

  it("goes step by step with scripts, and shows every step without", async () => {
    const fields: UiFormField[] = [
      { name: "a", label: "First", required: true, input: { kind: "text" } },
      { name: "b", label: "Second", required: true, input: { kind: "text" } },
    ];
    const steps = [
      { title: "One", fields: ["a"] },
      { title: "Two", fields: ["b"] },
    ];
    const { container } = show([form(fields, { steps })]);
    expect(screen.queryByRole("textbox", { name: "Second" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: "First" }), "x");
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("textbox", { name: "Second" })).toBeEnabled();
    expect(screen.queryByRole("textbox", { name: "First" })).not.toBeInTheDocument();
    expect(new FormData(container.querySelector("form") ?? undefined).get("a")).toBe("x");
    expect(screen.getByRole("button", { name: "Order" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.getByRole("textbox", { name: "First" })).toHaveValue("x");

    const root = still([form(fields, { steps })]);
    expect(root.querySelectorAll("fieldset[hidden], fieldset[disabled]")).toHaveLength(0);
    expect(root.querySelectorAll("button")).toHaveLength(1);
  });

  it("opens the step with a wrong answer", () => {
    show(
      [
        form(
          [
            { name: "a", label: "First", input: { kind: "text" } },
            { name: "b", label: "Second", input: { kind: "text" } },
          ],
          { steps: [{ title: "One", fields: ["a"] }, { title: "Two", fields: ["b"] }] },
        ),
      ],
      { errors: { b: "No." }, old: { _form: "k1", a: "1", b: "2" } },
    );
    expect(screen.getByRole("textbox", { name: "Second" })).toHaveValue("2");
  });

  it("adds up as answers change", async () => {
    show([
      form(
        [
          { name: "seats", label: "Seats", input: { kind: "number", value: 2 } },
          { name: "size", label: "Size", input: { kind: "radio", options: [{ value: "s", label: "Small" }, { value: "l", label: "Large" }], value: "s" } },
        ],
        { totals: [{ label: "Total", currency: "EUR", base: 100, terms: [{ field: "seats", each: 1050 }, { field: "size", prices: { s: 0, l: 500 } }] }] },
      ),
    ]);
    expect(screen.getByRole("status")).toHaveTextContent("€22.00");
    await userEvent.click(screen.getByRole("radio", { name: "Large" }));
    expect(screen.getByRole("status")).toHaveTextContent("€27.00");
    await userEvent.clear(screen.getByRole("spinbutton", { name: "Seats" }));
    await userEvent.type(screen.getByRole("spinbutton", { name: "Seats" }), "1.5");
    expect(screen.getByRole("status")).toHaveTextContent("Not known yet");
  });

  it("adds and removes entries, sent under the numbers of their places", async () => {
    const fields: UiFormField[] = [
      { name: "guests", label: "Guests", input: { kind: "repeat", min: 1, max: 3, fields: [{ name: "name", label: "Name", required: true, input: { kind: "text" } }] } },
    ];
    const { container } = show([form(fields)], { old: { _form: "k1", "guests.0.name": "Ada", "guests.1.name": "Bob" }, errors: { "guests.1.name": "Unknown." } });
    expect(screen.getAllByRole("textbox", { name: "Name" }).map((box) => (box as HTMLInputElement).value)).toEqual(["Ada", "Bob"]);
    expect(screen.getAllByRole("textbox", { name: "Name" })[1]).toHaveAccessibleDescription("Unknown.");
    await userEvent.click(screen.getByRole("button", { name: "Add another" }));
    expect(screen.queryByRole("button", { name: "Add another" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove entry 1" }));
    expect([...new FormData(container.querySelector("form") ?? undefined).entries()].filter(([name]) => name.startsWith("guests"))).toEqual([
      ["guests.0.name", "Bob"],
      ["guests.1.name", ""],
    ]);

    const root = still([form(fields)]);
    expect(root.querySelectorAll("input[name^=guests]")).toHaveLength(3);
    expect(root.querySelectorAll("input[name^=guests][required]")).toHaveLength(1);
  });

  it("gives fields their share of a row, and keeps a hidden label for those who listen", async () => {
    const { container } = show([
      form(
        [
          { name: "who", label: "Who", input: { kind: "hidden", value: "x" } },
          { name: "first", label: "First name", input: { kind: "text" }, layout: { width: "half", label_hidden: true }, placeholder: "First name" },
          { name: "code", label: "Post code", input: { kind: "text" }, layout: { width: "two_thirds", size: "small" } },
          { name: "gift", label: "A gift?", input: { kind: "checkbox" } },
          { name: "note", label: "Note", input: { kind: "text" }, show_if: [{ field: "gift", is: "equal", value: "true" }] },
          { name: "way", label: "Way", input: { kind: "radio", options: [{ value: "a", label: "A" }] }, layout: { arrange: "two", label_hidden: true } },
        ],
        { look: { colours: "accent", corners: "round", labels: "above", frame: "x} body{}", css: "y" } },
      ),
    ]);
    const parts = [...container.querySelectorAll(".ui-fields > *")];
    expect(parts.map((part) => part.className)).toEqual(["ui-fields__part ui-fields__part--half", "ui-fields__part ui-fields__part--two-thirds ui-fields__part--small", "ui-fields__part", "ui-fields__part", "ui-fields__part"]);
    expect(parts.map((part) => part.hasAttribute("hidden"))).toEqual([false, false, false, true, false]);
    await userEvent.click(screen.getByRole("checkbox", { name: "A gift?" }));
    expect(parts[3]).not.toHaveAttribute("hidden");
    expect(screen.getByRole("textbox", { name: "First name" })).toBeInTheDocument();
    expect(screen.getByText("First name", { selector: "label" })).toHaveClass("visually-hidden");
    expect(within(screen.getByRole("group", { name: "Way" })).getByRole("radio").closest(".ui-choices")).toHaveClass("ui-choices--two");
    // Names of the interface and nothing else.
    expect(container.querySelector("form")).toHaveAttribute("class", "form ui-form ui-look ui-look--colours-accent ui-look--corners-round");
  });

  it("draws a form that asks for nothing special as ever", () => {
    const { container } = show([form([{ name: "a", label: "A", input: { kind: "text" }, layout: { width: "9rem" as "half" } }], { look: {} })]);
    expect(container.querySelector(".ui-fields, .ui-look")).toBeNull();
  });

  it("draws every input with its name", () => {
    const options = [{ value: "a", label: "Aa" }, { value: "b", label: "Bb" }];
    const { container } = show([
      form([
        { name: "day", label: "Day", input: { kind: "date", value: "2027-01-02", min: "2027-01-01" } },
        { name: "hour", label: "Hour", input: { kind: "time", value: "10:30" } },
        { name: "moment", label: "Moment", input: { kind: "datetime", value: "2027-01-02T10:30" } },
        { name: "phone", label: "Phone", input: { kind: "tel" } },
        { name: "paper", label: "Paper", input: { kind: "file", accept: ["pdf", "png"], max_bytes: 2_097_152, max_files: 2 } },
        { name: "one", label: "One", required: true, input: { kind: "radio", options, value: "b" } },
        { name: "many", label: "Many", input: { kind: "checkboxes", options, values: ["a"] } },
        { name: "stars", label: "Stars", input: { kind: "rating", max: 5, value: 4 } },
        { name: "signed", label: "Signed", input: { kind: "signature" } },
        { name: "page", label: "Page", input: { kind: "item", entity_type: "content" } },
      ]),
    ]);
    expect(container.querySelector("form")).toHaveAttribute("enctype", "multipart/form-data");
    expect(screen.getByLabelText("Day")).toHaveAttribute("min", "2027-01-01");
    expect(screen.getByLabelText("Hour")).toHaveValue("10:30");
    expect(screen.getByLabelText("Moment")).toHaveValue("2027-01-02T10:30");
    expect(screen.getByLabelText("Phone")).toHaveAttribute("autocomplete", "tel");
    const paper = screen.getByLabelText("Paper");
    expect(paper).toHaveAttribute("accept", ".pdf,.png");
    expect(paper).toHaveAccessibleDescription("Up to 2 files, at most 2 MB each: pdf, png");
    expect(within(screen.getByRole("group", { name: "One" })).getByRole("radio", { name: "Bb" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Aa" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "4 out of 5" })).toBeChecked();
    expect(screen.getByRole("textbox", { name: "Signed" })).toHaveAttribute("name", "signed");
    expect(screen.getByRole("textbox", { name: "Page" })).toHaveAttribute("name", "page");
  });

  it("goes up in steps, and keeps what cannot be changed as it was drawn", () => {
    show(
      [
        form([
          { name: "metres", label: "Metres", input: { kind: "number", min: 1 }, step: 0.5 },
          { name: "whole", label: "Whole", input: { kind: "number" }, step: 5 },
          { name: "any", label: "Any", input: { kind: "number" } },
          { name: "email", label: "Email", input: { kind: "email", value: "ada@example.org" }, readonly: true },
          { name: "note", label: "Note", input: { kind: "text" }, show_if: [{ field: "email", is: "equal", value: "ada@example.org" }] },
        ]),
      ],
      { old: { _form: "k1", email: "eve@example.org", any: "1.5" } },
    );
    expect(["Metres", "Whole", "Any"].map((name) => screen.getByRole("spinbutton", { name })).map((box) => [box.getAttribute("step"), box.getAttribute("inputmode")])).toEqual([["0.5", "decimal"], ["5", "numeric"], ["any", "decimal"]]);
    const email = screen.getByRole("textbox", { name: "Email" });
    expect(email).toHaveValue("ada@example.org");
    expect(email).toHaveAttribute("readonly");
    expect(screen.getByRole("textbox", { name: "Note" })).toBeInTheDocument();
  });

  it("finds an option by typing, by keyboard and by mouse, and is a select until then", async () => {
    const options = [{ value: "at", label: "Österreich" }, { value: "be", label: "België" }, { value: "br", label: "Brasil" }];
    const land: UiFormField = { name: "land", label: "Country", required: true, searchable: true, input: { kind: "select", options, value: "be" } };
    const root = still([form([land])]);
    expect(root.querySelector("select[name=land] option[selected]")).toHaveTextContent("België");

    const { container } = show([form([land, { name: "why", label: "Why", input: { kind: "text" }, show_if: [{ field: "land", is: "equal", value: "at" }] }])]);
    const sent = () => new FormData(container.querySelector("form") ?? undefined).getAll("land");
    const box = await screen.findByRole("combobox", { name: "Country", expanded: false });
    expect(box.tagName).toBe("INPUT");
    expect(box).toHaveValue("België");
    expect(sent()).toEqual(["be"]);
    await userEvent.clear(box);
    await userEvent.type(box, "ost");
    expect(screen.getAllByRole("option").map((each) => each.textContent)).toEqual(["Österreich"]);
    expect(screen.getByText("Options that fit: 1")).toHaveAttribute("role", "status");
    expect((box as HTMLInputElement).validationMessage).toBe("Choose one of the options in the list.");
    await userEvent.keyboard("{Enter}");
    expect(box).toHaveValue("Österreich");
    expect((box as HTMLInputElement).validationMessage).toBe("");
    expect(sent()).toEqual(["at"]);
    expect(screen.getByRole("textbox", { name: "Why" })).toBeInTheDocument();
    // Escape takes back what was typed; the arrows go through the list and round.
    await userEvent.type(box, "x{Escape}");
    expect(box).toHaveValue("Österreich");
    await userEvent.keyboard("{ArrowDown}{ArrowDown}");
    expect(box.getAttribute("aria-activedescendant")).toBe(screen.getByRole("option", { name: "België" }).id);
    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(box.getAttribute("aria-activedescendant")).toBe(screen.getByRole("option", { name: "Brasil" }).id);
    await userEvent.click(screen.getByRole("option", { name: "België" }));
    expect(sent()).toEqual(["be"]);
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("can leave a searched choice empty, and shows only so many options", async () => {
    const options = Array.from({ length: 150 }, (_, at) => ({ value: String(at), label: `Row ${String(at)}` }));
    const { container } = show([form([{ name: "row", label: "Row", searchable: true, input: { kind: "select", options, value: "7" } }])]);
    const box = await screen.findByRole("combobox", { name: "Row", expanded: false });
    await waitFor(() => {
      expect(box.tagName).toBe("INPUT");
    });
    await userEvent.click(box);
    expect(screen.getAllByRole("option")).toHaveLength(100);
    await userEvent.clear(box);
    await userEvent.tab();
    expect(new FormData(container.querySelector("form") ?? undefined).get("row")).toBe("");
  });

  it("puts notes between the fields, links in their words and marks beside options", async () => {
    const { container } = show([
      form([
        { name: "about", label: "Good to know", description: "Ring twice, or see the plan of the town.", input: { kind: "note" }, links: [{ text: "the plan", href: "/plan" }, { text: "Ring", href: "javascript:alert(1)" }] },
        { name: "terms", label: "I agree to the terms", description: "And to the rest.", input: { kind: "checkbox" }, links: [{ text: "the terms", href: "https://example.org/terms" }, { text: "the rest", href: "/plugins/shop/rest" }] },
        { name: "late", label: "", description: "Only then.", input: { kind: "note" }, show_if: [{ field: "terms", is: "filled" }] },
        {
          name: "way",
          label: "Way",
          input: { kind: "radio", options: [{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C" }] },
          marks: { a: { picture: "/files/1" }, b: { icon: "star", lines: "M1 1h2" }, c: { picture: "https://evil.example/x.png", lines: "M1\"/><script>" } },
        },
      ]),
    ]);
    expect(new FormData(container.querySelector("form") ?? undefined).has("about")).toBe(false);
    const plan = screen.getByRole("link", { name: /^the plan ?\(opens in a new tab\)$/ });
    expect(plan).toHaveAttribute("href", "/plan");
    expect(plan).toHaveAttribute("target", "_blank");
    expect(container.querySelector(".ui-note")).toHaveTextContent("Ring twice, or see the plan (opens in a new tab) of the town.");
    expect(screen.getAllByRole("link")).toHaveLength(3);
    const terms = screen.getByRole("link", { name: /^the terms ?\(opens in a new tab\)$/ });
    expect(terms.closest("label")).not.toBeNull();
    expect(terms).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(screen.getByRole("checkbox")).toHaveAccessibleDescription(/^And to the rest ?\(opens in a new tab\)\.$/);
    expect(screen.getByText("Only then.")).not.toBeVisible();
    await userEvent.click(screen.getByRole("checkbox"));
    expect(screen.getByText("Only then.")).toBeVisible();
    // The words of an option are its name; a mark from elsewhere is not drawn.
    expect(screen.getByRole("radio", { name: "A" }).closest("label")?.querySelector("img")).toHaveAttribute("src", "/files/1");
    expect(screen.getByRole("radio", { name: "B" }).closest("label")?.querySelector("path")).toHaveAttribute("d", "M1 1h2");
    expect(screen.getByRole("radio", { name: "C" }).closest("label")?.querySelector("img, svg")).toBeNull();
  });

  it("says before sending that a file is too large", () => {
    show([form([{ name: "paper", label: "Paper", input: { kind: "file", accept: ["pdf"], max_bytes: 3 } }])]);
    const paper = screen.getByLabelText<HTMLInputElement>("Paper");
    fireEvent.change(paper, { target: { files: [new File(["four"], "a.pdf")] } });
    expect(paper.validationMessage).toBe("This file is larger than 1 MB.");
    fireEvent.change(paper, { target: { files: [new File(["abc"], "a.pdf")] } });
    expect(paper.validationMessage).toBe("");
  });

  it("asks before an action, as the host says", () => {
    const { container } = show([{ type: "confirm", text: "Delete it?", label: "Delete", action: "/plugins/shop/x", ticket: "t", values: [["id", "4"]] }]);
    expect(Object.fromEntries(new FormData(container.querySelector("form") ?? undefined))).toEqual({ _ticket: "t", _confirmed: "true", id: "4" });
  });
});

describe("the rules a form follows, as the server's", () => {
  const fields = fieldSpecs([
    { name: "a", input: { kind: "text" } },
    { name: "b", input: { kind: "text" }, show_if: [{ field: "a", is: "at_least", value: "3" }] },
    { name: "c", input: { kind: "text" }, show_if: [{ field: "b", is: "filled" }] },
    { name: "d", input: { kind: "text" }, show_if: [{ field: "b", is: "empty" }] },
    { name: "e", input: { kind: "text" }, show_if: [{ field: "a", is: "mystery" }] },
  ]);
  it("shows a field only for answers that are shown themselves", () => {
    expect([...shown(fields, [["a", "3"], ["b", "x"]]).names]).toEqual(["a", "b", "c"]);
    expect([...shown(fields, [["a", "2"], ["b", "x"]]).names]).toEqual(["a", "d"]);
    expect([...shown(fields, [["a", ""], ["b", "x"]]).names]).toEqual(["a", "d"]);
  });
  it("adds only what has a price", () => {
    expect(totalOf({ base: 1, terms: [{ field: "a", each: 2 }] }, [["a", "4"]])).toBe(9);
    expect(totalOf({ terms: [{ field: "a", prices: { x: 5 } }] }, [["a", "y"]])).toBeNull();
    expect(totalOf({ terms: [{ field: "a", prices: { x: 5 } }] }, [["a", "constructor"]])).toBeNull();
    expect(totalOf({ terms: [{ field: "a", each: 2 }] }, [["a", "-1"]])).toBeNull();
  });
  it("writes amounts in the currency's own units", () => {
    expect(money(1050, "USD", "en")).toBe("$10.50");
    expect(money(1050, "JPY", "en")).toBe("¥1,050");
    expect(money(1050, "nonsense", "en")).toBe("1050 nonsense");
  });
});

describe("tables", () => {
  const table: UiNode = {
    type: "table",
    columns: ["Name", "Sold"],
    rows: [["Pear", "9"], ["apple", "10"]],
    sortable: true,
    filterable: true,
    actions: [[{ label: "Edit", action: "/plugins/shop/edit?id=1", ticket: "e1" }], [{ label: "Delete", action: "/plugins/shop/del", danger: true, ticket: "d2" }]],
    bulk: { field: "ids", ids: ["1", "2"], actions: [{ label: "Archive", action: "/plugins/shop/archive", ticket: "b" }] },
  };
  const names = () => screen.getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell")[1]?.textContent);

  it("say why nothing came of a button, where no form says it", () => {
    const refused = { errors: { form: "Try again in a few seconds." }, old: { ids: "1" } };
    const first = show([table], refused, true);
    expect(screen.getByText("Try again in a few seconds.")).toBeInTheDocument();
    first.unmount();
    const second = show([table], { ...refused, old: { _form: "another", ids: "1" } }, true);
    expect(screen.queryByText("Try again in a few seconds.")).toBeNull();
    second.unmount();
    show([table], refused);
    expect(screen.queryByText("Try again in a few seconds.")).toBeNull();
  });

  it("sort by number or by word, and filter", async () => {
    show([table]);
    await userEvent.click(screen.getByRole("button", { name: /^Sold/ }));
    expect(names()).toEqual(["Pear", "apple"]);
    await userEvent.click(screen.getByRole("button", { name: /^Sold/ }));
    expect(names()).toEqual(["apple", "Pear"]);
    expect(screen.getByRole("columnheader", { name: /^Sold/ })).toHaveAttribute("aria-sort", "descending");
    await userEvent.type(screen.getByRole("searchbox"), "pea");
    expect(names()).toEqual(["Pear"]);
    expect(screen.getByRole("status")).toHaveTextContent("1 of 2 rows shown");
  });

  it("show a moment as the site shows times, and filter by what is shown", async () => {
    show([
      { type: "table", columns: ["Sent", "By"], rows: [["2026-12-22T23:27:00Z", "Ann"], ["2026-01-02T03:04:05Z", "at 2026-01-02T03:04:05Z"]], filterable: true },
      { type: "key_value", items: [{ key: "Opened", value: "2026-12-22T23:27:00Z" }] },
    ]);
    const shown = /^Dec 22, 2026, 11:27.PM$/;
    expect(screen.getAllByText(shown)).toHaveLength(2);
    expect(screen.getAllByText(shown)[0]).toHaveAttribute("datetime", "2026-12-22T23:27:00Z");
    expect(screen.getByRole("cell", { name: "at 2026-01-02T03:04:05Z" })).toBeInTheDocument();
    await userEvent.type(screen.getByRole("searchbox"), "dec 22");
    expect(screen.getAllByRole("row")).toHaveLength(2);
  });

  it("send each action with its own ticket, without scripts too", () => {
    const root = still([table]);
    const edit = root.querySelector("button[aria-label='Edit: Pear']");
    expect(edit).toHaveAttribute("formaction", "/plugins/shop/edit?id=1");
    expect(edit).toHaveAttribute("name", "_ticket");
    expect(edit).toHaveAttribute("value", "e1");
    const box = root.querySelector("input[name=ids][value='2']");
    expect(root.querySelector(`form[id="${box?.getAttribute("form") ?? ""}"] button`)).toHaveAttribute("formaction", "/plugins/shop/archive");
    expect(root.querySelector("input[type=search]")).toBeNull();
  });

  it("send the chosen rows through the app in the administration", async () => {
    const visits = spyVisits();
    renderWithPage(<UiDocumentView pluginId="shop" document={doc(table)} admin />);
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose every row shown" }));
    await userEvent.click(screen.getByRole("button", { name: "Archive" }));
    expect(visit(visits)).toMatchObject({ url: "/plugins/shop/archive", method: "post", data: { ids: ["1", "2"], _ticket: "b" } });
  });

  it("offer no action that leaves the plugin", () => {
    show([{ type: "table", columns: ["A"], rows: [["x"]], actions: [[{ label: "Out", action: "/logout", ticket: "t" }]] }]);
    expect(screen.queryByRole("button", { name: /Out/ })).not.toBeInTheDocument();
  });
});

describe("the actions of a row", () => {
  const table: UiNode = {
    type: "table",
    columns: ["Name"],
    rows: [["Pear"], ["Apple"]],
    actions: [
      [
        { label: "Open", action: "/plugins/shop/open", ticket: "o" },
        { label: "Copy", action: "/plugins/shop/copy", ticket: "c", more: true },
        { label: "Remove", action: "/plugins/shop/remove", ticket: "r", more: true, danger: true },
      ],
      [{ label: "Out", action: "/logout", ticket: "x", more: true }],
    ],
    bulk: { field: "ids", ids: ["1", "2"], actions: [{ label: "Up", action: "/plugins/shop/up", ticket: "u" }], chosen: ["2"] },
  };

  it("are behind one button, which the keyboard opens and Escape closes", async () => {
    show([table]);
    const more = screen.getByRole("button", { name: "More: Pear" });
    expect(screen.getAllByRole("button", { name: /^More/ })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Copy: Pear" })).not.toBeInTheDocument();
    more.focus();
    await userEvent.keyboard("{Enter}");
    expect(more).toHaveAttribute("aria-expanded", "true");
    await userEvent.tab();
    expect(screen.getByRole("button", { name: "Copy: Pear" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(more).toHaveAttribute("aria-expanded", "false");
    expect(more).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Copy: Pear" })).not.toBeInTheDocument();
  });

  it("are all there without scripts, none of them red, and the chosen rows are ticked", () => {
    const root = still([table]);
    expect([...root.querySelectorAll("tbody button")].map((button) => button.textContent)).toEqual(["Open", "Copy", "Remove"]);
    expect(root.querySelector(".btn--danger")).toBeNull();
    expect([...root.querySelectorAll("tbody input")].map((box) => box.hasAttribute("checked"))).toEqual([false, true]);
  });

  it("keep the ticks the page came with, and the reader's", async () => {
    show([table]);
    expect(screen.getByRole("checkbox", { name: "Choose Apple" })).toBeChecked();
    await userEvent.click(screen.getByRole("checkbox", { name: "Choose Pear" }));
    expect(screen.getByRole("checkbox", { name: "Choose every row shown" })).toBeChecked();
  });

  it("ask in red with a way back before it", () => {
    show([{ type: "confirm", text: "", label: "Remove", action: "/plugins/shop/remove", ticket: "t", values: [], danger: true, back: "/plugins/shop/list?page=2" }]);
    const back = screen.getByRole("link", { name: "Cancel" });
    const remove = screen.getByRole("button", { name: "Remove" });
    expect(back).toHaveAttribute("href", "/plugins/shop/list?page=2");
    expect(back.compareDocumentPosition(remove)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    expect(remove).toHaveClass("btn--danger");
    expect(remove).not.toHaveFocus();
  });
});

describe("the sections of a package", () => {
  it("are links in a named navigation, with the page one is on marked", () => {
    show([{ type: "list", style: "row", label: "Shop", items: [{ text: "Orders", href: "/plugins/shop/orders", current: true }, { text: "Stock", href: "/plugins/shop/stock" }] }]);
    const nav = within(screen.getByRole("navigation", { name: "Shop" }));
    expect(nav.getByRole("link", { name: "Orders" })).toHaveAttribute("aria-current", "page");
    expect(nav.getByRole("link", { name: "Stock" })).not.toHaveAttribute("aria-current");
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
  });
});

describe("the filters of a list", () => {
  const filters = (day: string, input: object = { kind: "date", value: day }): UiNode => ({
    type: "form",
    method: "GET",
    action: "/plugins/shop/list",
    submit_label: "Show",
    compact: true,
    more_after: 1,
    fields: [
      { name: "h", label: "", input: { kind: "hidden", value: "1" } },
      { name: "q", label: "Text", input: { kind: "text" } },
      { name: "day", label: "Day", input: input as { kind: "date" } },
    ],
  });
  const folded = (node: UiNode) => still([node]).querySelector("details");

  it("fold away those after the first few, unless one of them is in use", () => {
    expect(folded(filters(""))).not.toHaveAttribute("open");
    expect(folded(filters(""))?.querySelector("summary")).toHaveTextContent("More filters");
    expect([...(folded(filters(""))?.querySelectorAll("[name]") ?? [])].map((each) => each.getAttribute("name"))).toEqual(["day"]);
    expect(folded(filters("2027-01-01"))).toHaveAttribute("open");
    // A slider always has a value: it filters once it is moved.
    expect(folded(filters("", { kind: "range", min: 1, max: 9, step: 1, value: 1 }))).not.toHaveAttribute("open");
    expect(folded(filters("", { kind: "range", min: 1, max: 9, step: 1, value: 2 }))).toHaveAttribute("open");
  });

  it("are no compact form when they are sent as a POST", () => {
    expect(folded({ ...filters(""), method: "POST" } as UiNode)).toBeNull();
  });
});

describe("the other nodes", () => {
  it("draw a chart with its data in a table", () => {
    const { container } = show([{ type: "chart", kind: "bar", title: "Sales", labels: ["Jan", "Feb"], series: [{ name: "Shop", values: [5, -2] }, { name: "Web", values: [1, 2.5] }] }]);
    // One drawing for each width: the styles show one of them.
    expect(container.querySelectorAll(".ui-chart__plot--wide path")).toHaveLength(4);
    expect(container.querySelectorAll(".ui-chart__plot--narrow path")).toHaveLength(4);
    const table = container.querySelector("details table");
    expect(table).toHaveTextContent("Feb-22.5");
    expect(container.querySelector("[style]")).toBeNull();
  });
  it("name every part of a share with its percentage", () => {
    show([{ type: "chart", kind: "share", title: "Browsers", labels: ["One", "Two"], series: [{ name: "Share", values: [3, 1] }] }]);
    expect(screen.getByText("75%")).toBeInTheDocument();
    expect(screen.getByText("25%")).toBeInTheDocument();
  });
  it("choose round steps for an axis", () => {
    expect(ticks(0, 87)).toEqual([0, 50, 100]);
    expect(ticks(-3, 9)).toEqual([-5, 0, 5, 10]);
    expect(ticks(0, 0).length).toBeGreaterThan(1);
  });
  it("lay a month out from its first day", () => {
    expect(monthFrom("2027-01-31").at(-1)).toBe("2027-02-28");
    expect(monthFrom("2027-02-01")).toHaveLength(28);
    expect(monthFrom("nonsense")).toEqual([]);
    const { container } = show([{ type: "calendar", from: "2027-02-01", entries: [{ title: "Fair", starts: "2027-02-03", ends: "2027-02-04", href: "/events/fair" }] }]);
    expect(container.querySelectorAll(".ui-calendar__grid td a[href='/events/fair']")).toHaveLength(2);
    expect(container.querySelectorAll(".ui-calendar__list li")).toHaveLength(1);
  });
  it("show tabs one at a time with scripts, all without", async () => {
    const tabs: UiNode = { type: "tabs", tabs: [{ title: "One", children: [{ type: "text", text: "first" }] }, { title: "Two", children: [{ type: "text", text: "second" }] }] };
    show([tabs]);
    const first = screen.getByRole("tab", { name: "One" });
    first.focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Two" })).toHaveFocus();
    expect(screen.getByRole("tabpanel")).toHaveTextContent("second");
    const root = still([tabs]);
    expect(root.querySelector("[hidden]")).toBeNull();
    expect(root.querySelectorAll("h3")).toHaveLength(2);
  });
  it("open pictures large, and link to them without scripts", async () => {
    const gallery: UiNode = { type: "gallery", viewer: true, images: [{ src: "/files/1", alt: "A pear" }, { src: "/files/2", alt: "A plum" }, { src: "https://evil.example/x.png", alt: "Elsewhere" }] };
    show([gallery]);
    expect(screen.getAllByRole("img")).toHaveLength(2);
    await userEvent.click(screen.getByRole("link", { name: "Open larger: A pear" }));
    // It waits for its stylesheet, which jsdom does not fetch.
    const dialog = await waitFor(() => {
      document.querySelectorAll("link").forEach((link) => fireEvent.load(link));
      return screen.getByRole("dialog");
    });
    await userEvent.click(within(dialog).getByRole("button", { name: "Next" }));
    expect(within(dialog).getByRole("img", { name: "A plum" })).toBeInTheDocument();
    expect(still([gallery]).querySelector("a")).toHaveAttribute("href", "/files/1");
  });
  it("fetch no video before it is asked for", async () => {
    const { container } = show([
      { type: "video", title: "Tour", src: "/files/9" },
      { type: "video", title: "Talk", src: "https://video.example/1" },
    ]);
    expect(container.querySelector("video, iframe")).toBeNull();
    expect(screen.getByRole("link", { name: /Watch “Talk” at video.example/ })).toHaveAttribute("href", "https://video.example/1");
    await userEvent.click(screen.getByRole("link", { name: /Play the video: Tour/ }));
    expect(container.querySelector("video")).toHaveAttribute("src", "/files/9");
  });
  it("ask an outside service for a film only after the press, and say so", async () => {
    const film = { service: "YouTube", src: "/files/films/youtube/aqz-KE-bpKQ?sig=x" };
    const node = { type: "video", title: "Talk", src: "https://youtu.be/aqz-KE-bpKQ", film } as unknown as UiNode;
    const { container } = show([node]);
    expect(container.querySelector("iframe")).toBeNull();
    const play = screen.getByRole("link", { name: "Play the video: Talk" });
    expect(play).toHaveAttribute("href", "https://youtu.be/aqz-KE-bpKQ");
    expect(play).toHaveAccessibleDescription("Playing it contacts YouTube.");
    await userEvent.click(play);
    expect(container.querySelector("iframe")).toHaveAttribute("src", film.src);
  });
  it("frame no address of another site", async () => {
    const node = { type: "video", title: "Talk", src: "https://youtu.be/aqz-KE-bpKQ", film: { service: "X", src: "https://evil.example/" } };
    const { container } = show([node as unknown as UiNode]);
    await userEvent.click(screen.getByRole("link", { name: /Watch “Talk” at youtu.be/ }));
    expect(container.querySelector("iframe")).toBeNull();
  });
  it("place formatted text the host sanitised, and anything else as text", () => {
    const { container } = show([
      { type: "rich_text", text: "x", html: { safe_html: "<strong>Bold</strong>" } },
      { type: "rich_text", text: "<em>raw</em>" },
      { type: "rich_text", text: "plain", html: "<img src=x>" as unknown as { safe_html: string } },
    ]);
    expect(container.querySelector("strong")).toHaveTextContent("Bold");
    expect(container.querySelector("em, img")).toBeNull();
    expect(screen.getByText("<em>raw</em>")).toBeInTheDocument();
  });
  it("count down, and say so when it is over", () => {
    vi.useFakeTimers({ now: Date.parse("2027-01-01T00:00:00Z") });
    show([{ type: "countdown", until: "2027-01-02T01:00:02Z", after: "Open!" }]);
    expect(screen.getByRole("timer")).toHaveTextContent("1 day01 hour00 minutes02 seconds");
    act(() => {
      vi.setSystemTime(Date.parse("2027-01-02T01:00:02Z"));
      vi.advanceTimersByTime(1100);
    });
    expect(screen.getByText("Open!")).toBeInTheDocument();
    expect(still([{ type: "countdown", until: "2099-01-02T00:00:00Z", after: "Open!" }]).querySelector("time")).not.toBeNull();
  });
  it("say how good and how far in words", () => {
    show([
      { type: "rating", value: 4.5, max: 5, count: 12 },
      { type: "progress", label: "Raised", value: 30, max: 40 },
      { type: "map_link", text: "Hall", address: "1 Main St", href: "https://maps.example/?q=1" },
      { type: "empty", title: "Nothing", text: "Yet", link: { text: "Home", href: "/" } },
      { type: "pagination", page: 2, pages: 3, previous: "/events", next: "/events?page=3" },
      { type: "badge", level: "error", text: "Late" },
      { type: "button", text: "Book", href: "/events/book" },
      { type: "steps", steps: [{ title: "Pay", children: [] }] },
      { type: "list", ordered: true, items: [{ text: "One" }, { text: "Two", href: "/two" }] },
      { type: "accordion", items: [{ title: "Why?", children: [{ type: "text", text: "Because" }] }] },
      { type: "columns", columns: [[{ type: "text", text: "left" }], [{ type: "text", text: "right" }]] },
      { type: "image", src: "/files/3", alt: "A hall", caption: "The hall" },
    ]);
    expect(screen.getByText("4.5 out of 5")).toBeInTheDocument();
    expect(screen.getByRole("progressbar", { name: "Raised" })).toHaveAttribute("value", "30");
    expect(screen.getByRole("link", { name: "Open the map: Hall" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Next page" })).toHaveAttribute("href", "/events?page=3");
    expect(screen.getByRole("link", { name: "Book" })).toHaveClass("btn--primary");
    expect(screen.getByText("Late")).toHaveClass("badge--danger");
    expect(screen.getByRole("figure")).toHaveTextContent("The hall");
  });
  it("copy, or say how when the browser will not", async () => {
    show([{ type: "copy", label: "Code", text: "SPRING" }]);
    expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("SPRING");
    vi.stubGlobal("navigator", { clipboard: undefined });
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("Copying did not work");
    });
    vi.unstubAllGlobals();
  });
});

describe("what lies over the page", () => {
  const popup = (trigger: Extract<UiNode, { type: "popup" }>["trigger"]): UiNode => ({
    type: "popup",
    id: "offer",
    title: "Offer",
    trigger,
    frequency: { every: "days", days: 7 },
    children: [{ type: "text", text: "Ten percent" }],
  });
  it("opens when asked, and is a disclosure without scripts", async () => {
    const asked = popup({ on: "click", text: "See the offer" });
    show([asked]);
    await userEvent.click(screen.getByRole("button", { name: "See the offer" }));
    expect(screen.getByRole("dialog", { name: "Offer" })).toHaveTextContent("Ten percent");
    expect(still([asked]).querySelector("details summary")).toHaveTextContent("See the offer");
  });
  it("opens by itself once in its time, not while something is typed", () => {
    vi.useFakeTimers({ now: 1_000_000 });
    const { unmount } = show([popup({ on: "delay", seconds: 2 }), form([{ name: "who", label: "Who", input: { kind: "text" } }])]);
    screen.getByRole("textbox", { name: "Who" }).focus();
    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    unmount();
    const again = show([popup({ on: "delay", seconds: 2 })]);
    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    again.unmount();
    show([popup({ on: "delay", seconds: 0 })]);
    act(() => {
      vi.advanceTimersByTime(10);
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(due("corlith-popup:shop:offer", { every: "days", days: 7 }, 1_000_000 + 8 * 86_400_000)).toBe(true);
    expect(still([popup({ on: "delay", seconds: 0 })]).textContent).toBe("");
  });
  it("draws a bar in one of its tones, the accent when none or an unknown one is said", () => {
    const tones = [undefined, "surface", "plain", "red"].map((tone, index) => ({ type: "bar", id: `t${String(index)}`, tone, children: [] }) as unknown as UiNode);
    const { container } = show(tones);
    expect([...container.querySelectorAll(".ui-bar")].map((bar) => bar.className)).toEqual(["ui-bar ui-bar--accent", "ui-bar ui-bar--surface", "ui-bar ui-bar--plain", "ui-bar ui-bar--accent"]);
  });
  it("lets a bar be dismissed until next time", async () => {
    const bar: UiNode = { type: "bar", id: "news", dismissible: true, children: [{ type: "text", text: "Closed today" }] };
    const { unmount } = show([bar]);
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("Closed today")).not.toBeInTheDocument();
    unmount();
    show([bar]);
    expect(screen.queryByText("Closed today")).not.toBeInTheDocument();
    expect(still([bar])).toHaveTextContent("Closed today");
  });
});
