import type { Row } from "../../lib/api";

/** List order: the order you arranged, or by a date (goals without that date go last). */
export type GoalSort = "manual" | "start_asc" | "start_desc" | "end_asc" | "end_desc";
export const GOAL_SORTS: [GoalSort, string][] = [["manual", "기본 순서"], ["start_asc", "시작일 빠른순"], ["start_desc", "시작일 늦은순"], ["end_asc", "종료일 빠른순"], ["end_desc", "종료일 늦은순"]];
export function sortGoals(rows: Row[], s: GoalSort) {
  if (s === "manual") return rows;
  const col = s.startsWith("start") ? "start_date" : "end_date";
  const dir = s.endsWith("asc") ? 1 : -1;
  return [...rows].sort((a, b) => {
    const x = a[col] as string | null;
    const y = b[col] as string | null;
    if (!x || !y) return x ? -1 : y ? 1 : 0;
    return x < y ? -dir : x > y ? dir : 0;
  });
}
/** The manual order as the database sorts it. */
export const GOAL_ORDER: [string, "asc" | "desc"][] = [["sort", "asc"], ["start_date", "asc"], ["id", "desc"]];
