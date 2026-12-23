import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiDocument, UiNode } from "../../types/ui-document";
import { UiDocumentView } from "../UiDocumentView";

const show = (body: UiNode[]) => render(<UiDocumentView pluginId="shop" document={{ version: 1, title: "T", body } satisfies UiDocument} />);

describe("while a visitor types", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });
  const pause = () => {
    act(() => {
      vi.advanceTimersByTime(1100);
    });
  };

  it("counts at once in sight, and is read out after a pause", () => {
    show([{ type: "form", action: "send", submit_label: "Send", fields: [{ name: "about", label: "About", count: true, input: { kind: "text", max_length: 10 } }, { name: "more", label: "More", count: true, input: { kind: "textarea" } }] }]);
    expect(screen.getByText("Characters: 0 of 10")).toHaveAttribute("aria-hidden", "true");
    expect(screen.getAllByRole("status").every((status) => status.textContent === "")).toBe(true);
    fireEvent.input(screen.getByRole("textbox", { name: "About" }), { target: { value: "né 😀" } });
    expect(screen.getByText("Characters: 4 of 10")).toBeInTheDocument();
    expect(screen.getAllByRole("status")[0]).toHaveTextContent("");
    pause();
    expect(screen.getAllByRole("status")[0]).toHaveTextContent("Characters: 4 of 10");
    expect(screen.getByText("Characters: 0")).toBeInTheDocument();
  });

  it("offers the likely address and changes nothing by itself", () => {
    show([{ type: "form", action: "send", submit_label: "Send", fields: [{ name: "email", label: "Email", suggest: true, input: { kind: "email" } }] }]);
    const email = screen.getByRole("textbox", { name: "Email" });
    fireEvent.input(email, { target: { value: "ada@gmial.com" } });
    expect(screen.queryByRole("button", { name: /^Use/ })).not.toBeInTheDocument();
    pause();
    expect(screen.getByRole("status")).toHaveTextContent("Did you mean ada@gmail.com?");
    expect(email).toHaveValue("ada@gmial.com");
    fireEvent.click(screen.getByRole("button", { name: "Use ada@gmail.com" }));
    expect(email).toHaveValue("ada@gmail.com");
    expect(email).toHaveFocus();
    pause();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });
});

describe("the confirmation", () => {
  it("takes the focus, or is only announced", () => {
    show([{ type: "answer", children: [{ type: "text", text: "Thank you" }] }]);
    expect(screen.getByText("Thank you").closest(".ui-answer")).toHaveFocus();
    show([{ type: "answer", focus: false, children: [{ type: "text", text: "Quietly" }] }]);
    expect(screen.getByRole("status")).toHaveTextContent("Quietly");
    expect(screen.getByRole("status")).not.toHaveFocus();
  });

  it("does not take the focus from someone who types", () => {
    render(<input aria-label="Other" />);
    screen.getByRole("textbox", { name: "Other" }).focus();
    show([{ type: "answer", children: [{ type: "text", text: "Thank you" }] }]);
    expect(screen.getByRole("textbox", { name: "Other" })).toHaveFocus();
  });
});
