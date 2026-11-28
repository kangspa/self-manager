import { useEffect, useRef, useState } from "react";
import { db, Filter, onChange, Row } from "../../lib/api";
import { useAutosave, useLoad, useOptions, useRows } from "../../lib/hooks";
import { useIdList, usePref, usePrefJson } from "../../lib/uiPrefs";
import { monthRange, parseYmd, today, won, ym, ymd } from "../../lib/date";
import { MultiFilter } from "../../components/MultiFilter";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, toast, Empty, Field, Modal, OptionChip, OptionSelect, SearchBox, useDebounced } from "../../components/ui";
import { RichText } from "../../components/RichText";

export function useLedgerOptions() {
  return { loc: useOptions("expense.location"), item: useOptions("expense.item"), status: useOptions("expense.status") };
}

/** Which day an expense counts on: bought, money leaves, or (list only) arrives. */
export type Basis = "purchase" | "paid" | "delivery";
/** `paid_day` = the withdrawal day, or the purchase day when none is set apart. */
export const basisCol = (b: Basis) => (b === "paid" ? "paid_day" : b === "delivery" ? "expected_delivery" : "purchased_at");
/** An empty withdrawal day means the purchase day. */
const paidDay = (r: Partial<Row>) => (r.paid_at || r.purchased_at || "").slice(0, 10);
const BASIS_LABEL: Record<Basis, string> = { purchase: "구매일", paid: "출금일", delivery: "배송일" };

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
    <div className="seg" title="어느 날짜로 고르고 셀지">
      {all.map((b) => (
        <button key={b} className={value === b ? "on" : ""} onClick={() => onChange(b)}>{BASIS_LABEL[b]} 기준</button>
      ))}
    </div>
  );
}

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
const isDay = (v: unknown): v is string => typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v);
function readRange(v: unknown): Range {
  const r = v as Partial<{ mode: string; months: number; from: unknown; to: unknown }> | null;
  if (r?.mode === "last" && LAST.includes(r.months as (typeof LAST)[number])) return { mode: "last", months: r.months! };
  if (r?.mode === "custom") return { mode: "custom", from: isDay(r.from) ? r.from : null, to: isDay(r.to) ? r.to : null };
  return { mode: "month" };
}
function monthsAgo(n: number) {
  const d = parseYmd(today());
  d.setMonth(d.getMonth() - n);
  return ymd(d);
}
function useMonth() {
  const [m, setM] = useState(() => {
    try {
      return sessionStorage.getItem("ledger.month") || ym(new Date());
    } catch {
      return ym(new Date());
    }
  });
  const set = (v: string) => {
    setM(v);
    try {
      sessionStorage.setItem("ledger.month", v);
    } catch {
      /* this view only */
    }
  };
  return [m, set] as const;
}

/** The most rows one list shows (the backend's cap); totals still count all. */
const LIST_CAP = 5000;

const md = (s?: string | null) => (s ?? "").slice(5, 10).replace("-", "/");

/** Full editor for one expense. `row` without id = new expense. */
/**
 * `create` replaces the plain insert of a new expense (the inbox adds it and
 * links the notification in one step); when it throws, the editor stays open.
 */
export function ExpenseEditor({ row, onClose, create }: { row: Partial<Row>; onClose: () => void; create?: (r: Record<string, unknown>) => Promise<Row> }) {
  const o = useLedgerOptions();
  const isNew = !row.id;
  const [d, setD, flush] = useAutosave<Partial<Row>>(row, async (v) => {
    if (!isNew) await db.upsert("expenses", { ...v, id: row.id });
  });
  const set = (k: string, v: unknown) => setD((x) => ({ ...x, [k]: v }));
  // A second press while the first add is still saving must not add it again.
  const saving = useRef(false);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    if (isNew) {
      if (saving.current) return;
      saving.current = true;
      setBusy(true);
      try {
        const r = { source: "manual", ...d, amount: Number(d.amount) || 0, purchased_at: d.purchased_at || today() };
        await (create ? create(r) : db.upsert("expenses", r));
      } catch (e) {
        saving.current = false;
        setBusy(false);
        toast(String(e), "error");
        return;
      }
    } else flush();
    onClose();
  };
  // An empty withdrawal day follows the purchase day; a chosen one stays as
  // chosen (even on the purchase day) until "구매 날짜와 같게" empties it.
  return (
    <Modal
      open
      wide
      onClose={isNew ? onClose : save}
      title={isNew ? "지출 추가" : "지출 상세"}
      footer={
        <>
          {!isNew && <button className="btn danger" onClick={async () => (await confirmDialog("이 지출을 삭제할까요?", true)) && (await db.remove("expenses", row.id!), onClose())}>삭제</button>}
          <span className="spacer" />
          {isNew && <button className="btn" onClick={onClose}>취소</button>}
          <button className="btn primary" onClick={save} disabled={busy}>{isNew ? "추가" : "완료"}</button>
        </>
      }
    >
      <div className="grid2" style={{ gap: "0 14px" }}>
        <Field label="지출명">
          <input value={d.name ?? ""} onChange={(e) => set("name", e.target.value)} autoFocus={isNew} />
        </Field>
        <Field label="구매 금액 (원)">
          <input type="number" inputMode="numeric" value={d.amount ?? ""} onChange={(e) => set("amount", e.target.value === "" ? null : Number(e.target.value))} />
        </Field>
        <Field label="구매 날짜">
          <input type="date" value={(d.purchased_at ?? "").slice(0, 10)} onChange={(e) => e.target.value && set("purchased_at", e.target.value)} />
        </Field>
        <Field
          label="출금 날짜"
          hint={
            d.paid_at ? (
              <button type="button" className="link-btn" onClick={(e) => (e.preventDefault(), set("paid_at", null))}>구매 날짜와 같게</button>
            ) : (
              "구매 날짜를 따라갑니다"
            )
          }
        >
          <input type="date" value={paidDay(d)} onChange={(e) => e.target.value && set("paid_at", e.target.value)} />
        </Field>
        <Field label="결제 위치">
          <OptionSelect options={o.loc} value={d.location_id} onChange={(v) => set("location_id", v)} setKey="expense.location" />
        </Field>
        <Field label="품목">
          <OptionSelect options={o.item} value={d.item_id} onChange={(v) => set("item_id", v)} setKey="expense.item" />
        </Field>
        <Field label="현재 상태">
          <OptionSelect options={o.status} value={d.status_id} onChange={(v) => set("status_id", v)} setKey="expense.status" />
        </Field>
        <Field label="예상 배송일">
          <input type="date" value={d.expected_delivery ?? ""} onChange={(e) => set("expected_delivery", e.target.value || null)} />
        </Field>
        <Field label="URL">
          <input type="url" value={d.url ?? ""} placeholder="https://" onChange={(e) => set("url", e.target.value)} />
        </Field>
      </div>
      <Field label="메모">
        <RichText value={d.memo ?? ""} onChange={(v) => set("memo", v)} placeholder="구매 이유, 옵션, 교환/환불 메모 등 자유롭게" owner={row.id ? { table: "expenses", id: row.id } : undefined} />
      </Field>
      {!isNew && <LooseFiles ownerTable="expenses" ownerId={row.id} texts={[d.memo]} />}
      {d.raw_text && (
        <details>
          <summary className="muted small">원본 알림 문구</summary>
          <pre className="notice" style={{ whiteSpace: "pre-wrap" }}>{d.raw_text}</pre>
        </details>
      )}
      {!isNew && <div className="faint small">변경 사항은 자동 저장됩니다{row.source === "notification" ? " · 알림에서 가져옴" : ""}</div>}
    </Modal>
  );
}

export default function Expenses() {
  const [month, setMonth] = useMonth();
  const [range, setRange] = usePrefJson("ledger.range", readRange);
  const [q, setQ] = useState("");
  const [fLoc, setFLoc] = useIdList("ledger.filter.location");
  const [fItem, setFItem] = useIdList("ledger.filter.item");
  const [fStatus, setFStatus] = useIdList("ledger.filter.status");
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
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
  const live = (ids: number[], opts: { id: number }[]) => ids.filter((id) => opts.some((x) => x.id === id));
  const lLoc = live(fLoc, o.loc);
  const lItem = live(fItem, o.item);
  const lStatus = live(fStatus, o.status);
  if (lLoc.length) filters.push({ col: "location_id", op: "in", value: lLoc });
  if (lItem.length) filters.push({ col: "item_id", op: "in", value: lItem });
  if (lStatus.length) filters.push({ col: "status_id", op: "in", value: lStatus });
  const { rows } = useRows("expenses", { filters, search, order: [[col, order], ["id", order]], limit: LIST_CAP });
  // Count and total over everything matched, not only the rows listed.
  // Totals are shown only for the exact query and data they were computed on:
  // while the next ones load (other filters, or an expense changed) the figure
  // says so instead of showing the previous one or the listed rows' sum.
  const [tick, setTick] = useState(0);
  useEffect(() => onChange((t) => (t === "expenses" || t === "*") && setTick((n) => n + 1)), []);
  const statKey = JSON.stringify([filters, search, col, tick]);
  const { data: st } = useLoad(
    () => db.stats("expenses", { filters, search }, "amount", col).then((v) => ({ key: statKey, ok: true as const, ...v }), () => ({ key: statKey, ok: false as const })),
    [statKey],
    [],
  );
  const cur = st && st.key === statKey ? st : null;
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
        <div className="seg" title="날짜 정렬">
          <button className={order === "desc" ? "on" : ""} onClick={() => setOrder("desc")}>최신순</button>
          <button className={order === "asc" ? "on" : ""} onClick={() => setOrder("asc")}>오래된순</button>
        </div>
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
