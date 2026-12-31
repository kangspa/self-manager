import type { ReactNode } from "react";
import type { Row } from "../../lib/api";
import { useOptionSet, useRows, useStats } from "../../lib/hooks";
import { won } from "../../lib/date";
import { Basis } from "./ledgerMath";
import { usePref } from "../../lib/uiPrefs";
import { Seg } from "../../components/ui";

/**
 * Small pieces the ledger screens share: the withdrawal-day rule, the three
 * option lists an expense uses, the day-basis preference with its toggle, and
 * the count/total and "list is cut" lines over an expense list.
 * (Pure date math lives in ledgerMath.ts so the home widget can use it.)
 */

/** An empty withdrawal day means the purchase day. Used by Expenses (list) and ExpenseEditor. */
export const paidDay = (r: Partial<Row>) => (r.paid_at || r.purchased_at || "").slice(0, 10);

/**
 * The user-editable option lists for an expense: payment location, item and
 * status (OptionItem rows: id, label, color; 설정 › 선택값). Used by Expenses, ExpenseEditor,
 * Subscriptions and Inbox. `ready`: all three have loaded (before that a
 * remembered filter would be read as "deleted" and rows would have no chips).
 */
export function useLedgerOptions() {
  const loc = useOptionSet("expense.location");
  const item = useOptionSet("expense.item");
  const status = useOptionSet("expense.status");
  return { loc: loc.rows, item: item.rows, status: status.rows, ready: loc.ready && item.ready && status.ready };
}

/**
 * How many payment notifications wait in 알림함 (counted up to 100). Used by: Ledger (its tab),
 * app/Sidebar and app/TabBar (the 가계부 menu).
 */
export const usePendingCount = () => useRows("notif_inbox", { filters: [{ col: "status", op: "=", value: "pending" }], limit: 100 }).rows.length;

/** The most rows one expense list shows (the backend's cap); totals still count all. Used by: Expenses, Lists, ItemExpenses. */
export const LIST_CAP = 5000;

type Stats = ReturnType<typeof useStats>;

/**
 * "N건 · 합계" of an expense list, from useStats. While the next figure is
 * computed the previous one stays, dimmed. On a phone it has a line of its own
 * (styles.css .ledger-total), so a longer total never adds one.
 * Used by: Expenses, Lists, ItemExpenses.
 */
export function LedgerTotal({ st }: { st: Stats }) {
  return (
    <span className={`ledger-total muted ${st?.stale ? "stale" : ""}`} aria-busy={!st || st.stale}>
      {!st ? "합계 계산 중…" : st.ok ? (
        <>
          {st.count.toLocaleString("ko-KR")}건 · <b style={{ color: "var(--text)" }}>{won(st.sum)}</b>
        </>
      ) : (
        <span style={{ color: "var(--danger)" }}>계산하지 못했습니다 (다시 열어 보세요)</span>
      )}
    </span>
  );
}

/**
 * Over a list that stops at LIST_CAP rows: it is cut, but the totals are not.
 * It goes by the rows drawn, so it cannot come and go while the count of
 * another query loads (only a count that is current can say all rows are here).
 * `which` = the rows shown ("앞의"), `children` = what to do about it.
 * Used by: Expenses, Lists, ItemExpenses.
 */
export function CapNotice({ rows, st, which, children }: { rows: Row[]; st: Stats; which: string; children?: ReactNode }) {
  if (rows.length < LIST_CAP || (st?.ok && !st.stale && st.count <= rows.length)) return null;
  return (
    <div className="notice" style={{ marginBottom: 10 }}>
      목록은 {which} {rows.length.toLocaleString("ko-KR")}건만 보입니다. 위의 건수와 합계는 전체 기준입니다.{children}
    </div>
  );
}

export const BASIS_LABEL: Record<Basis, string> = { purchase: "구매일", paid: "출금일", delivery: "배송일" };

/**
 * Shared by the list, the dashboard and the profile's devices. The dashboard
 * counts money, so it has no delivery basis and reads that as the purchase day.
 * Returns [basis, setBasis] like useState; the value is the synced pref
 * "ledger.basis", so the choice follows to the profile's other devices.
 * Used by: Expenses (`useBasis(true)`), Dashboard (`useBasis()`).
 */
export function useBasis(withDelivery = false) {
  const [v, setV] = usePref("ledger.basis");
  const b: Basis = v === "paid" || (withDelivery && v === "delivery") ? v : "purchase";
  return [b, (x: Basis) => setV(x)] as const;
}

/** The "구매일 / 출금일 (/ 배송일) 기준" segmented buttons. Used by Expenses, Dashboard and Lists. */
export function BasisToggle({ value, onChange, withDelivery = false }: { value: Basis; onChange: (b: Basis) => void; withDelivery?: boolean }) {
  const all: Basis[] = withDelivery ? ["purchase", "paid", "delivery"] : ["purchase", "paid"];
  return (
    <Seg fill title="어느 날짜로 고르고 셀지" value={value} items={all.map((b) => [b, `${BASIS_LABEL[b]} 기준`] as const)} onChange={onChange} />
  );
}

/**
 * Like Field, but not a <label>: for a field whose control or hint holds
 * buttons (a label would press the first one when its text is clicked, and a
 * button inside a label is invalid). Give the input its own aria-label.
 * Used by: Lists (TemplateEditor), ExpenseEditor (출금 날짜), Subscriptions (결제일), Inbox (예시 문구).
 */
export function Block({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}
