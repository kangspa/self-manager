import { useState } from "react";
import { isDay, useLinkQuery } from "../../lib/links";
import { readStore, writeStore } from "../../lib/storage";
import { liveIds } from "../../lib/filters";
import { db, Filter, Row } from "../../lib/api";
import { useRows, useStats } from "../../lib/hooks";
import { basisCol, monthsAgo } from "./ledgerMath";
import { useIdList, usePref, usePrefJson } from "../../lib/uiPrefs";
import { mmdd, monthRange, today, won, ym } from "../../lib/date";
import { MultiFilter } from "../../components/MultiFilter";
import { toast, Empty, OptionChip, SearchBox, Seg, useDebounced } from "../../components/ui";
import { BASIS_LABEL, BasisToggle, paidDay, useBasis, useLedgerOptions } from "./ledgerShared";
import { ExpenseEditor } from "./ExpenseEditor";


type Order = "desc" | "asc";
function useOrder() {
  const [v, setV] = usePref("ledger.order");
  return [(v === "asc" ? "asc" : "desc") as Order, (x: Order) => setV(x)] as const;
}

/**
 * What the list shows: one month (‹ ›), the last N months up to today, or a
 * start/end of your own where an empty end is open (all earlier / all later).
 * The choice is a shared preference; the month browsed stays for the session.
 */
type Range = { mode: "month" } | { mode: "last"; months: number } | { mode: "custom"; from: string | null; to: string | null };
const LAST = [1, 3, 6, 12] as const;
const day = (v: unknown) => (typeof v === "string" && isDay(v) ? v : null);
function readRange(v: unknown): Range {
  const r = v as Partial<{ mode: string; months: number; from: unknown; to: unknown }> | null;
  if (r?.mode === "last" && LAST.includes(r.months as (typeof LAST)[number])) return { mode: "last", months: r.months! };
  if (r?.mode === "custom") return { mode: "custom", from: day(r.from), to: day(r.to) };
  return { mode: "month" };
}
function useMonth() {
  const [m, setM] = useState(() => readStore("session", "ledger.month") || ym(new Date()));
  const set = (v: string) => {
    setM(v);
    writeStore("session", "ledger.month", v);
  };
  return [m, set] as const;
}

/** The most rows one list shows (the backend's cap); totals still count all. */
const LIST_CAP = 5000;

const md = mmdd;

export default function Expenses() {
  const [month, setMonth] = useMonth();
  const [range, setRange] = usePrefJson("ledger.range", readRange);
  const [q, setQ] = useState("");
  const [fLoc, setFLoc] = useIdList("ledger.filter.location");
  const [fItem, setFItem] = useIdList("ledger.filter.item");
  const [fStatus, setFStatus] = useIdList("ledger.filter.status");
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
  // link.expense(id) ("#/ledger/list?edit=<id>", a home widget row) opens that expense.
  useLinkQuery("/ledger/list", (q) => {
    const id = Number(q.get("edit"));
    if (!id) return false;
    db.get("expenses", id).then(
      (r) => (r ? setEdit(r) : toast("지출을 찾을 수 없습니다 (지워졌을 수 있습니다)", "error")),
      (e) => toast(String(e), "error"),
    );
  });
  const o = useLedgerOptions();
  const [basis, setBasis] = useBasis(true);
  const [order, setOrder] = useOrder();
  const col = basisCol(basis);
  const search = useDebounced(q);
  // null = open on that side.
  const [from, to]: readonly [string | null, string | null] =
    range.mode === "month" ? monthRange(new Date(`${month}-01T00:00`)) : range.mode === "last" ? [monthsAgo(range.months), today()] : [range.from, range.to];
  const filters: Filter[] = [];
  if (!search) {
    if (from) filters.push({ col, op: ">=", value: from });
    if (to) filters.push({ col, op: "<", value: `${to} 99` });
    // An open range on the delivery day still means "has a delivery day".
    if (!from && !to && basis === "delivery") filters.push({ col, op: "notnull" });
  }
  // A remembered filter value that was deleted since (or not synced here yet)
  // filters nothing: it must never hide rows while the button says "전체".
  const lLoc = liveIds(fLoc, o.loc);
  const lItem = liveIds(fItem, o.item);
  const lStatus = liveIds(fStatus, o.status);
  if (lLoc.length) filters.push({ col: "location_id", op: "in", value: lLoc });
  if (lItem.length) filters.push({ col: "item_id", op: "in", value: lItem });
  if (lStatus.length) filters.push({ col: "status_id", op: "in", value: lStatus });
  const { rows } = useRows("expenses", { filters, search, order: [[col, order], ["id", order]], limit: LIST_CAP });
  // Count and total over everything matched, not only the rows listed.
  // While the next ones load (other filters, or an expense changed) the figure
  // says so instead of showing the previous one or the listed rows' sum.
  const cur = useStats("expenses", { filters, search }, "amount", col);
  // The day shown first follows the basis; the other one shows under it when it differs.
  const dayOf = (r: Row) => (basis === "paid" ? paidDay(r) : basis === "delivery" ? r.expected_delivery ?? "" : r.purchased_at);
  const otherDay = (r: Row) => {
    if (basis === "delivery") return r.purchased_at ? `구매 ${md(r.purchased_at)}` : "";
    if (!r.paid_at || r.paid_at.slice(0, 10) === (r.purchased_at ?? "").slice(0, 10)) return "";
    return basis === "paid" ? `구매 ${md(r.purchased_at)}` : `출금 ${md(r.paid_at)}`;
  };
  const filtered = lLoc.length + lItem.length + lStatus.length > 0;
  // The days actually covered, for open ends ("처음" / "마지막").
  const edge = (v: string | null | undefined, open: string) => (cur?.ok ? v ?? open : "…");
  const shown = search ? "전체 기간 검색" : `${from ?? edge(cur?.ok ? cur.first : null, "처음")} ~ ${to ?? edge(cur?.ok ? cur.last : null, "마지막")}`;
  const count = cur?.ok ? cur.count : null;
  const shift = (n: number) => {
    const d = new Date(`${month}-01T00:00`);
    d.setMonth(d.getMonth() + n);
    setMonth(ym(d));
  };

  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <div className="seg" title="조회 기간">
          <button className={range.mode === "month" ? "on" : ""} onClick={() => setRange({ mode: "month" })}>월별</button>
          {LAST.map((n) => (
            <button key={n} className={range.mode === "last" && range.months === n ? "on" : ""} onClick={() => setRange({ mode: "last", months: n })}>{n === 12 ? "1년" : `${n}개월`}</button>
          ))}
          <button className={range.mode === "custom" ? "on" : ""} onClick={() => range.mode !== "custom" && setRange({ mode: "custom", from, to })}>기간 지정</button>
        </div>
        <SearchBox value={q} onChange={setQ} placeholder="전체 기간 검색" />
        <span className="spacer" />
        <button className="btn primary" onClick={() => setEdit({ purchased_at: today(), status_id: o.status[0]?.id ?? null })}>+ 지출 추가</button>
      </div>
      <div className="row" style={{ marginBottom: 12 }}>
        {range.mode === "month" && (
          <>
            <button className="icon-btn" onClick={() => shift(-1)} disabled={!!search}>‹</button>
            <input type="month" value={month} onChange={(e) => e.target.value && setMonth(e.target.value)} disabled={!!search} />
            <button className="icon-btn" onClick={() => shift(1)} disabled={!!search}>›</button>
          </>
        )}
        {range.mode === "custom" && (
          <>
            <label className="range-end">
              <span className="muted small">시작일</span>
              <input type="date" value={range.from ?? ""} max={range.to ?? undefined} onChange={(e) => setRange({ ...range, from: e.target.value || null })} disabled={!!search} />
              {range.from ? <button className="link-btn small" onClick={() => setRange({ ...range, from: null })}>미정으로</button> : <span className="faint small">미정 (처음부터)</span>}
            </label>
            <span className="faint">~</span>
            <label className="range-end">
              <span className="muted small">종료일</span>
              <input type="date" value={range.to ?? ""} min={range.from ?? undefined} onChange={(e) => setRange({ ...range, to: e.target.value || null })} disabled={!!search} />
              {range.to ? <button className="link-btn small" onClick={() => setRange({ ...range, to: null })}>미정으로</button> : <span className="faint small">미정 (마지막까지)</span>}
            </label>
          </>
        )}
        <span className="muted small">{shown}</span>
      </div>
      <div className="row" style={{ marginBottom: 12 }}>
        <MultiFilter label="결제 위치" options={o.loc} value={fLoc} onChange={setFLoc} />
        <MultiFilter label="품목" options={o.item} value={fItem} onChange={setFItem} />
        <MultiFilter label="상태" options={o.status} value={fStatus} onChange={setFStatus} />
        {filtered && <button className="link-btn small" onClick={() => (setFLoc([]), setFItem([]), setFStatus([]))}>필터 해제</button>}
      </div>
      <div className="row" style={{ marginBottom: 12 }}>
        <BasisToggle value={basis} onChange={setBasis} withDelivery />
        <Seg title="날짜 정렬" value={order} items={[["desc", "최신순"], ["asc", "오래된순"]]} onChange={setOrder} />
        <span className="spacer" />
        <span className="muted">
          {!cur ? "합계 계산 중…" : cur.ok ? (
            <>
              {cur.count.toLocaleString("ko-KR")}건 · <b style={{ color: "var(--text)" }}>{won(cur.sum)}</b>
            </>
          ) : (
            <span style={{ color: "var(--danger)" }}>건수·합계를 계산하지 못했습니다 (다시 열어 보세요)</span>
          )}
        </span>
      </div>
      {count !== null && count > rows.length && rows.length > 0 && (
        <div className="notice" style={{ marginBottom: 10 }}>
          목록은 정렬 순서대로 앞의 {rows.length.toLocaleString("ko-KR")}건만 보입니다. 건수와 합계는 전체 {count.toLocaleString("ko-KR")}건 기준입니다. 기간이나 필터를 좁히면 모두 볼 수 있습니다.
        </div>
      )}
      {rows.length === 0 ? (
        <Empty>{basis === "delivery" && !search ? "이 기간에 도착 예정인 지출이 없습니다 (예상 배송일을 넣은 지출만 보입니다)" : "지출 내역이 없습니다"}</Empty>
      ) : (
        <div className="tbl-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>{BASIS_LABEL[basis]}</th>
                <th>지출명</th>
                <th>품목</th>
                <th>결제 위치</th>
                <th>상태</th>
                <th className="num">금액</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.id} className="click" onClick={() => setEdit(r)}>
                  <td className="meta">
                    {md(dayOf(r)) || <span className="faint">-</span>}
                    {otherDay(r) && <div className="faint small">{otherDay(r)}</div>}
                  </td>
                  <td>
                    {r.name || <span className="faint">(이름 없음)</span>}
                    {r.memo && <span className="faint small"> · 📝</span>}
                    {r.source === "notification" && <span className="badge">알림</span>}
                  </td>
                  <td><OptionChip options={o.item} id={r.item_id} /></td>
                  <td><OptionChip options={o.loc} id={r.location_id} /></td>
                  <td>
                    <OptionChip options={o.status} id={r.status_id} />
                    {r.expected_delivery && basis !== "delivery" && <span className="faint small"> {r.expected_delivery.slice(5).replace("-", "/")} 도착</span>}
                  </td>
                  <td className="num"><b>{won(r.amount)}</b></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {edit && <ExpenseEditor key={edit.id ?? "new"} row={edit} onClose={() => setEdit(null)} />}
    </div>
  );
}
