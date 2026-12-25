import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderWithPage, spyVisits, visit } from "../test/harness";
import { HELLO_PAGE, HELLO_SAVED } from "../test/ui-documents";
import type { UiDocument } from "../types/ui-document";
import { FORM_ERROR_FIELD, MAX_DEPTH, UiDocumentView } from "./UiDocumentView";

/** Build a document from possibly hostile nodes (bypassing the static type on purpose). */
const doc = (body: unknown[]): UiDocument => ({ version: 1, title: "T", body } as unknown as UiDocument);

describe("UiDocumentView with a password", () => {
  it("shows no form", () => {
    const body = [{ type: "form", action: "x", submit_label: "Go", fields: [{ name: "a", label: "A", input: { kind: "password" } }] }];
    renderWithPage(<UiDocumentView pluginId="hello" document={doc(body)} />);
    expect(screen.queryByRole("button", { name: "Go" })).not.toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Form blocked");
  });
});

describe("UiDocumentView with the reference plugin's documents", () => {
  it("renders the hello page and posts its form to the plugin route", async () => {
    const visits = spyVisits();
    renderWithPage(<UiDocumentView pluginId="hello" document={HELLO_PAGE} admin />);
    expect(screen.getByRole("heading", { level: 2, name: "Hello, world!" })).toBeInTheDocument();
    expect(screen.getByText("Visits").nextSibling).toHaveTextContent("3");
    const input = screen.getByRole("textbox", { name: "Who should we greet?" });
    expect(input).toHaveValue("world");
    expect(input).toHaveAttribute("maxlength", "64");
    await userEvent.clear(input);
    await userEvent.type(input, "Ada");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/plugins/hello/greet", method: "post", data: { name: "Ada" } });
  });

  it("shows the plugin's rejection of the input on the form", () => {
    renderWithPage(<UiDocumentView pluginId="hello" document={HELLO_PAGE} />, {
      errors: { [FORM_ERROR_FIELD]: "name is required (at most 64 bytes)" },
    });
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("name is required (at most 64 bytes)");
    expect(alert.closest("form")).toContainElement(screen.getByRole("button", { name: "Save" }));
  });

  it("lets a field named like the form-level key show the message itself", () => {
    renderWithPage(
      <UiDocumentView
        pluginId="hello"
        document={doc([{ type: "form", action: "x", fields: [{ name: "form", label: "Form", input: { kind: "text" } }] }])}
      />,
      { errors: { form: "Bad." } },
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByText("Bad.")).toBeInTheDocument();
  });

  it("renders the saved page with its link back", () => {
    render(<UiDocumentView pluginId="hello" document={HELLO_SAVED} />);
    expect(screen.getByText("Now greeting Ada.").closest(".notice")).toHaveClass("notice--success");
    expect(screen.getByRole("link", { name: "Back" })).toHaveAttribute("href", "/plugins/hello/");
  });
});

describe("UiDocumentView", () => {
  it("renders every node type as text", () => {
    render(
      <UiDocumentView
        pluginId="hello"
        document={doc([
          { type: "heading", level: 2, text: "Two" },
          { type: "heading", level: 3, text: "Three" },
          { type: "heading", level: 4, text: "Four" },
          { type: "heading", level: 6, text: "Six" },
          { type: "heading", level: "x", text: "No level" },
          { type: "text", text: "<img src=x onerror=alert(1)>" },
          { type: "text", text: 42 },
          { type: "key_value", items: [{ key: "Count", value: "3" }, "junk"] },
          { type: "table", columns: ["Name", "Age"], rows: [["Ann", "30"], ["Bob"], "junk"] },
          { type: "notice", level: "warning", text: "Careful" },
          { type: "notice", level: "shout", text: "Plain" },
        ])}
      />,
    );
    expect(screen.getByRole("heading", { level: 3, name: "Two" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 4, name: "Three" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 5, name: "Four" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 6, name: "Six" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 2, name: "No level" })).toBeInTheDocument();
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText("Count").nextSibling).toHaveTextContent("3");
    const table = screen.getByRole("table");
    expect(within(table).getAllByRole("row")).toHaveLength(4);
    expect(within(table).getByRole("cell", { name: "Ann" })).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Careful");
    expect(screen.getByText("Plain").closest(".notice")).toHaveClass("notice--info");
  });

  it("follows only links of this site or, over https, to another", () => {
    render(
      <UiDocumentView
        pluginId="hello"
        document={doc([
          { type: "link", text: "Relative", href: "items/42?page=2" },
          { type: "link", text: "Absolute", href: "/plugins/hello/report" },
          { type: "link", text: "Evil", href: "javascript:alert(1)" },
          { type: "link", text: "Away", href: "https://evil.example/" },
          { type: "link", text: "Sideways", href: "../../admin" },
          { type: "link", text: "Other", href: "/events/1" },
          { type: "link", text: "Plain", href: "http://plain.example/" },
          { type: "link", text: "Scheme-relative", href: "//evil.example/" },
          { type: "link", text: "Backslash", href: "/\\\\evil.example" },
        ])}
      />,
    );
    expect(screen.getByRole("link", { name: "Relative" })).toHaveAttribute("href", "/plugins/hello/items/42?page=2");
    expect(screen.getByRole("link", { name: "Absolute" })).toHaveAttribute("href", "/plugins/hello/report");
    expect(screen.getByRole("link", { name: "Other" })).toHaveAttribute("href", "/events/1");
    const away = screen.getByRole("link", { name: "Away" });
    expect(away).toHaveAttribute("href", "https://evil.example/");
    expect(away).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(screen.getAllByRole("link")).toHaveLength(4);
    expect(screen.getByText("Evil")).toBeInTheDocument();
  });

  it("blocks forms that submit elsewhere", () => {
    render(<UiDocumentView pluginId="hello" document={doc([{ type: "form", action: "//evil.example/x", fields: [], submit_label: "Go" }])} />);
    expect(screen.getByRole("alert")).toHaveTextContent("A form was blocked");
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("renders every input kind and submits typed values", async () => {
    const visits = spyVisits();
    renderWithPage(
      <UiDocumentView
        pluginId="hello"
        document={doc([
          {
            type: "form",
            action: "settings",
            submit_label: "Save settings",
            fields: [
              { name: "greeting", label: "Greeting", required: true, description: "Shown.", input: { kind: "text", value: "Hi" } },
              { name: "notes", label: "Notes", input: { kind: "textarea" } },
              { name: "count", label: "Count", input: { kind: "number", value: 2, min: 1, max: 9 } },
              { name: "bad_number", label: "Bad number", input: { kind: "number", value: "x" } },
              { name: "enabled", label: "Enabled", input: { kind: "checkbox", checked: true } },
              { name: "colour", label: "Colour", input: { kind: "select", options: [{ value: "red", label: "Red" }, "junk"] } },
              { name: "size", label: "Size", required: true, input: { kind: "select", options: [{ value: "s", label: "S" }], value: "s" } },
              { name: "email", label: "Email", input: { kind: "email" } },
              { name: "site", label: "Site", input: { kind: "url", value: "https://x.example" } },
              { name: "token", label: "Token", input: { kind: "hidden", value: "abc" } },
              { name: "nolabel", input: { kind: "mystery" } },
              { name: "noinput", label: "No input" },
              { name: "__proto__", label: "Hostile", input: { kind: "text" } },
              { name: "Bad Name", label: "Bad name", input: { kind: "text" } },
              { name: "greeting", label: "Duplicate", input: { kind: "text" } },
              { label: "No name", input: { kind: "text" } },
              "junk",
            ],
          },
        ])}
        admin
      />,
      { errors: { greeting: "Too friendly." } },
    );
    expect(screen.queryByLabelText("Hostile")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Bad name")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Duplicate")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Token")).not.toBeInTheDocument();
    const greeting = screen.getByRole("textbox", { name: /Greeting/ });
    expect(greeting).toHaveValue("Hi");
    expect(greeting).toBeRequired();
    expect(greeting).toHaveAccessibleDescription("Shown. Too friendly.");
    const count = screen.getByRole("spinbutton", { name: "Count" });
    expect(count).toHaveAttribute("min", "1");
    expect(count).toHaveAttribute("max", "9");
    expect(screen.getByRole("spinbutton", { name: "Bad number" })).toHaveValue(null);
    expect(within(screen.getByRole("combobox", { name: /Size/ })).getAllByRole("option")).toHaveLength(1);
    expect(screen.getByRole("textbox", { name: "Email" })).toHaveAttribute("type", "email");
    expect(screen.getByRole("textbox", { name: "Site" })).toHaveAttribute("type", "url");
    expect(screen.getByRole("textbox", { name: "nolabel" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "No input" })).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Notes" }), { target: { value: "N" } });
    fireEvent.change(count, { target: { value: "5" } });
    await userEvent.click(screen.getByRole("checkbox", { name: "Enabled" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Colour" }), "red");
    await userEvent.click(screen.getByRole("button", { name: "Save settings" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/plugins/hello/settings", method: "post" });
    expect(sent.data).toMatchObject({
      greeting: "Hi",
      notes: "N",
      count: "5",
      bad_number: "",
      enabled: "false",
      colour: "red",
      size: "s",
      email: "",
      site: "https://x.example",
      token: "abc",
    });
  });

  it("submits GET forms and defaults the label", async () => {
    const visits = spyVisits();
    renderWithPage(<UiDocumentView pluginId="hello" document={doc([{ type: "form", action: "?", method: "GET", fields: "nope" }])} admin />);
    await userEvent.click(screen.getByRole("button", { name: "Submit" }));
    expect(visit(visits)).toMatchObject({ url: "/plugins/hello/?", method: "get" });
  });

  it("renders sections, bounds depth like the SDK and ignores unknown nodes", () => {
    const nest = (levels: number, leaf: string): unknown => {
      let node: unknown = { type: "text", text: leaf };
      for (let i = 0; i < levels; i += 1) {
        node = { type: "section", children: [node] };
      }
      return node;
    };
    render(
      <UiDocumentView
        pluginId="hello"
        document={doc([
          { type: "section", title: "Group", children: [{ type: "text", text: "inside" }] },
          { type: "html", html: "<script>alert(1)</script>" },
          null,
          "string node",
          nest(MAX_DEPTH - 1, "at the limit"),
          nest(MAX_DEPTH, "too deep"),
        ])}
      />,
    );
    expect(screen.getByRole("heading", { name: "Group" })).toBeInTheDocument();
    expect(screen.getByText("inside")).toBeInTheDocument();
    expect(screen.queryByText(/alert/)).not.toBeInTheDocument();
    expect(screen.getByText("at the limit")).toBeInTheDocument();
    expect(screen.queryByText("too deep")).not.toBeInTheDocument();
  });

  it("refuses unknown versions and malformed documents", () => {
    const { rerender } = render(<UiDocumentView pluginId="hello" document={{ ...HELLO_PAGE, version: 2 }} />);
    expect(screen.getByRole("alert")).toHaveTextContent("cannot display");
    rerender(<UiDocumentView pluginId="hello" document={"garbage" as unknown as UiDocument} />);
    expect(screen.getByRole("alert")).toHaveTextContent("cannot display");
  });

  it("renders an empty body", () => {
    const { container } = render(<UiDocumentView pluginId="hello" document={{ version: 1, title: "Empty" }} />);
    expect(container.querySelector(".ui-document")).toBeEmptyDOMElement();
  });
});

describe("UiDocumentView refuses forms asking for secrets", () => {
  for (const [name, label] of [
    ["password", "Password"],
    ["code", "Your PIN"],
    ["key", "API key"],
    ["q", "Card number"],
  ] as const) {
    it(`blocks a ${name} / ${label} field`, () => {
      const doc: UiDocument = {
        version: 1,
        title: "Sign in",
        body: [
          {
            type: "form",
            action: "login",
            submit_label: "Go",
            fields: [
              { name: "user", label: "User", input: { kind: "text" } },
              { name, label, input: { kind: "text" } },
            ],
          },
        ],
      };
      renderWithPage(<UiDocumentView pluginId="hello" document={doc} />);
      expect(screen.getByRole("alert")).toHaveTextContent("Form blocked");
      expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Go" })).not.toBeInTheDocument();
    });
  }

  it("says that the server took a form out, and shows the rest of the page", () => {
    renderWithPage(<UiDocumentView pluginId="hello" document={doc([{ type: "form", withheld: true }, { type: "text", text: "Below" }])} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Form blocked");
    expect(screen.getByText("Below")).toBeInTheDocument();
  });

  it("draws a quiet form's button plain", () => {
    const body = [true, false].map((quiet) => ({ type: "form", action: "x", submit_label: quiet ? "Take back" : "Approve", quiet, fields: [] }));
    renderWithPage(<UiDocumentView pluginId="hello" document={doc(body)} admin />);
    expect(screen.getByRole("button", { name: "Take back" }).className).not.toContain("primary");
    expect(screen.getByRole("button", { name: "Approve" }).className).toContain("primary");
  });
});
