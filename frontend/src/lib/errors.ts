import type { ValidationErrors } from "../types/contract";

/** The message for `key` as a list (empty when the field is valid), for `<Field errors>`. */
export function errorList(errors: ValidationErrors, key: string): string[] {
  const message = errors[key];
  return message === undefined || message === "" ? [] : [message];
}
