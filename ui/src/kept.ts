// A view's small choice (which sub-tab) kept while the app runs: switching away and back finds it
// as it was, not reset. By key (the view, and whose: a chat's panel, say).
import { useState } from "react";

const kept = new Map<string, unknown>();

export function useKept<T>(key: string, init: T): [T, (v: T) => void] {
  const [v, setV] = useState<T>(() => (kept.has(key) ? (kept.get(key) as T) : init));
  return [v, (x: T) => (kept.set(key, x), setV(x))];
}
