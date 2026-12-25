/** `record[key]` when it is the record's own property (a key like `constructor` resolves nothing). */
export function own<T>(record: Readonly<Record<string, T>>, key: string): T | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}
