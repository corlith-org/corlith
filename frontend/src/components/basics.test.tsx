import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { renderWithPage, spyVisits, visit } from "../test/harness";
import { Button, ButtonLink } from "./Button";
import { DataTable } from "./DataTable";
import { Badge, Notice, PublishedBadge, Time } from "./display";
import { CheckboxField, Field, Fieldset } from "./Field";
import { FlashMessages } from "./FlashMessages";
import { PageHeader } from "./PageHeader";
import { Pagination } from "./Pagination";
import { ReorderControls } from "./ReorderControls";
import { TextInput } from "./inputs";

describe("Button / ButtonLink", () => {
  it("defaults to a non-submitting secondary button", () => {
    render(<Button>Go</Button>);
    const button = screen.getByRole("button", { name: "Go" });
    expect(button).toHaveAttribute("type", "button");
    expect(button).toHaveClass("btn", "btn--secondary");
  });

  it("supports variants, submit type and links", async () => {
    const visits = spyVisits();
    render(
      <>
        <Button type="submit" variant="danger" className="x">
          Delete
        </Button>
        <ButtonLink href="/admin/people" variant="primary">
          People
        </ButtonLink>
        <ButtonLink href="/admin">Plain</ButtonLink>
      </>,
    );
    expect(screen.getByRole("button", { name: "Delete" })).toHaveAttribute("type", "submit");
    expect(screen.getByRole("button", { name: "Delete" })).toHaveClass("btn--danger", "x");
    const link = screen.getByRole("link", { name: "People" });
    expect(link).toHaveClass("btn--primary");
    expect(screen.getByRole("link", { name: "Plain" })).toHaveClass("btn--secondary");
    await userEvent.click(link);
    expect(visit(visits).url).toContain("/admin/people");
  });
});

describe("Field", () => {
  it("wires label, description and errors to the control", () => {
    render(
      <Field id="title" label="Title" description="Shown in lists." errors={["Required.", "Too short."]} required>
        {(control) => <TextInput {...control} value="" onValueChange={vi.fn()} />}
      </Field>,
    );
    const input = screen.getByRole("textbox", { name: /Title/ });
    expect(input).toBeRequired();
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAccessibleDescription("Shown in lists. Required. Too short.");
  });

  it("omits aria attributes when there is nothing to describe", () => {
    render(<Field id="plain" label="Plain">{(control) => <TextInput {...control} value="" onValueChange={vi.fn()} />}</Field>);
    const input = screen.getByRole("textbox", { name: "Plain" });
    expect(input).not.toHaveAttribute("aria-describedby");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toBeRequired();
  });

  it("renders checkbox fields", async () => {
    const onChange = vi.fn();
    render(
      <CheckboxField id="pub" label="Published" description="Visible to all." errors={["Bad"]} checked={false} onCheckedChange={onChange} />,
    );
    const box = screen.getByRole("checkbox", { name: "Published" });
    expect(box).toHaveAccessibleDescription("Visible to all. Bad");
    expect(box).toHaveAttribute("aria-invalid", "true");
    await userEvent.click(box);
    expect(onChange).toHaveBeenCalledWith(true);
  });

  it("renders a plain checkbox field without description", () => {
    render(<CheckboxField id="x" label="X" checked onCheckedChange={vi.fn()} disabled />);
    const box = screen.getByRole("checkbox", { name: "X" });
    expect(box).toBeChecked();
    expect(box).toBeDisabled();
    expect(box).not.toHaveAttribute("aria-describedby");
  });

  it("renders fieldsets with legend and errors", () => {
    render(
      <Fieldset id="roles" legend="Roles" description="Pick some." errors={["Pick one."]} required className="extra">
        <input type="checkbox" aria-label="Editor" />
      </Fieldset>,
    );
    const group = screen.getByRole("group", { name: /Roles/ });
    expect(group).toHaveAccessibleDescription("Pick some. Pick one.");
    expect(group).toHaveClass("extra", "field--invalid");
  });

  it("renders a fieldset without extras", () => {
    render(<Fieldset id="g" legend="Group">content</Fieldset>);
    expect(screen.getByRole("group", { name: "Group" })).not.toHaveAttribute("aria-describedby");
  });
});

describe("DataTable", () => {
  const columns = [
    { key: "name", header: "Name", rowHeader: true, render: (row: { id: string; name: string }) => row.name },
    { key: "id", header: "Id", render: (row: { id: string; name: string }) => row.id, className: "mono" },
  ];

  it("renders rows with row headers and a caption", () => {
    render(<DataTable caption="Things" columns={columns} rows={[{ id: "1", name: "One" }]} rowKey={(row) => row.id} empty="None" />);
    const table = screen.getByRole("table", { name: "Things" });
    expect(within(table).getByRole("rowheader", { name: "One" })).toBeInTheDocument();
    expect(within(table).getByRole("cell", { name: "1" })).toHaveClass("mono");
    expect(within(table).getAllByRole("columnheader")).toHaveLength(2);
  });

  it("can fold with three columns, and is a table for screen readers all the same", () => {
    const wide = [...columns, { key: "act", header: <span>Actions</span>, className: "table__actions", render: () => <button type="button">Edit</button> }];
    render(<DataTable caption="Things" columns={wide} rows={[{ id: "1", name: "One" }]} rowKey={(row) => row.id} empty="None" />);
    const table = screen.getByRole("table", { name: "Things" });
    expect(table).toHaveClass("table--folds");
    expect(table).toHaveAttribute("role", "table");
    expect(within(table).getByRole("rowheader", { name: "One" })).toHaveClass("table__name");
    // The heading stands before the value when the row is folded; one that is no plain text does not.
    expect(within(table).getByRole("cell", { name: "1" })).toHaveAttribute("data-label", "Id");
    expect(within(table).getByRole("cell", { name: "Edit" })).not.toHaveAttribute("data-label");
  });

  it("shows the empty state", () => {
    render(<DataTable caption="Things" columns={columns} rows={[]} rowKey={(row) => row.id} empty="Nothing here." />);
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    expect(screen.getByText("Nothing here.")).toBeInTheDocument();
  });
});

describe("Pagination", () => {
  it("renders nothing without items", () => {
    const { container } = render(<Pagination total={0} limit={10} offset={0} path="/x" />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows a summary only for a single page", () => {
    render(<Pagination total={3} limit={10} offset={0} path="/x" />);
    expect(screen.getByText("Showing 1–3 of 3")).toBeInTheDocument();
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
  });

  it("links previous and next pages, preserving filters", () => {
    render(<Pagination total={45} limit={10} offset={20} path="/admin/content/content" query={{ subtype: "article", q: "" }} />);
    expect(screen.getByRole("navigation", { name: "Pagination" })).toBeInTheDocument();
    expect(screen.getByText("Showing 21–30 of 45")).toBeInTheDocument();
    expect(screen.getByText("Page 3 of 5")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/admin/content/content?subtype=article&offset=10");
    expect(screen.getByRole("link", { name: "Next" })).toHaveAttribute("href", "/admin/content/content?subtype=article&offset=30");
  });

  it("drops the offset for the first page and disables the edges", () => {
    const { rerender } = render(<Pagination total={15} limit={10} offset={10} path="/p" />);
    expect(screen.getByRole("link", { name: "Previous" })).toHaveAttribute("href", "/p");
    expect(screen.getByText("Next")).toHaveAttribute("aria-disabled", "true");
    rerender(<Pagination total={15} limit={10} offset={0} path="/p" />);
    expect(screen.getByText("Previous")).toHaveAttribute("aria-disabled", "true");
  });

  it("treats a zero limit as one page", () => {
    render(<Pagination total={4} limit={0} offset={0} path="/p" />);
    expect(screen.getByText("Showing 1–4 of 4")).toBeInTheDocument();
  });
});

describe("FlashMessages", () => {
  it("announces messages in a live region and lets them be dismissed", async () => {
    renderWithPage(
      <FlashMessages />,
      {},
      {
        flash: {
          messages: [
            { level: "success", message: "Saved." },
            { level: "error", message: "Broken." },
          ],
        },
      },
    );
    const region = screen.getByRole("status");
    expect(region).toHaveAttribute("aria-live", "polite");
    expect(region).toHaveTextContent("Success: Saved.");
    expect(region).toHaveTextContent("Error: Broken.");
    await userEvent.click(screen.getAllByRole("button", { name: "Dismiss message" })[0]!);
    expect(region).not.toHaveTextContent("Saved.");
    expect(region).toHaveTextContent("Broken.");
  });

  it("keeps an empty live region", () => {
    renderWithPage(<FlashMessages />);
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("ignores malformed flash data", () => {
    const malformed: unknown = {
      messages: [{ level: "shout", message: "x" }, { level: "info" }, "text", null, { level: "info", message: "Kept." }],
    };
    renderWithPage(<FlashMessages />, {}, { flash: malformed as never });
    expect(screen.getAllByRole("button", { name: "Dismiss message" })).toHaveLength(1);
    expect(screen.getByRole("status")).toHaveTextContent("Information: Kept.");
  });

  it("handles a non-array messages value", () => {
    renderWithPage(<FlashMessages />, {}, { flash: { messages: "nope" } as never });
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });
});

describe("PageHeader", () => {
  it("sets the heading, document title, description and actions", () => {
    render(<PageHeader title="People" description="Everyone." actions={<button type="button">Add</button>} />);
    expect(screen.getByRole("heading", { level: 1, name: "People" })).toBeInTheDocument();
    expect(document.title).toBe("People");
    expect(screen.getByText("Everyone.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add" })).toBeInTheDocument();
  });

  it("renders without optional parts", () => {
    const { container } = render(<PageHeader title="Bare" />);
    expect(container.querySelector(".page-header__actions")).toBeNull();
    expect(container.querySelector(".page-header__description")).toBeNull();
  });
});

describe("display", () => {
  it("renders badges, time and notices", () => {
    render(
      <>
        <Badge>Plain</Badge>
        <PublishedBadge published />
        <PublishedBadge published={false} />
        <Time value="2026-01-02T03:04:05Z" />
        <Notice title="Heads up">Info body</Notice>
        <Notice level="error" className="x">
          Error body
        </Notice>
      </>,
    );
    expect(screen.getByText("Plain")).toHaveClass("badge--neutral");
    expect(screen.getByText("Published")).toHaveClass("badge--success");
    expect(screen.getByText("Unpublished")).toHaveClass("badge--neutral");
    expect(document.querySelector("time")).toHaveAttribute("dateTime", "2026-01-02T03:04:05Z");
    expect(screen.getByText("Heads up")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Error body");
    expect(screen.getByText("Info body").closest(".notice")).not.toHaveAttribute("role");
  });
});

describe("Time", () => {
  const value = "2026-12-22T23:27:00Z";
  const shown = () => document.querySelector("time")?.textContent;

  it("shows the reader's own clock until the site has a zone", () => {
    renderWithPage(<Time value={value} />);
    expect(shown()).toMatch(/11:27.PM$/);
  });

  it.each([["America/Denver", /4:27.PM$/], ["UTC", /11:27.PM UTC$/]])("shows the clock of the site's zone %s", (time_zone, expected) => {
    renderWithPage(<Time value={value} />, { site: { name: "S", time_zone } });
    expect(shown()).toMatch(expected);
  });
});

describe("ReorderControls", () => {
  it("moves, removes and disables at the edges", async () => {
    const onMove = vi.fn();
    const onRemove = vi.fn();
    render(<ReorderControls index={0} count={2} itemLabel="Tags item 1" onMove={onMove} onRemove={onRemove} />);
    expect(screen.getByRole("button", { name: "Move Tags item 1 up" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Move Tags item 1 down" }));
    expect(onMove).toHaveBeenCalledWith(0, 1);
    await userEvent.click(screen.getByRole("button", { name: "Remove Tags item 1" }));
    expect(onRemove).toHaveBeenCalled();
  });

  it("moves up and confirms removal when asked", async () => {
    const onMove = vi.fn();
    const onRemove = vi.fn();
    render(
      <ReorderControls
        index={1}
        count={2}
        itemLabel="field Body"
        onMove={onMove}
        onRemove={onRemove}
        confirmRemove={{ title: "Remove Body?", message: "Data goes." }}
      />,
    );
    expect(screen.getByRole("button", { name: "Move field Body down" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Move field Body up" }));
    expect(onMove).toHaveBeenCalledWith(1, 0);
    await userEvent.click(screen.getByRole("button", { name: "Remove field Body" }));
    expect(onRemove).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
    expect(onRemove).toHaveBeenCalled();
  });
});

describe("inputs keep controlled state", () => {
  it("round-trips text", async () => {
    function Harness() {
      const [value, setValue] = useState("");
      return <TextInput aria-label="Name" value={value} onValueChange={setValue} />;
    }
    render(<Harness />);
    await userEvent.type(screen.getByRole("textbox", { name: "Name" }), "abc");
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("abc");
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "" } });
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("");
  });
});
