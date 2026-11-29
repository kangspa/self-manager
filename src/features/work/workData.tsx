import { Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";

export const NONE = [{ col: "id", op: "=" as const, value: -1 }];
export const ORDER: [string, "asc" | "desc"][] = [["date", "asc"], ["sort", "asc"], ["id", "asc"]];
export const uniq = (...lists: Row[][]) => [...new Map(lists.flat().map((r) => [r.id, r])).values()];
// The database returns at most LIMIT rows per query; one row fewer is shown,
// so "more exist" is known for sure whenever something is left out.
export const LIMIT = 5000;
export const SHOW = LIMIT - 1;
// The same order in SQL and on screen (date, then manual sort, then id), so
// the rows cut by the database are exactly the ones the screen would drop.
export const NEWEST: [string, "asc" | "desc"][] = [["date", "desc"], ["sort", "desc"], ["id", "desc"]];
export const byDateAsc = (a: Row, b: Row) => (a.date ?? "").localeCompare(b.date ?? "") || (a.sort ?? 0) - (b.sort ?? 0) || a.id - b.id;
/** The newest SHOW rows (in display order) and whether any were left out. */
export function newest(rows: Row[]) {
  const sorted = [...rows].sort((a, b) => byDateAsc(b, a));
  return { rows: sorted.slice(0, SHOW).sort(byDateAsc), capped: sorted.length > SHOW };
}
export const Capped = ({ on }: { on: boolean }) => (on ? <div className="notice" style={{ marginBottom: 10 }}>항목이 많아 최근 {SHOW.toLocaleString()}개만 보여 줍니다. 검색이나 기간으로 좁혀 보세요.</div> : null);

/** AI notes inside the given items, plus `extra` ones (loaded by the DB, not filtered in memory). */
export function useNotes(items: Row[], extra: Row[]) {
  const ids = items.map((i) => i.id);
  const linked = useRows("meetings", { filters: ids.length ? [{ col: "work_log_id", op: "in", value: ids }] : NONE, order: [["date", "asc"], ["id", "asc"]], limit: 5000 });
  return uniq(linked.rows, extra);
}

/** Every phase (for the "단계" selects); phases are few compared with items. */
export function usePhases() {
  return useRows("work_logs", { filters: [{ col: "kind", op: "=", value: "phase" }], order: ORDER, limit: 5000 }).rows;
}
