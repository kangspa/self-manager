import type { Row } from "../../lib/api";

/**
 * How goal lists are ordered, kept apart from the screens so the home widget
 * can share it without loading the goals page.
 * The database always returns goals in GOAL_ORDER (the manual order); a date
 * sort is then applied in memory by sortGoals.
 *
 * Used by: features/goals/Goals, features/home/widgets/goals.
 */

/** List order: the order you arranged, or by a date (goals without that date go last). */
export type GoalSort = "manual" | "start_asc" | "start_desc" | "end_asc" | "end_desc";
export const GOAL_SORTS: [GoalSort, string][] = [["manual", "기본 순서"], ["start_asc", "시작일 빠른순"], ["start_desc", "시작일 늦은순"], ["end_asc", "종료일 빠른순"], ["end_desc", "종료일 늦은순"]];
/** The date sorts as the goals page's narrow sort button draws them: ↑ = earliest first, ↓ = latest first. */
export const GOAL_SORTS_SHORT: Partial<Record<GoalSort, string>> = { start_asc: "시작일 ↑", start_desc: "시작일 ↓", end_asc: "종료일 ↑", end_desc: "종료일 ↓" };
/**
 * Returns `rows` in order `s`: unchanged for "manual", otherwise a sorted copy
 * by start or end date ('YYYY-MM-DD' strings compare correctly as text).
 * Goals missing that date always go last, in either direction.
 */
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
/** The ids every profile's 예정 and 진행 are created with (src-tauri/src/schema.rs). */
const PLANNED = 12, DOING = 13;
/**
 * The statuses as the goals page shows them: 진행 before 예정 while the list
 * starts with those two as delivered (예정, 진행, ...). Another order made in 선택값
 * is kept, and so is the order of the two once either has another name.
 * Only the page: the stored order also decides a new goal's status.
 */
export function shownStatuses<T extends Row>(rows: T[]): T[] {
  const [a, b, ...rest] = rows;
  const delivered = a?.id === PLANNED && a.label === "예정" && b?.id === DOING && b.label === "진행";
  return delivered ? [b, a, ...rest] : rows;
}
/** The manual order as the database sorts it. */
export const GOAL_ORDER: [string, "asc" | "desc"][] = [["sort", "asc"], ["start_date", "asc"], ["id", "desc"]];
