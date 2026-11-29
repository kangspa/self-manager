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
