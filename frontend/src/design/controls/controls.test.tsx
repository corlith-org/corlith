/**
 * Every property of `crates/corlith-design/properties.json` has a control. The tests read the
 * table: what is added there and has no words, no control, or a control that makes what the
 * table refuses is named by its name when they fail.
 */
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ICONS } from "../../components/parts/basic/more-icons";
import { t } from "../../test/messages";
import type { Colour, Length } from "../../types/design";
import { TABLE, type Property } from "../compile/compile";
import { declaration, Refusal } from "../compile/table";
import { groupsOf } from "../inspector/groups";
import { StyleFields } from "../inspector/StyleFields";
import { amountOf, converted, initial, initialForm, lengthAmount } from "./amounts";
import { LengthControl, NumberInput } from "./basic";
import { ColourControl } from "./ColourControl";
import { BUILT_IN } from "./colours";
import { NO_SITE, SurroundingsProvider } from "./surroundings";
import { typeOf, type LengthType, type TypeRef } from "./types";
import { ValueControl } from "./ValueControl";
import { hasWords } from "./words";

const ALL = [...new Set(Object.values(TABLE.kinds).flatMap((areas) => Object.values(areas).flat()))];
const FILE = "0190a000-0000-7000-8000-0000000000aa";

afterEach(() => {
  vi.unstubAllGlobals();
});

/** Every name a control of the value shows, and whether the catalogue has it. */
function wordless(ref: TypeRef, property: string, key: string): string[] {
  const type = typeOf(ref);
  switch (type.type) {
    case "choice":
      return Object.keys(type.choices).filter((name) => !hasWords.choice(t, key, name)).map((name) => `choice ${key}.${name}`);
    case "list":
    case "layers":
      return wordless(type.of, property, key);
    case "record":
      return Object.entries(type.fields).flatMap(([name, field]) => [...(hasWords.field(t, key, name) ? [] : [`field ${key}.${name}`]), ...wordless(field.value, key, name)]);
    case "one_of":
      return Object.entries(type.variants).flatMap(([name, variant]) => [...(hasWords.field(t, key, name) ? [] : [`field ${key}.${name}`]), ...wordless(variant, name, name)]);
    default:
      return [];
  }
}

describe("the table's properties", () => {
  it("all have words of their own", () => {
    const missing = [
      ...TABLE.properties.flatMap((property) => [...(hasWords.property(t, property.name) ? [] : [`property ${property.name}`]), ...(hasWords.group(t, property.group) ? [] : [`group ${property.group}`]), ...wordless(property.value, property.name, property.name)]),
      ...Object.entries(TABLE.kinds).flatMap(([kind, areas]) => Object.keys(areas).filter((area) => !hasWords.area(t, area)).map((area) => `area ${kind}.${area}`)),
    ];
    expect([...new Set(missing)], "no words in design_inspector.ftl").toEqual([]);
  });

  it("and so have units, named sizes, screens and icons", () => {
    const lengths = (ref: TypeRef): LengthType[] => {
      const type = typeOf(ref);
      switch (type.type) {
        case "length":
          return [type];
        case "list":
        case "layers":
          return lengths(type.of);
        case "record":
          return Object.values(type.fields).flatMap(({ value }) => lengths(value));
        case "one_of":
          return Object.values(type.variants).flatMap(lengths);
        default:
          return [];
      }
    };
    const units = new Set([...Object.values(TABLE.types).flatMap(lengths), ...TABLE.properties.flatMap(({ value }) => lengths(value))].flatMap(({ units: some }) => some));
    expect(units.size).toBeGreaterThan(4);
    const missing = [
      ...[...units].filter((unit) => !hasWords.unit(t, unit)).map((unit) => `unit ${unit}`),
      ...Object.entries(TABLE.scales).flatMap(([scale, steps]) => Object.keys(steps).filter((name) => !hasWords.size(t, scale, name)).map((name) => `size ${scale}.${name}`)),
      ...["wide", ...TABLE.devices.map(({ name }) => name)].filter((name) => !hasWords.device(t, name)).map((name) => `device ${name}`),
      ...Object.keys(ICONS).filter((name) => !hasWords.icon(t, name)).map((name) => `icon ${name}`),
    ];
    expect(missing, "no words in design_inspector.ftl").toEqual([]);
  });

  it("all have a control with a name, in every state they may differ in", () => {
    const groups = groupsOf(TABLE.properties);
    for (const state of [undefined, "hover", "focus", "active", "selected"] as const) {
      const folds = new Set(groups.flatMap((group) => [group, `${group} more`]));
      render(<StyleFields kind={null} groups={ALL} styles={undefined} target={{ state }} devices={TABLE.devices} may={() => true} set={() => undefined} done={() => undefined} say={() => undefined} folds={folds} />);
      const wanted = TABLE.properties.filter((property) => state === undefined || (property.states !== false && !(state === "focus" && property.focus === false)));
      const without = wanted.filter(({ name }) => {
        const field = document.querySelector<HTMLElement>(`[data-property="${name}"] .design-property__control`);
        const controls = field === null ? [] : [...field.querySelectorAll<HTMLElement>("input, select, button, [role=slider]")];
        return controls.length === 0 || controls.some((control) => control.getAttribute("aria-label") === null && control.textContent === "" && control.closest("label") === null);
      });
      expect(without.map(({ name }) => name), `no control (${state ?? "plain"})`).toEqual([]);
      // Nothing that would be refused is offered.
      expect(document.querySelectorAll("[data-property]")).toHaveLength(wanted.length);
      cleanup();
    }
  });

  it("begin with a value the table takes, in every form", () => {
    const refused: string[] = [];
    const attempt = (property: Property, value: unknown, what: string) => {
      try {
        declaration(TABLE, property, value);
      } catch (error) {
        refused.push(`${property.name} ${what}: ${String(error)}`);
      }
    };
    for (const property of TABLE.properties) {
      const within = { property: property.name, key: property.name };
      attempt(property, initial(property.value, within), "");
      const type = typeOf(property.value);
      const of = type.type === "layers" ? typeOf(type.of) : type;
      if (of.type === "one_of") {
        for (const [form, ref] of Object.entries(of.variants)) {
          const value = initialForm(form, ref);
          if (value !== null) {
            attempt(property, type.type === "layers" ? [value] : value, form);
          }
        }
      }
    }
    expect(refused).toEqual([]);
  });
});

/** One control with a value that is kept, as the inspector keeps it. */
function Kept({ property, from, tell }: { property: Property; from: unknown; tell: (value: unknown) => void }) {
  const [value, setValue] = useState(from);
  return (
    <SurroundingsProvider value={{ site: NO_SITE, palette: { tokens: BUILT_IN, site: [] }, rightToLeft: false, pictures: [FILE] }}>
      <ValueControl of={property.value} within={{ property: property.name, key: property.name }} label="It" value={value} onDone={() => undefined} onClear={() => { setValue(undefined); }} onChange={(next) => { tell(next); setValue(next); }} />
    </SurroundingsProvider>
  );
}

/** Values a control is tried with: none, the first, and every form. */
function starts(property: Property): unknown[] {
  const type = typeOf(property.value);
  const of = type.type === "layers" ? typeOf(type.of) : type;
  const forms = of.type === "one_of" ? Object.entries(of.variants).flatMap(([form, ref]) => initialForm(form, ref) ?? []) : [];
  return [undefined, initial(property.value, { property: property.name, key: property.name }), ...(type.type === "layers" ? forms.map((form) => [form]) : forms)];
}

describe("whatever is done with a control", () => {
  it.each(TABLE.properties.map((property) => [property.name, property] as const))("%s: the table takes what it makes", (_, property) => {
    let made = 0;
    // Collected, not thrown: an error in a handler is not one of the test's.
    const refused: string[] = [];
    const tell = (value: unknown) => {
      made += 1;
      try {
        declaration(TABLE, property, value);
      } catch (error) {
        refused.push(`${JSON.stringify(value)}: ${error instanceof Refusal ? error.reason : String(error)}`);
      }
    };
    const count = (root: ParentNode) => root.querySelectorAll("input, select, button, [role=slider]").length;
    for (const from of starts(property)) {
      const show = () => render(<Kept property={property} from={from} tell={tell} />).container;
      const all = count(show());
      cleanup();
      for (let index = 0; index < all; index += 1) {
        const control = show().querySelectorAll<HTMLElement>("input, select, button, [role=slider]")[index]!;
        if (control instanceof HTMLSelectElement) {
          for (const { value } of [...control.options]) {
            if (control.isConnected) {
              fireEvent.change(control, { target: { value } });
            }
          }
        } else if (control instanceof HTMLInputElement && (control.type === "range" || control.type === "number")) {
          for (const value of [control.max, control.min, "1", "2.5"]) {
            fireEvent.change(control, { target: { value } });
            fireEvent.blur(control);
          }
        } else if (control instanceof HTMLInputElement && control.type === "radio") {
          fireEvent.click(control);
        } else if (control instanceof HTMLButtonElement) {
          fireEvent.click(control);
          // What it opened is used too.
          for (const inner of document.querySelectorAll<HTMLButtonElement>(".design-swatches button, .design-pictures button")) {
            if (inner.isConnected) {
              fireEvent.click(inner);
            }
          }
        } else if (control.getAttribute("role") === "slider") {
          for (const key of ["ArrowRight", "ArrowUp", "ArrowLeft", "ArrowDown"]) {
            fireEvent.keyDown(control, { key });
          }
        }
        cleanup();
      }
    }
    expect(refused).toEqual([]);
    expect(made).toBeGreaterThan(0);
  });
});

describe("numbers", () => {
  const space = typeOf("space") as LengthType;
  const pad = { property: "padding", key: "padding" };

  it("are said as people say them", () => {
    const type = (name: string) => typeOf(TABLE.properties.find((property) => property.name === name)!.value);
    const amount = (name: string) => amountOf(type(name) as Parameters<typeof amountOf>[0], { property: name, key: name });
    expect(amount("opacity")).toMatchObject({ sign: "%", factor: 10, least: 0, most: 100 });
    expect(amount("line_height")).toMatchObject({ sign: "×", factor: 1000 });
    expect(lengthAmount(space, "px", pad)).toMatchObject({ from: 0, to: 160, most: 2000 });
    expect(converted({ length: 24_000, unit: "px" }, "rem", space, pad)).toEqual({ length: 1500, unit: "rem" });
    expect(converted({ length: 1500, unit: "rem" }, "px", space, pad)).toEqual({ length: 24_000, unit: "px" });
    expect(converted({ length: 500_000, unit: "px" }, "%", space, pad)).toEqual({ length: 100_000, unit: "%" });
  });

  it("are taken while they are typed, held to the bounds on leaving, and emptied to put back", () => {
    const change = vi.fn();
    const clear = vi.fn();
    const amount = lengthAmount(space, "px", pad);
    render(<NumberInput label="It" amount={amount} value={8000} onChange={change} onDone={() => undefined} onClear={clear} />);
    const field = screen.getByRole("spinbutton");
    fireEvent.change(field, { target: { value: "12.5" } });
    expect(change).toHaveBeenLastCalledWith(12_500);
    fireEvent.change(field, { target: { value: "9999" } });
    expect(change).toHaveBeenCalledTimes(1);
    fireEvent.blur(field);
    expect(change).toHaveBeenLastCalledWith(2_000_000);
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.blur(field);
    expect(clear).toHaveBeenCalledOnce();
  });

  it("a length grows with the window between two others", () => {
    let value: Length | { auto: true } | undefined = { length: 32_000, unit: "px" };
    const show = () => <LengthControl type={space} within={pad} label="Inner space" value={value} onDone={() => undefined} onChange={(next) => { value = next; }} />;
    const { rerender } = render(show());
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "between" } });
    expect(value).toEqual({ between: [{ length: 16_000, unit: "px" }, { length: 4000, unit: "vw" }, { length: 32_000, unit: "px" }] });
    rerender(show());
    fireEvent.change(within(screen.getByRole("group", { name: "Inner space" })).getByRole("spinbutton", { name: "At least" }), { target: { value: "10" } });
    expect(value).toMatchObject({ between: [{ length: 10_000 }, {}, {}] });
  });
});

describe("a colour", () => {
  const Picker = ({ start }: { start?: Colour }) => {
    const [value, setValue] = useState(start);
    return (
      <SurroundingsProvider value={{ site: NO_SITE, palette: { tokens: BUILT_IN, site: [{ name: "moss", title: "Moss", colour: { hex: "#2f6f4f" } }] }, rightToLeft: false, pictures: [] }}>
        <ColourControl none label="Text colour" value={value} onChange={setValue} onDone={() => undefined} />
        <output>{JSON.stringify(value)}</output>
      </SurroundingsProvider>
    );
  };
  const now = () => JSON.parse(document.querySelector("output")!.textContent || "null") as unknown;

  it("offers the theme's first, then the site's, then any other", () => {
    render(<Picker />);
    fireEvent.click(screen.getByRole("button", { name: "Text colour: As the theme has it" }));
    const names = within(screen.getByRole("list", { name: "Site colours" })).getAllByRole("button").map((button) => button.getAttribute("aria-label"));
    expect(names).toEqual(["Text", "Quiet text", "Page", "Surface", "Accent", "Text on accent", "Links", "Moss", "No colour"]);
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Moss" }));
    fireEvent.change(screen.getByRole("slider", { name: "Strength" }), { target: { value: "40" } });
    expect(now()).toEqual({ site: "moss", opacity: 400 });
    // How much shows through stays; all of it is no opacity at all.
    fireEvent.click(screen.getByRole("button", { name: "Accent" }));
    expect(now()).toEqual({ token: "accent", opacity: 400 });
    fireEvent.change(screen.getByRole("slider", { name: "Strength" }), { target: { value: "100" } });
    expect(now()).toEqual({ token: "accent" });
  });

  it("takes a code, says when it is none, and keeps the tint through grey", () => {
    render(<Picker start={{ hex: "#2f6f4f" }} />);
    fireEvent.click(screen.getByRole("button", { name: /^Text colour/ }));
    const code = screen.getByRole("textbox", { name: "Code" });
    fireEvent.change(code, { target: { value: "12" } });
    expect(code).toHaveAttribute("aria-invalid", "true");
    expect(now()).toEqual({ hex: "#2f6f4f" });
    fireEvent.change(code, { target: { value: "0B57D0" } });
    expect(now()).toEqual({ hex: "#0b57d0" });
    fireEvent.blur(code);
    const tint = Number(screen.getByRole<HTMLInputElement>("slider", { name: "Tint" }).value);
    const field = screen.getByRole("slider", { name: "Strength and brightness" });
    for (let step = 0; step < 10; step += 1) {
      fireEvent.keyDown(field, { key: "ArrowLeft", shiftKey: true });
    }
    expect(field).toHaveAttribute("aria-valuenow", "0");
    expect(screen.getByRole<HTMLInputElement>("slider", { name: "Tint" }).value).toBe(String(tint));
  });

  it("is dragged within the field, and no further than its edges", () => {
    render(<Picker start={{ hex: "#ff0000" }} />);
    fireEvent.click(screen.getByRole("button", { name: /^Text colour/ }));
    const field = screen.getByRole("slider", { name: "Strength and brightness" });
    field.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100);
    field.setPointerCapture = vi.fn();
    fireEvent.pointerDown(field, { button: 2, clientX: 10, clientY: 10 });
    expect(now()).toEqual({ hex: "#ff0000" });
    fireEvent.pointerDown(field, { button: 0, clientX: 50, clientY: 0 });
    expect(now()).toEqual({ hex: "#ff8080" });
    fireEvent.pointerMove(field, { clientX: 500, clientY: 50 });
    expect(now()).toEqual({ hex: "#800000" });
    fireEvent.pointerUp(field);
    fireEvent.pointerMove(field, { clientX: 0, clientY: 0 });
    expect(now()).toEqual({ hex: "#800000" });
  });

  it("is picked from the screen where the browser can", async () => {
    vi.stubGlobal("EyeDropper", class { open = () => Promise.resolve({ sRGBHex: "#aabbcc" }); });
    render(<Picker start={{ hex: "#000000" }} />);
    fireEvent.click(screen.getByRole("button", { name: /^Text colour/ }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pick from screen" }));
      await Promise.resolve();
    });
    expect(now()).toEqual({ hex: "#aabbcc" });
  });
});
