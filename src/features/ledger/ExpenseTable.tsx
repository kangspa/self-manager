import { memo } from "react";
import type { Row } from "../../lib/api";
import { mmdd as md, won } from "../../lib/date";
import { useMediaQuery } from "../../lib/hooks";
import { OptionChip } from "../../components/ui";
import { Icon } from "../../components/Icon";
import memoIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";
import type { Basis } from "./ledgerMath";
import { BASIS_LABEL, paidDay, useLedgerOptions } from "./ledgerShared";

/**
 * The expense table of the ledger's lists: day (on `basis`, the other day
 * under it when it differs), name, item, location, status and amount. A click
 * on a row calls `onEdit` with it (the ledger opens ExpenseEditor); from the
 * keyboard, the name is a button that does the same.
 * On a phone or in a small window (<= 900px) the 품목 and 결제 위치 columns fold into the name
 * cell, so the table fits the screen and 금액 stays in view; 상태 (progress,
 * not a category) and the delivery day fold under the amount instead.
 * `hideItem` drops the 품목 column, for a list that is all one item.
 * The columns have fixed widths (the name takes the rest; a long chip is cut),
 * so the headings stay in place from one month or filter to the next.
 * memo: thousands of rows are not drawn again for a letter typed in the search
 * box or the dialog opening; pass it the same `rows` and `onEdit` while they stay.
 * Used by: Expenses (지출 내역), Lists (리스트 templates) and ItemExpenses (대시보드 > 품목별).
 */
export const ExpenseTable = memo(function ExpenseTable({ rows, basis, onEdit, hideItem = false }: { rows: Row[]; basis: Basis; onEdit: (r: Row) => void; hideItem?: boolean }) {
  const o = useLedgerOptions();
  // Also a small window with the sidebar: six columns would push 금액 out of view (.exp-tbl in styles.css).
  const narrow = useMediaQuery("(max-width: 900px)");
  // The day shown first follows the basis; the other one shows under it when it differs.
  const dayOf = (r: Row) => (basis === "paid" ? paidDay(r) : basis === "delivery" ? r.expected_delivery ?? "" : r.purchased_at);
  const otherDay = (r: Row) => {
    if (basis === "delivery") return r.purchased_at ? `구매 ${md(r.purchased_at)}` : "";
    if (paidDay(r) === (r.purchased_at ?? "").slice(0, 10)) return ""; // withdrawn the day it was bought
    return basis === "paid" ? `구매 ${md(r.purchased_at)}` : `출금 ${md(r.paid_at)}`;
  };
  return (
    <div className="tbl-wrap">
      <table className="tbl exp-tbl">
        <colgroup>
          <col style={{ width: narrow ? 80 : "12%" }} />
          <col />
          {!narrow && !hideItem && <col style={{ width: "15%" }} />}
          {!narrow && <col style={{ width: "15%" }} />}
          {!narrow && <col style={{ width: "16%" }} />}
          <col style={{ width: narrow ? 108 : "16%" }} />
        </colgroup>
        <thead>
          <tr>
            <th>{BASIS_LABEL[basis]}</th>
            <th>지출명</th>
            {!narrow && !hideItem && <th>품목</th>}
            {!narrow && <th>결제 위치</th>}
            {!narrow && <th>상태</th>}
            <th className="num">금액</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.id} className="click" onClick={() => onEdit(r)}>
              <td className="meta">
                {md(dayOf(r)) || <span className="faint">-</span>}
                {otherDay(r) && <div className="faint small">{otherDay(r)}</div>}
              </td>
              <td>
                {/* Its click bubbles to the row's; a Tab stop and Enter for the keyboard. */}
                <button type="button" className="row-btn">
                  {r.name || <span className="faint">(이름 없음)</span>}
                  {r.memo && <span className="faint small" title="메모 있음"> · <Icon svg={memoIcon} label="메모 있음" /></span>}
                  {r.source === "notification" && <span className="badge">알림</span>}
                </button>
                {narrow && !!((!hideItem && r.item_id) || r.location_id) && (
                  <div className="row small" style={{ gap: 4, marginTop: 4 }}>
                    {!hideItem && <OptionChip options={o.item} id={r.item_id} />}
                    <OptionChip options={o.loc} id={r.location_id} />
                  </div>
                )}
              </td>
              {!narrow && !hideItem && <td><OptionChip options={o.item} id={r.item_id} /></td>}
              {!narrow && <td><OptionChip options={o.loc} id={r.location_id} /></td>}
              {!narrow && (
                <td>
                  <OptionChip options={o.status} id={r.status_id} />
                  {r.expected_delivery && basis !== "delivery" && <span className="faint small"> {md(r.expected_delivery)} 도착</span>}
                </td>
              )}
              <td className="num">
                <b>{won(r.amount)}</b>
                {narrow && !!(r.status_id || r.expected_delivery) && (
                  <div style={{ marginTop: 4 }}>
                    <OptionChip options={o.status} id={r.status_id} />
                    {r.expected_delivery && basis !== "delivery" && <div className="faint small">{md(r.expected_delivery)} 도착</div>}
                  </div>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
});
