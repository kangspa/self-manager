import { Filter, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";

// Shared query pieces and small data hooks for the work views (ByProject,
// ByDate, SearchResults). Items (phases, schedules, logs) live in the
// `work_logs` table, AI notes in `meetings`.

/** A filter that matches nothing (id = -1): used when a query has no subject yet, since hooks must always run. */
export const NONE = [{ col: "id", op: "=" as const, value: -1 }];
/** Display order: by date, then manual sort, then id. */
export const ORDER: [string, "asc" | "desc"][] = [["date", "asc"], ["sort", "asc"], ["id", "asc"]];
/** Merge row lists, dropping duplicates by id (a later copy of the same id wins, at the first one's position). */
export const uniq = (...lists: Row[][]) => [...new Map(lists.flat().map((r) => [r.id, r])).values()];
// The database returns at most LIMIT rows per query; one row fewer is shown,
// so "more exist" is known for sure whenever something is left out.
export const LIMIT = 5000;
export const SHOW = LIMIT - 1;
// The same order in SQL and on screen (date, then manual sort, then id), so
// the rows cut by the database are exactly the ones the screen would drop.
export const NEWEST: [string, "asc" | "desc"][] = [["date", "desc"], ["sort", "desc"], ["id", "desc"]];
/** Sort comparator matching ORDER (missing date/sort count as "" / 0). */
export const byDateAsc = (a: Row, b: Row) => (a.date ?? "").localeCompare(b.date ?? "") || (a.sort ?? 0) - (b.sort ?? 0) || a.id - b.id;
/** The newest SHOW rows (in display order) and whether any were left out. */
export function newest(rows: Row[]) {
  const sorted = [...rows].sort((a, b) => byDateAsc(b, a));
  return { rows: sorted.slice(0, SHOW).sort(byDateAsc), capped: sorted.length > SHOW };
}
/** The "only the newest N are shown" notice; renders nothing unless `on`. */
export const Capped = ({ on }: { on: boolean }) => (on ? <div className="notice" style={{ marginBottom: 10 }}>항목이 많아 최근 {SHOW.toLocaleString()}개만 보여 줍니다. 검색이나 기간으로 좁혀 보세요.</div> : null);

/**
 * AI notes inside the given items, plus `extra` ones (loaded by the DB, not filtered in memory).
 * The query re-runs whenever the item list changes; with no items it matches nothing (NONE).
 */
export function useNotes(items: Row[], extra: Row[]) {
  const ids = items.map((i) => i.id);
  const linked = useMeetings(ids.length ? [{ col: "work_log_id", op: "in", value: ids }] : NONE);
  return uniq(linked.rows, extra);
}

/** Every phase (for the "단계" selects); phases are few compared with items. */
export function usePhases() {
  return useRows("work_logs", { filters: [{ col: "kind", op: "=", value: "phase" }], order: ORDER, limit: 5000 }).rows;
}

/** AI notes (meetings) matching `filters`, oldest first (date, then id). Used by: useNotes, ByDate, ByProject. */
export function useMeetings(filters: Filter[]) {
  return useRows("meetings", { filters, order: [["date", "asc"], ["id", "asc"]], limit: 5000 });
}
