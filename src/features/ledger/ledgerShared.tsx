import type { ReactNode } from "react";
import type { Row } from "../../lib/api";
import { useOptions } from "../../lib/hooks";
import { Basis } from "./ledgerMath";
import { usePref } from "../../lib/uiPrefs";
import { Seg } from "../../components/ui";

/**
 * Small pieces the ledger screens share: the withdrawal-day rule, the three
 * option lists an expense uses, and the day-basis preference with its toggle.
 * (Pure date math lives in ledgerMath.ts so the home widget can use it.)
 */

/** An empty withdrawal day means the purchase day. Used by Expenses (list) and ExpenseEditor. */
export const paidDay = (r: Partial<Row>) => (r.paid_at || r.purchased_at || "").slice(0, 10);

/**
 * The user-editable option lists for an expense: payment location, item and
 * status (OptionItem rows: id, label, color; 설정 › 선택값). Used by Expenses, ExpenseEditor,
 * Subscriptions and Inbox.
 */
export function useLedgerOptions() {
  return { loc: useOptions("expense.location"), item: useOptions("expense.item"), status: useOptions("expense.status") };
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

/** The "구매일 / 출금일 (/ 배송일) 기준" segmented buttons. Used by Expenses and Dashboard. */
export function BasisToggle({ value, onChange, withDelivery = false }: { value: Basis; onChange: (b: Basis) => void; withDelivery?: boolean }) {
  const all: Basis[] = withDelivery ? ["purchase", "paid", "delivery"] : ["purchase", "paid"];
  return (
    <Seg title="어느 날짜로 고르고 셀지" value={value} items={all.map((b) => [b, `${BASIS_LABEL[b]} 기준`] as const)} onChange={onChange} />
  );
}

/**
 * Like Field, but not a <label>: for a field whose control or hint holds
 * buttons (a label would press the first one when its text is clicked, and a
 * button inside a label is invalid). Give the input its own aria-label.
 * Used by: Lists (TemplateEditor), ExpenseEditor (출금 날짜).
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
