/** A JSON value, as stored in entity fields and sent in form bodies. */
export type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
