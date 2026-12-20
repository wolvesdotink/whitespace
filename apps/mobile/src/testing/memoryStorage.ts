import type { KeyValue } from "../stories/opened";

/** A local storage in memory. A `failing` one throws on every call, as a blocked one does. */
export function memoryStorage(failing = false): KeyValue {
  const data = new Map<string, string>();
  const reach = () => {
    if (failing) throw new Error("The storage is blocked.");
    return data;
  };
  return {
    getItem: (key) => reach().get(key) ?? null,
    setItem: (key, value) => void reach().set(key, value),
    removeItem: (key) => void reach().delete(key),
  };
}
