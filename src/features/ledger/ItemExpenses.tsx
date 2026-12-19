import { useEffect, useRef, useState } from "react";
import type { Filter, Row } from "../../lib/api";
import { useRows, useStats } from "../../lib/hooks";
import { addDays, won } from "../../lib/date";
import { Empty, Modal, Seg } from "../../components/ui";
import { basisCol, type Basis } from "./ledgerMath";
import { BASIS_LABEL, paidDay } from "./ledgerShared";
import { ExpenseTable } from "./ExpenseTable";
import { LIST_CAP } from "./Expenses";

/** One bar of the dashboard's 품목별 card: `id` null = expenses with no item. */
export type PickedItem = { id: number | null; label: string | null; color: string | null };

type SortKey = "amount" | "date";
type Dir = "desc" | "asc";

/**
 * 가계부 > 대시보드 > 품목별: the expenses of one item in the dashboard's
 * period, on the same day basis, so the rows add up to the bar that was
 * clicked. Sorted here (by amount or by day, either direction) rather than in
 * SQL, so switching the order needs no new query. A row click opens the
 * expense (Ledger.tsx's ExpenseEditor, drawn over this dialog).
 */
export function ItemExpenses({ item, from, to, basis, onClose, onEdit }: {
  item: PickedItem;
  from: string;
  to: string;
  basis: Basis;
  onClose: () => void;
  onEdit: (r: Row) => void;
}) {
  const [key, setKey] = useState<SortKey>("amount");
  const [dir, setDir] = useState<Dir>("desc");
  const col = basisCol(basis);
  const filters: Filter[] = [
    item.id === null ? { col: "item_id", op: "null" } : { col: "item_id", op: "=", value: item.id },
    { col, op: ">=", value: from },
    // The same end bound as the dashboard's query (queries.rs expense_dashboard:
    // before the next day), so these rows are exactly the ones in the clicked bar.
    { col, op: "<", value: addDays(to, 1) },
  ];
  const { rows, loading } = useRows("expenses", { filters, order: [[col, "desc"], ["id", "desc"]], limit: LIST_CAP });
  // Count and total over every matching row in Rust, not only the listed ones (the list stops at LIST_CAP).
  const st = useStats("expenses", { filters }, "amount", col);
  const dayOf = (r: Row) => (basis === "paid" ? paidDay(r) : String(r.purchased_at ?? "").slice(0, 10));
  const sign = dir === "asc" ? 1 : -1;
  // Ties fall back to the newest first, so equal amounts keep a stable order.
  const sorted = [...rows].sort((a, b) => {
    const d = dayOf(a).localeCompare(dayOf(b));
    const primary = key === "amount" ? (Number(a.amount) || 0) - (Number(b.amount) || 0) : d;
    return primary !== 0 ? primary * sign : -d || b.id - a.id;
  });
  const name = item.label ?? (item.id === null ? "미지정" : "삭제된 항목");
  // A row edited away (deleted, or moved to another item or day) takes its
  // button with it after the editor gave focus back to it; pull focus back
  // into this dialog so Tab does not wander to the page behind it.
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (document.activeElement === document.body) box.current?.closest<HTMLElement>("[role=dialog]")?.focus({ preventScroll: true });
  }, [rows]);

  return (
    <Modal
      open
      wide
      onClose={onClose}
      title={
        <span className="row nowrap" style={{ gap: 8 }}>
          <span className="dot" aria-hidden="true" style={{ background: item.color || "#9b9b9b" }} />
          <span className="ellipsis">{name} 지출 내역</span>
        </span>
      }
    >
      <div ref={box} className="row" style={{ marginBottom: 12 }}>
        <Seg title="정렬 기준" value={key} items={[["amount", "금액순"], ["date", "날짜순"]]} onChange={setKey} />
        <Seg
          title="정렬 방향"
          value={dir}
          items={key === "amount" ? [["desc", "큰 금액부터"], ["asc", "작은 금액부터"]] : [["desc", "최신부터"], ["asc", "오래된 것부터"]]}
          onChange={setDir}
        />
      </div>
      {/* Small range text, full-size count and sum: the same as 지출 내역 and 리스트. */}
      <div className="row muted" style={{ marginBottom: 10 }}>
        <span className="small">{from} ~ {to} · {BASIS_LABEL[basis]} 기준</span>
        <span className="spacer" />
        {/* While it loads (or after an edit) it says so instead of showing an old figure. */}
        {!st ? (
          <span>합계 계산 중…</span>
        ) : st.ok ? (
          <span>
            {st.count.toLocaleString("ko-KR")}건 · <b style={{ color: "var(--text)" }}>{won(st.sum)}</b>
          </span>
        ) : (
          <span style={{ color: "var(--danger)" }}>건수·합계를 계산하지 못했습니다</span>
        )}
      </div>
      {st?.ok && st.count > rows.length && rows.length > 0 && (
        <div className="notice" style={{ marginBottom: 10 }}>
          목록은 최근 {rows.length.toLocaleString("ko-KR")}건만 보입니다. 건수와 합계는 전체 {st.count.toLocaleString("ko-KR")}건 기준입니다. 기간을 좁히면 모두 볼 수 있습니다.
        </div>
      )}
      {loading && rows.length === 0 ? (
        <Empty>불러오는 중…</Empty>
      ) : rows.length === 0 ? (
        <Empty>이 기간에 {name} 지출이 없습니다</Empty>
      ) : (
        <ExpenseTable rows={sorted} basis={basis} onEdit={onEdit} hideItem />
      )}
    </Modal>
  );
}
