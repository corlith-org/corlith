/**
 * The kinds of value the table of properties has, for controls made from it. Nothing here names a
 * property: what the table gains has a control as soon as its kind of value is one of these.
 */
import { TABLE, type Property } from "../compile/compile";

export type TypeRef = Property["value"];
export type ValueType = Exclude<TypeRef, string>;
export type LengthType = Extract<ValueType, { type: "length" }>;
export type NumberType = Extract<ValueType, { type: "number" | "whole" }>;

/** The type itself, whether the table names it or writes it out. */
export function typeOf(ref: TypeRef): ValueType {
  if (typeof ref !== "string") {
    return ref;
  }
  const type = Object.hasOwn(TABLE.types, ref) ? TABLE.types[ref] : undefined;
  if (type === undefined) {
    throw new Error(`the table has no type ${ref}`);
  }
  return type;
}

/** What every control of a value is given. */
export interface ControlProps<T = unknown> {
  /** The accessible name, and the visible one where the control shows its own. */
  label: string;
  /** On the first field, for a label elsewhere. */
  id?: string;
  /** The value that holds here, set here or not; `undefined` when only the theme decides. */
  value: T | undefined;
  /** `gesture` names one drag: all its changes are one step of undo. */
  onChange: (value: T, gesture?: string) => void;
  /** Let go, or left: the next change is a step of its own. */
  onDone: () => void;
  /** Takes the value away; what is left then is a wider screen's, the plain look's or the theme's. */
  onClear?: () => void;
  /** Id of the text that says where the value comes from. */
  describedBy?: string;
  /** What the browser draws now, as CSS, when nothing is set. */
  drawn?: string;
}

/** `object` without one of its keys. */
export function without<T extends object, Key extends keyof T>(object: T, key: Key): Omit<T, Key> {
  const next: Partial<T> = { ...object };
  Reflect.deleteProperty(next, key);
  return next as Omit<T, Key>;
}

/** A value inside a value: which property it belongs to, and its own name there. */
export interface Within {
  property: string;
  /** The field, form or property's own name. */
  key: string;
}
