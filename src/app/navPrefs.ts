import { useSettingRow } from "../lib/hooks";
import { parseJson } from "../lib/json";
import { userWrite } from "../lib/failedWrites";
import { usePrefJson } from "../lib/uiPrefs";

/*
 * The user's sidebar arrangement: which menus are hidden and in what order.
 * Two different storages, both shared by the profile's devices:
 *   hidden menus -> app_settings row "hidden_nav" (a JSON list of paths)
 *   order        -> screen preference "nav.order" (lib/uiPrefs)
 * Used by: app/Sidebar and app/TabBar (show it), features/settings/GeneralSection (edits it).
 */

const KEY = "hidden_nav";

/**
 * Sidebar menus the user hid (paths), saved in app_settings so every device of the profile agrees.
 * `hide(path, on)` changes that one menu in the list as stored (deduplicated and sorted, so equal
 * sets compare equal): two quick clicks both count, and one that failed stays known (lib/failedWrites).
 */
export function useHiddenNav() {
  const { value, save: write } = useSettingRow(KEY);
  // A broken value shows every menu.
  const list = (text: string | null) => {
    const v = parseJson<unknown>(text, []);
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  };
  const hide = (path: string, on: boolean) =>
    userWrite("nav:" + path, () => write((stored) => JSON.stringify([...new Set([...list(stored).filter((p) => p !== path), ...(on ? [path] : [])])].sort())));
  return { hidden: list(value), hide };
}

/**
 * The sidebar order the user arranged (paths), shared by every device of the
 * profile. A menu missing from it (added by a later version) keeps its
 * default place.
 */
export function useNavOrder() {
  return usePrefJson<string[]>("nav.order", (v) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []));
}

/**
 * `nav` (entries whose first item is the path) sorted by the saved `order`.
 * Paths in `order` that no longer exist are ignored; entries missing from it
 * are slotted in near their default position (index i, or the end).
 */
export function orderNav<T extends [string, ...unknown[]]>(nav: T[], order: string[]): T[] {
  const known = new Set(nav.map((n) => n[0]));
  const out = [...new Set(order)].filter((p) => known.has(p)).map((p) => nav.find((n) => n[0] === p)!);
  nav.forEach((n, i) => {
    if (!out.includes(n)) out.splice(Math.min(i, out.length), 0, n);
  });
  return out;
}

/** How many menus stand in the phone's bottom bar beside "전체". */
const BAR_COUNT = 4;

/** The menus of the phone's bottom bar: the first shown ones of the user's order. Used by: app/TabBar, features/settings/GeneralSection (marks them). */
export function barNav<T extends [string, ...unknown[]]>(nav: T[], order: string[], hidden: string[]): T[] {
  return orderNav(nav, order).filter(([to]) => !hidden.includes(to)).slice(0, BAR_COUNT);
}
