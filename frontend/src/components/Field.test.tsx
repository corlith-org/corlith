import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Field, Fieldset } from "./Field";

describe("Field", () => {
  it("marks required fields without changing the label text (the accessible name)", () => {
    render(
      <Field id="password" label="Password" required>
        {(control) => <input type="password" {...control} />}
      </Field>,
    );
    // Exact label match: the asterisk is CSS-generated, not text in the label.
    const input = screen.getByLabelText("Password", { exact: true });
    expect(input).toBeRequired();
    const label = document.querySelector("label[for=password]");
    expect(label?.textContent).toBe("Password");
    expect(label).toHaveClass("field__label", "field__label--required");
  });

  it("leaves optional fields unmarked", () => {
    render(
      <Field id="nickname" label="Nickname">
        {(control) => <input {...control} />}
      </Field>,
    );
    expect(screen.getByLabelText("Nickname", { exact: true })).not.toBeRequired();
    expect(document.querySelector("label[for=nickname]")).not.toHaveClass("field__label--required");
  });

  it("marks required fieldsets on the legend the same way", () => {
    render(
      <Fieldset id="tags" legend="Tags" required>
        <input aria-label="Tags item 1" />
      </Fieldset>,
    );
    const legend = screen.getByText("Tags", { exact: true });
    expect(legend.tagName).toBe("LEGEND");
    expect(legend).toHaveClass("field__label--required");
    expect(screen.getByRole("group", { name: "Tags" })).toBeInTheDocument();
  });
});
