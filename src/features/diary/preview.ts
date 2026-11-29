import type { Row } from "../../lib/api";
import { parseJson } from "../../lib/json";
import { richPlain } from "../../lib/rich";

// How a diary entry reads in lists. An entry stores its field values as one
// JSON object in `values_json` ({ fieldKey: value }); `mood` is a copy of its
// rating field, kept in its own column.

/**
 * A diary entry as one line: every filled text field, in template order
 * ("" when values_json is not valid JSON). A long-text field is stored as
 * editor blocks (JSON, see lib/rich), so each value goes through richPlain
 * to show its text, not the JSON.
 * Used by: features/diary/Diary (lists, week view), features/home/widgets (diary widget).
 */
export function diaryPreview(r: Row) {
  const values = parseJson<Record<string, unknown>>(r.values_json, {});
  return Object.values(values ?? {})
    .filter((x): x is string => typeof x === "string" && !!x)
    .map((x) => richPlain(x))
    .filter((x) => x)
    .join(" · ");
}

/**
 * The mood rating as stars ("★★★"), or "" when not rated.
 * Used by: features/diary/Diary, features/home/widgets (diary widget).
 */
export const moodStars = (r?: Row) => (r?.mood ? "★".repeat(r.mood) : "");
