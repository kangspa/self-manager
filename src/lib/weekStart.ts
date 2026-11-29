import { useSyncExternalStore } from "react";
import { db } from "./api";
import { useRows } from "./hooks";
import { getWeekStart, subscribeWeekStart, WeekStart } from "./date";

/*
 * First day of the week (0 = Sunday, 1 = Monday) as React hooks.
 * The value itself lives in lib/date (used by its week math); this file adds
 * the two hooks that need React and the DB, kept apart so lib/date stays plain.
 * Flow: Settings saves `week_start` in app_settings -> app/App reads it with
 * useWeekStartSetting and passes it to lib/date -> every useWeekStart re-renders.
 */

/** The week start in effect; a component that calls this re-renders when it changes
 * (in place, so whatever is being typed on the page stays).
 * Used by: components/Period, features/daily/Daily, features/home/widgets/daily. */
export const useWeekStart = () => useSyncExternalStore(subscribeWeekStart, getWeekStart);

const KEY = "week_start";

/**
 * The first day of the week saved in app_settings (synced across devices). null until loaded or never set.
 * `save(v)` updates the existing row or creates it.
 * Used by: app/App (applies it), features/settings/GeneralSection (the picker).
 */
export function useWeekStartSetting() {
  const { rows, loading } = useRows("app_settings", { filters: [{ col: "key", op: "=", value: KEY }] });
  const row = rows[0];
  const saved: WeekStart | null = loading || !row ? null : row.value === "1" ? 1 : 0;
  const save = (v: WeekStart) => db.upsert("app_settings", row ? { id: row.id, value: String(v) } : { key: KEY, value: String(v) });
  return { saved, save, loading };
}
