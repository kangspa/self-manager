import { useRef } from "react";
import { Filter, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";

// Shared query pieces and small data hooks for the work views (ByProject,
// ByDate, SearchResults). Items (phases, schedules, logs) live in the
// `work_logs` table, AI notes in `meetings`.

/** A filter that matches nothing (id = -1): used when a query has no subject yet, since hooks must always run. */
export const NONE = [{ col: "id", op: "=" as const, value: -1 }];
/** Display order: by date, then manual sort, then id. */
export const ORDER: [string, "asc" | "desc"][] = [["date", "asc"], ["sort", "asc"], ["id", "asc"]];
// A transcript is up to a few hundred KB per note and no list draws it: only an
// unfolded note reads it (AiNote).
export const NOTE_OMIT = ["transcript_json"];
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
 * `fresh` is false until the notes of the current item list have arrived.
 * Notes keep the order they were first shown in while `key` (the view) stays, like the
 * cards in useKept: a note given another date must not change places while it is open.
 */
export function useNotes(key: string, items: Row[], extra: Row[]) {
  const ids = items.map((i) => i.id);
  const linked = useMeetings(ids.length ? [{ col: "work_log_id", op: "in", value: ids }] : NONE);
  const first = useRef<{ key: string; map: Map<number, Row> }>({ key, map: new Map() });
  if (first.current.key !== key) first.current = { key, map: new Map() };
  const { map } = first.current;
  for (const r of linked.rows) if (!map.has(r.id)) map.set(r.id, r);
  const sorted = [...linked.rows].sort((a, b) => byDateAsc(map.get(a.id) ?? a, map.get(b.id) ?? b));
  return { rows: uniq(sorted, extra), fresh: linked.fresh };
}

/**
 * Keeps every card where it was first shown while the user stays on one view.
 * Changing a card's date, kind, phase or text can make it sort, group or match
 * differently: without this it would jump, or leave the list, under the pointer
 * while it is still being edited. The new place is taken on the next visit.
 *
 * `key` names the view (a day, a project, a search text): another key starts
 * over. `rows` are the query's rows, valid only while `fresh`. Returns `rows`
 * (always the newest content, plus rows the query no longer matches, sorted by
 * `cmp` as they were at first; deleted ones go) and `place`, a row as it was at
 * first, for the caller's own grouping.
 */
export function useKept(table: "work_logs" | "meetings", key: string, rows: Row[], fresh: boolean, cmp: (a: Row, b: Row) => number) {
  type Seen = Map<number, { first: Row; now: Row }>;
  const seen = useRef<{ key: string; map: Seen }>({ key, map: new Map() });
  // A new Map, not a cleared one: a view still drawing the old key keeps its `place`.
  if (fresh && seen.current.key !== key) seen.current = { key, map: new Map() };
  const { map } = seen.current;
  const matched = new Set<number>();
  if (fresh)
    for (const r of rows) {
      matched.add(r.id);
      const s = map.get(r.id);
      if (s) s.now = r;
      else map.set(r.id, { first: r, now: r });
    }
  // Rows the query dropped are read by id: gone from there too = deleted. Until
  // that answer comes (or when it fails) they stay as last seen, so an open card is never unmounted.
  const lost = fresh ? [...map.keys()].filter((id) => !matched.has(id)) : [];
  const back = useRows(table, { filters: lost.length ? [{ col: "id", op: "in", value: lost }] : NONE, limit: LIMIT, omit: table === "meetings" ? NOTE_OMIT : undefined });
  const found = new Map(back.rows.map((r) => [r.id, r]));
  const out: Row[] = [];
  for (const [id, s] of map) {
    if (fresh && !matched.has(id) && back.fresh && !back.failed && lost.length <= LIMIT) {
      const r = found.get(id);
      if (!r) continue;
      s.now = r;
    }
    out.push(s.now);
  }
  const place = (r: Row) => map.get(r.id)?.first ?? r;
  return { rows: out.sort((a, b) => cmp(place(a), place(b))), place };
}

/**
 * Draws a view only when all of it is there. Its parts come from several
 * queries that finish one by one; drawn as they arrive, the page would jump for
 * each. `ready` = every part belongs to `key`. Until then the previous key's
 * view is returned with `stale: true` (make it `inert`: it is not the one the
 * header names), or null before the first one. Once a key was ready, its later
 * reloads (after an edit) are drawn as they come.
 */
export function useSettled<T>(key: string, view: T, ready: boolean): { view: T | null; stale: boolean } {
  const last = useRef<{ key: string; view: T } | null>(null);
  if (ready || last.current?.key === key) last.current = { key, view };
  return { view: last.current?.view ?? null, stale: !!last.current && last.current.key !== key };
}

/** Every phase (for the "단계" selects); phases are few compared with items. */
export function usePhases() {
  return useRows("work_logs", { filters: [{ col: "kind", op: "=", value: "phase" }], order: ORDER, limit: 5000 }).rows;
}

/** AI notes (meetings) matching `filters`, oldest first (date, then id), without their transcripts. Used by: useNotes, ByDate, ByProject. */
export function useMeetings(filters: Filter[]) {
  return useRows("meetings", { filters, order: [["date", "asc"], ["id", "asc"]], limit: 5000, omit: NOTE_OMIT });
}
