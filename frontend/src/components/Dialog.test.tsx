import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ConfirmAction, ConfirmDialog, Dialog } from "./Dialog";

describe("Dialog", () => {
  it("opens and closes the native dialog with the open prop", () => {
    const onClose = vi.fn();
    const { rerender } = render(
      <Dialog open={false} title="Hello" onClose={onClose} footer={<button type="button">OK</button>}>
        Body
      </Dialog>,
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    rerender(
      <Dialog open title="Hello" onClose={onClose} footer={<button type="button">OK</button>}>
        Body
      </Dialog>,
    );
    const dialog = screen.getByRole("dialog", { name: "Hello" });
    expect(dialog).toHaveAttribute("open");
    rerender(
      <Dialog open={false} title="Hello" onClose={onClose} footer={null}>
        Body
      </Dialog>,
    );
    expect(document.querySelector("dialog")).not.toHaveAttribute("open");
    expect(onClose).toHaveBeenCalled();
  });

  it("stays open when a dialog inside it closes", () => {
    const [outer, inner] = [vi.fn(), vi.fn()];
    render(
      <Dialog open title="Outer" onClose={outer} footer={null}>
        <Dialog open title="Inner" onClose={inner} footer={null}>
          Body
        </Dialog>
      </Dialog>,
    );
    fireEvent(screen.getByRole("dialog", { name: "Inner" }), new Event("close"));
    expect(inner).toHaveBeenCalledTimes(1);
    expect(outer).not.toHaveBeenCalled();
  });

  it("reports Escape (the native close event)", () => {
    const onClose = vi.fn();
    render(
      <Dialog open title="Esc" onClose={onClose} footer={null}>
        Body
      </Dialog>,
    );
    fireEvent(screen.getByRole("dialog"), new Event("close"));
    expect(onClose).toHaveBeenCalled();
  });
});

describe("ConfirmDialog", () => {
  it("puts Cancel first and confirms", async () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    render(<ConfirmDialog open title="Delete it?" message="Gone forever." confirmLabel="Delete" onConfirm={onConfirm} onCancel={onCancel} />);
    const dialog = screen.getByRole("dialog", { name: "Delete it?" });
    const buttons = within(dialog).getAllByRole("button");
    expect(buttons.map((button) => button.textContent)).toEqual(["Cancel", "Delete"]);
    expect(buttons[1]).toHaveClass("btn--danger");
    await userEvent.click(buttons[0]!);
    expect(onCancel).toHaveBeenCalled();
    await userEvent.click(buttons[1]!);
    expect(onConfirm).toHaveBeenCalled();
  });
});

describe("ConfirmAction", () => {
  it("runs the action only after confirmation", async () => {
    const onConfirm = vi.fn();
    render(<ConfirmAction label="Delete" ariaLabel="Delete Hello" title="Delete Hello?" message="Sure?" onConfirm={onConfirm} />);
    const trigger = screen.getByRole("button", { name: "Delete Hello" });
    expect(trigger).toHaveAttribute("aria-haspopup", "dialog");
    await userEvent.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "Delete Hello?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onConfirm).not.toHaveBeenCalled();
    expect(dialog).not.toHaveAttribute("open");
    await userEvent.click(trigger);
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("uses a primary tone for non-danger actions", async () => {
    render(<ConfirmAction label="Revert" variant="secondary" confirmLabel="Yes, revert" title="Revert?" message="Ok?" onConfirm={vi.fn()} />);
    await userEvent.click(screen.getByRole("button", { name: "Revert" }));
    expect(within(screen.getByRole("dialog")).getByRole("button", { name: "Yes, revert" })).toHaveClass("btn--primary");
  });
});
