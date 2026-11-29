import { monthRange, parseYmd, today, ymd } from "../../lib/date";

/**
 * Plain date math for the ledger (no React), so the home widget can import it
 * without pulling in the ledger screens.
 *
 * Used by: features/ledger (Expenses, Dashboard, ledgerShared) and
 * features/home/widgets/ledger.
 */

/** Which day an expense counts on: bought, money leaves, or (list only) arrives. */
export type Basis = "purchase" | "paid" | "delivery";
/** `paid_day` = the withdrawal day, or the purchase day when none is set apart. */
export const basisCol = (b: Basis) => (b === "paid" ? "paid_day" : b === "delivery" ? "expected_delivery" : "purchased_at");

/** The day `n` months before today. */
export function monthsAgo(n: number) {
  const d = parseYmd(today());
  d.setMonth(d.getMonth() - n);
  return ymd(d);
}

/** Dashboard periods (all end on a day, so they also fit a widget). */
export type DashPeriod = "month" | "last" | "3m" | "year";
export const DASH_PERIODS: [DashPeriod, string][] = [["month", "이번 달"], ["last", "지난 달"], ["3m", "최근 3개월"], ["year", "올해"]];
/**
 * The inclusive [first, last] day ("YYYY-MM-DD") of a dashboard period.
 * "3m" is this month and the two before it, up to today.
 */
export function dashRange(p: DashPeriod): [string, string] {
  const now = new Date();
  if (p === "last") return [...monthRange(new Date(now.getFullYear(), now.getMonth() - 1, 1))] as [string, string];
  if (p === "3m") return [monthRange(new Date(now.getFullYear(), now.getMonth() - 2, 1))[0], today()];
  if (p === "year") return [`${now.getFullYear()}-01-01`, `${now.getFullYear()}-12-31`];
  return [...monthRange(now)] as [string, string];
}
