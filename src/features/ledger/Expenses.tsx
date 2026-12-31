import { useState } from "react";
import { isDay } from "../../lib/links";
import { readStore, writeStore } from "../../lib/storage";
import { liveIds } from "../../lib/filters";
import { Filter, Row } from "../../lib/api";
import { useMediaQuery, useRows, useStats } from "../../lib/hooks";
import { basisCol, monthsAgo } from "./ledgerMath";
import { useIdList, usePref, usePrefJson } from "../../lib/uiPrefs";
import { monthRange, today, ym } from "../../lib/date";
import { ChoiceMenu, MultiFilter } from "../../components/MultiFilter";
import { Empty, SearchBox, Seg, useDebounced } from "../../components/ui";
import { Icon } from "../../components/Icon";
import prevIcon from "@material-symbols/svg-400/rounded/chevron_left.svg?raw";
import nextIcon from "@material-symbols/svg-400/rounded/chevron_right.svg?raw";
import { BASIS_LABEL, BasisToggle, CapNotice, LedgerTotal, LIST_CAP, useBasis, useLedgerOptions } from "./ledgerShared";
import { RangeBoxes } from "../../components/DayBox";
import { ExpenseTable } from "./ExpenseTable";

/**
 * 가계부 > "지출 내역" tab: the expense list (rendered by Ledger.tsx).
 *
 * Flow: the range (month / last N months / custom), the location/item/status
 * filters, the day basis (purchase / withdrawal / delivery) and the sort order
 * become one `filters` array -> useRows reads up to LIST_CAP rows for the table,
 * and useStats counts and sums *all* matching rows in Rust, so the totals stay
 * exact even when the list is capped. A text search ignores the date range and
 * searches every period. Clicking a row calls `onEdit` (Ledger.tsx opens
 * ExpenseEditor; it also handles "지출 추가" in the app header and the link
 * "#/ledger/list?edit=<id>").
 *
 * Remembered: range, filters, basis and order are synced preferences
 * (lib/uiPrefs); the month being browsed lives only for this session.
 *
 * The toolbar above the list keeps its lines whatever is chosen: every range
 * mode has one line of controls and the days it covers, "필터 해제" is always
 * there (invisible without a filter), and the total has its own room. On a
 * phone the filters, the basis and the order are six equal cells in two lines.
 */

type Order = "desc" | "asc";
const ORDERS = [["desc", "최신순"], ["asc", "오래된순"]] as const;
const BASES = (["purchase", "paid", "delivery"] as const).map((b) => [b, `${BASIS_LABEL[b]} 기준`] as const);
/** Sort direction by the basis day, a synced preference; anything unknown reads as newest first. */
function useOrder() {
  const [v, setV] = usePref("ledger.order");
  return [(v === "asc" ? "asc" : "desc") as Order, (x: Order) => setV(x)] as const;
}

/**
 * What the list shows: one month (browsed with the previous / next buttons), the last N months up to today, or a
 * start/end of your own where an empty end is open (all earlier / all later).
 * The choice is a shared preference; the month browsed stays for the session.
 */
type Range = { mode: "month" } | { mode: "last"; months: number } | { mode: "custom"; from: string | null; to: string | null };
const LAST = [1, 3, 6, 12] as const;
const day = (v: unknown) => (typeof v === "string" && isDay(v) ? v : null);
/**
 * Validates the stored/synced `ledger.range` value (it may come from another
 * device or an older version): anything malformed falls back to "month".
 */
function readRange(v: unknown): Range {
  const r = v as Partial<{ mode: string; months: number; from: unknown; to: unknown }> | null;
  if (r?.mode === "last" && LAST.includes(r.months as (typeof LAST)[number])) return { mode: "last", months: r.months! };
  if (r?.mode === "custom") return { mode: "custom", from: day(r.from), to: day(r.to) };
  return { mode: "month" };
}
/** The month browsed in "월별" mode ("YYYY-MM"); kept in session storage, so it survives tab switches but not a restart. */
function useMonth() {
  const [m, setM] = useState(() => readStore("session", "ledger.month") || ym(new Date()));
  const set = (v: string) => {
    setM(v);
    writeStore("session", "ledger.month", v);
  };
  return [m, set] as const;
}

/** The expense list screen. All state comes from preferences and the database; `onEdit` opens a row. */
export default function Expenses({ onEdit }: { onEdit: (r: Row) => void }) {
  const [month, setMonth] = useMonth();
  const [range, setRange] = usePrefJson("ledger.range", readRange);
  const [q, setQ] = useState("");
  const [fLoc, setFLoc] = useIdList("ledger.filter.location");
  const [fItem, setFItem] = useIdList("ledger.filter.item");
  const [fStatus, setFStatus] = useIdList("ledger.filter.status");
  const o = useLedgerOptions();
  const [basis, setBasis] = useBasis(true);
  const [order, setOrder] = useOrder();
  const narrow = useMediaQuery("(max-width: 760px)");
  const col = basisCol(basis);
  const search = useDebounced(q);
  // null = open on that side.
  const [from, to]: readonly [string | null, string | null] =
    range.mode === "month" ? monthRange(new Date(`${month}-01T00:00`)) : range.mode === "last" ? [monthsAgo(range.months), today()] : [range.from, range.to];
  // Rebuilt on every render; useRows/useStats compare it by value, not identity.
  const filters: Filter[] = [];
  // A search looks through every period, so the date bounds are dropped.
  if (!search) {
    if (from) filters.push({ col, op: ">=", value: from });
    // Day columns may hold "YYYY-MM-DD HH:MM"; "< day 99" keeps the whole end day.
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
  const { rows, loading, fresh } = useRows("expenses", { filters, search, order: [[col, order], ["id", order]], limit: LIST_CAP });
  // Nothing is drawn until the first list of the remembered filters is here:
  // not "지출 내역이 없습니다", and not the unfiltered list the query gives
  // while the option lists load. From then on the old rows stay until the new come.
  const [drawn, setDrawn] = useState(false);
  if (!drawn && o.ready && !loading && fresh) setDrawn(true);
  // Count and total over everything matched, not only the rows listed.
  const stats = useStats("expenses", { filters, search }, "amount", col);
  const cur = drawn ? stats : null;
  const filtered = lLoc.length + lItem.length + lStatus.length > 0;
  // The days actually covered, for open ends ("처음" / "마지막").
  const edge = (v: string | null | undefined, open: string) => (cur?.ok && !cur.stale ? v ?? open : "…");
  const shown = search ? "전체 기간 검색" : `${from ?? edge(cur?.ok ? cur.first : null, "처음")} ~ ${to ?? edge(cur?.ok ? cur.last : null, "마지막")}`;
  /** Moves the browsed month by `n` (previous = -1, next = +1). */
  const shift = (n: number) => {
    const d = new Date(`${month}-01T00:00`);
    d.setMonth(d.getMonth() + n);
    setMonth(ym(d));
  };

  const picks = (
    <>
      {/* The short name fits a phone's cell without being cut. */}
      <MultiFilter label={narrow ? "위치" : "결제 위치"} options={o.loc} value={fLoc} onChange={setFLoc} />
      <MultiFilter label="품목" options={o.item} value={fItem} onChange={setFItem} />
      <MultiFilter label="상태" options={o.status} value={fStatus} onChange={setFStatus} />
    </>
  );
  const clearAll = () => (setFLoc([]), setFItem([]), setFStatus([]));

  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        {/* Range picker; switching to "기간 지정" starts from the range shown now. */}
        <Seg
          fill
          title="조회 기간"
          value={range.mode === "last" ? range.months : range.mode}
          items={[["month", "월별"], ...LAST.map((n) => [n, n === 12 ? "1년" : `${n}개월`] as const), ["custom", "기간 지정"]]}
          onChange={(k) => {
            if (k === "month") setRange({ mode: "month" });
            else if (k === "custom") range.mode !== "custom" && setRange({ mode: "custom", from, to });
            else setRange({ mode: "last", months: k });
          }}
        />
        <SearchBox value={q} onChange={setQ} placeholder="전체 기간 검색" />
      </div>
      {/* Controls, then the days covered (a line of its own on a phone): the same height in every mode. */}
      <div className="range-bar">
        {range.mode === "month" ? (
          <span className="range-ctl">
            <button className="icon-btn" aria-label="이전 달" title="이전 달" onClick={() => shift(-1)} disabled={!!search}><Icon svg={prevIcon} size={20} /></button>
            <input type="month" aria-label="조회할 달" value={month} onChange={(e) => e.target.value && setMonth(e.target.value)} disabled={!!search} />
            <button className="icon-btn" aria-label="다음 달" title="다음 달" onClick={() => shift(1)} disabled={!!search}><Icon svg={nextIcon} size={20} /></button>
            {/* Back to now, like PeriodNav's "오늘". */}
            <button className="btn" onClick={() => setMonth(ym(new Date()))} disabled={!!search || month === ym(new Date())}>이번 달</button>
          </span>
        ) : (
          <>
            {/* The last N months show their days in the same boxes; changing one makes it "기간 지정". */}
            <span className="range-ctl">
              <RangeBoxes from={from} to={to} onFrom={(v) => setRange({ mode: "custom", from: v, to })} onTo={(v) => setRange({ mode: "custom", from, to: v })} disabled={!!search} />
            </span>
            {/* Leaves an end open (no first / no last day). */}
            <span className="range-open">
              <button className="link-btn small" title="시작일을 비워 처음부터 봅니다" onClick={() => setRange({ mode: "custom", from: null, to })} disabled={!!search || !from}>처음부터</button>
              <button className="link-btn small" title="종료일을 비워 마지막까지 봅니다" onClick={() => setRange({ mode: "custom", from, to: null })} disabled={!!search || !to}>끝까지</button>
            </span>
          </>
        )}
        <span className="range-text muted small">{shown}</span>
      </div>
      {narrow ? (
        <>
          <div className="exp-picks">
            {picks}
            <ChoiceMenu wide label="날짜 기준" value={basis} items={BASES} short={BASIS_LABEL} onChange={setBasis} />
            <ChoiceMenu wide label="날짜 정렬" value={order} items={ORDERS} onChange={setOrder} />
            {/* The sixth cell, there also with nothing to clear: no hole beside the order. */}
            <button className="btn ghost exp-clear" disabled={!filtered} onClick={clearAll}>필터 해제</button>
          </div>
          <div className="ledger-sum" style={{ marginBottom: 12 }}><LedgerTotal st={cur} /></div>
        </>
      ) : (
        <>
          <div className="row" style={{ marginBottom: 12 }}>{picks}</div>
          <div className="row" style={{ marginBottom: 12 }}>
            <BasisToggle value={basis} onChange={setBasis} withDelivery />
            <Seg title="날짜 정렬" value={order} items={ORDERS} onChange={setOrder} />
            {/* Here, not beside the filters: it would add a line there whenever a filter is chosen. */}
            <span className="ledger-sum">
              <button className="link-btn small" style={{ visibility: filtered ? undefined : "hidden" }} onClick={clearAll}>필터 해제</button>
              <LedgerTotal st={cur} />
            </span>
          </div>
        </>
      )}
      <CapNotice rows={drawn ? rows : []} st={cur} which="정렬 순서대로 앞의"> 기간이나 필터를 좁히면 모두 볼 수 있습니다.</CapNotice>
      {!drawn ? null : rows.length === 0 ? (
        <Empty>{basis === "delivery" && !search ? "이 기간에 도착 예정인 지출이 없습니다 (예상 배송일을 넣은 지출만 보입니다)" : "지출 내역이 없습니다"}</Empty>
      ) : (
        <ExpenseTable rows={rows} basis={basis} onEdit={onEdit} />
      )}
    </div>
  );
}
