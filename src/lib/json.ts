/**
 * JSON text -> value, or `fallback` when the text is missing or broken
 * (stored JSON can be damaged or come from another version: never throw).
 * Used by: features/diary (entry values, template fields), features/diary/preview.
 */
export function parseJson<T>(text: string | null | undefined, fallback: T): T {
  if (!text) return fallback;
  try {
    return JSON.parse(text) as T;
  } catch {
    return fallback;
  }
}

/**
 * The fields of `after` that differ from `before`: a dialog saves only these, so
 * a change of another field merged in meanwhile (a sync) is not written back.
 * Used by: features/ledger/Subscriptions, features/work/ProjectModal.
 */
export const changedOnly = (before: Record<string, unknown>, after: Record<string, unknown>) =>
  Object.fromEntries(Object.entries(after).filter(([k, v]) => v !== before[k]));
