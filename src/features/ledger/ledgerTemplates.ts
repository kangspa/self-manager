import type { Filter } from "../../lib/api";
import { getPref, usePrefJson } from "../../lib/uiPrefs";
import { liveIds } from "../../lib/filters";
import { Basis, basisCol, monthsAgo } from "./ledgerMath";

/**
 * 가계부 > "리스트" templates: saved views of the expense list (a name, how far
 * back to look, the day basis, the sort and the three option filters).
 *
 * Storage: one synced UI preference, "ledger.templates" (lib/uiPrefs), holding
 * the JSON array. It is shared by every device of the profile through the
 * app_settings row "ui:ledger.templates", like the 지출 내역 tab's own filters
 * ("ledger.range", "ledger.filter.*"), so no table or schema change is needed.
 * The whole list is one value: when two devices change templates at the same
 * time the later write wins (templates are few and rarely edited).
 *
 * Never set yet (null) reads as one default template "최근 1개월"; an empty
 * array means the user deleted them all.
 *
 * No React apart from useTemplates, so the home widget can import it.
 * Used by: features/ledger (Ledger, Lists) and features/home/widgets/ledger.
 */

export const TEMPLATES_KEY = "ledger.templates";

/** How many months back from today a template looks; 0 = no limit. There is never an upper bound. */
export type Past = 0 | 1 | 3 | 6 | 12;
export const PASTS: readonly (readonly [Past, string])[] = [[1, "최근 1개월"], [3, "최근 3개월"], [6, "최근 6개월"], [12, "최근 1년"], [0, "미지정"]];
export type Order = "desc" | "asc";
export const ORDERS: readonly (readonly [Order, string])[] = [["desc", "최신순"], ["asc", "오래된순"]];

export type ListTemplate = {
  /** Stable id (also the address /ledger/lists/<id> and a home widget's `template`). */
  id: string;
  name: string;
  past: Past;
  basis: Basis;
  order: Order;
  /** Option ids to keep (empty = all): 결제 위치, 품목, 상태. */
  loc: number[];
  item: number[];
  status: number[];
};

export const DEFAULT_TEMPLATE: ListTemplate = { id: "default", name: "최근 1개월", past: 1, basis: "purchase", order: "desc", loc: [], item: [], status: [] };

const idList = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : []);

/** One stored template, checked field by field (it may come from another app version); null when unusable. */
function readTemplate(v: unknown): ListTemplate | null {
  const t = v as Partial<Record<keyof ListTemplate, unknown>> | null;
  if (!t || typeof t !== "object" || typeof t.id !== "string" || !t.id) return null;
  const past = PASTS.some(([k]) => k === t.past) ? (t.past as Past) : 1;
  const basis: Basis = t.basis === "paid" || t.basis === "delivery" ? t.basis : "purchase";
  return {
    id: t.id,
    name: typeof t.name === "string" && t.name.trim() ? t.name : "이름 없는 템플릿",
    past,
    basis,
    order: t.order === "asc" ? "asc" : "desc",
    loc: idList(t.loc),
    item: idList(t.item),
    status: idList(t.status),
  };
}

/** The stored list, validated; never set = the default template; duplicate ids keep the first. */
export function readTemplates(v: unknown): ListTemplate[] {
  if (!Array.isArray(v)) return [DEFAULT_TEMPLATE];
  const out: ListTemplate[] = [];
  for (const x of v) {
    const t = readTemplate(x);
    if (t && !out.some((o) => o.id === t.id)) out.push(t);
  }
  return out;
}

/** The templates as React state (synced); returns [templates, save]. */
export const useTemplates = () => usePrefJson(TEMPLATES_KEY, readTemplates);

/** The templates read once, outside React (the home widget's tap target). */
export function getTemplates(): ListTemplate[] {
  try {
    const v = getPref(TEMPLATES_KEY);
    return readTemplates(v ? JSON.parse(v) : null);
  } catch {
    return readTemplates(null);
  }
}

/** A fresh template id (unique enough across devices). */
export const newTemplateId = () => `t${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

/** The page of template `id` in the ledger (no id = the list menu itself). */
export const listPath = (id?: string) => (id ? `/ledger/lists/${encodeURIComponent(id)}` : "/ledger/lists");

/** Short description: "최근 1개월 · 구매일 기준 · 최신순". */
export function templateSummary(t: ListTemplate) {
  const basis = t.basis === "paid" ? "출금일" : t.basis === "delivery" ? "배송일" : "구매일";
  return `${PASTS.find(([k]) => k === t.past)?.[1] ?? ""} · ${basis} 기준 · ${t.order === "asc" ? "오래된순" : "최신순"}`;
}

/**
 * The list query for template `t`: rows from `past` months before today on
 * the basis day (later and future-dated rows always included), the option
 * filters that still exist (`opts`), sorted by the basis day.
 */
export function templateQuery(t: ListTemplate, opts: { loc: { id: number }[]; item: { id: number }[]; status: { id: number }[] }) {
  const col = basisCol(t.basis);
  const filters: Filter[] = [];
  if (t.past) filters.push({ col, op: ">=", value: monthsAgo(t.past) });
  // By delivery day, rows without a delivery day have no place in the list.
  else if (t.basis === "delivery") filters.push({ col, op: "notnull" });
  const l = liveIds(t.loc, opts.loc);
  const i = liveIds(t.item, opts.item);
  const s = liveIds(t.status, opts.status);
  if (l.length) filters.push({ col: "location_id", op: "in", value: l });
  if (i.length) filters.push({ col: "item_id", op: "in", value: i });
  if (s.length) filters.push({ col: "status_id", op: "in", value: s });
  const order: [string, Order][] = [[col, t.order], ["id", t.order]];
  return { col, filters, order };
}
