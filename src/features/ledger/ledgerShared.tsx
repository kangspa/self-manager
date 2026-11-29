import type { Row } from "../../lib/api";
import { useOptions } from "../../lib/hooks";
import { Basis } from "./ledgerMath";
import { usePref } from "../../lib/uiPrefs";
import { Seg } from "../../components/ui";

/** An empty withdrawal day means the purchase day. Used by Expenses (list) and ExpenseEditor. */
export const paidDay = (r: Partial<Row>) => (r.paid_at || r.purchased_at || "").slice(0, 10);

export function useLedgerOptions() {
  return { loc: useOptions("expense.location"), item: useOptions("expense.item"), status: useOptions("expense.status") };
}

export const BASIS_LABEL: Record<Basis, string> = { purchase: "구매일", paid: "출금일", delivery: "배송일" };

/**
 * Shared by the list, the dashboard and the profile's devices. The dashboard
 * counts money, so it has no delivery basis and reads that as the purchase day.
 */
export function useBasis(withDelivery = false) {
  const [v, setV] = usePref("ledger.basis");
  const b: Basis = v === "paid" || (withDelivery && v === "delivery") ? v : "purchase";
  return [b, (x: Basis) => setV(x)] as const;
}

export function BasisToggle({ value, onChange, withDelivery = false }: { value: Basis; onChange: (b: Basis) => void; withDelivery?: boolean }) {
  const all: Basis[] = withDelivery ? ["purchase", "paid", "delivery"] : ["purchase", "paid"];
  return (
    <Seg title="어느 날짜로 고르고 셀지" value={value} items={all.map((b) => [b, `${BASIS_LABEL[b]} 기준`] as const)} onChange={onChange} />
  );
}
