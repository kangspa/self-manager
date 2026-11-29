import type { Row } from "../../lib/api";

// How a diary entry reads in lists. An entry stores its field values as one
// JSON object in `values_json` ({ fieldKey: value }); `mood` is a copy of its
// rating field, kept in its own column.

/**
 * A diary entry as one line: every filled text field, in template order.
 * ("" when values_json is not valid JSON.) Gotcha: values are joined as
 * stored, so a long-text field saved as editor blocks (JSON, see lib/rich)
 * is not turned into plain text here (richPlain is not applied).
 * Used by: features/diary/Diary (lists, week view), features/home/widgets (diary widget).
 */
export function diaryPreview(r: Row) {
  try {
    return Object.values(JSON.parse(r.values_json)).filter((x) => typeof x === "string" && x).join(" · ");
  } catch {
    return "";
  }
}

/**
 * The mood rating as stars ("★★★"), or "" when not rated.
 * Used by: features/diary/Diary.
 */
export const moodStars = (r?: Row) => (r?.mood ? "★".repeat(r.mood) : "");
