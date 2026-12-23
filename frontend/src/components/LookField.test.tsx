import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { CLASSIC, MODERN, lookCode, readLook } from "../lib/formLook";
import { renderWithPage } from "../test/harness";
import { LookField } from "./LookField";

function Edited({ said }: { said: (value: string) => void }) {
  const [value, setValue] = useState("");
  return (
    <LookField
      id="look"
      label="Look"
      value={value}
      onChange={(next) => {
        setValue(next);
        said(next);
      }}
    />
  );
}

describe("the look of a form", () => {
  it("is chosen part by part, copied as text and taken back", async () => {
    const said = vi.fn();
    renderWithPage(<Edited said={said} />);
    const look = within(screen.getByRole("group", { name: "Look" }));
    expect(look.getByRole("button", { name: "As the theme has it" })).toBeDisabled();
    await userEvent.selectOptions(look.getByRole("combobox", { name: "Colours" }), "On the theme’s accent");
    await userEvent.selectOptions(look.getByRole("combobox", { name: "Corners" }), "Round");
    expect(said).toHaveBeenLastCalledWith("colours=accent;corners=round");
    const text = look.getByRole("textbox", { name: "This look as text" });
    expect(text).toHaveValue("colours=accent;corners=round");
    await userEvent.selectOptions(look.getByRole("combobox", { name: "Colours" }), "Of the page");
    expect(said).toHaveBeenLastCalledWith("corners=round");

    await userEvent.clear(text);
    await userEvent.click(text);
    await userEvent.paste("colours=red");
    expect(text).toHaveAccessibleDescription(/This is not a look/);
    expect(said).toHaveBeenLastCalledWith("");
    await userEvent.clear(text);
    await userEvent.click(text);
    await userEvent.paste(" frame=line ; boxes=filled ");
    expect(said).toHaveBeenLastCalledWith("boxes=filled;frame=line");
    expect(look.getByRole("combobox", { name: "Boxes" })).toHaveValue("filled");

    await userEvent.click(look.getByRole("button", { name: "Modern" }));
    expect(said).toHaveBeenLastCalledWith(MODERN);
    await userEvent.click(look.getByRole("button", { name: "Classic" }));
    expect(said).toHaveBeenLastCalledWith(CLASSIC);
    await userEvent.click(look.getByRole("button", { name: "As the theme has it" }));
    expect(said).toHaveBeenLastCalledWith("");
  });

  it("is names and nothing else", () => {
    for (const code of [MODERN, CLASSIC, ""]) {
      expect(lookCode(readLook(code) ?? { colours: "x" })).toBe(code);
    }
    for (const bad of ["colours", "colours=red", "x=y", "colours=page;colours=page", "__proto__=x", "corners=round;}body{"]) {
      expect(readLook(bad)).toBeNull();
    }
    expect(lookCode({ colours: "url(x)", frame: "line" })).toBe("frame=line");
  });
});
