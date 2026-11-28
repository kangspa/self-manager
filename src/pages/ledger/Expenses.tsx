import { useRef, useState } from "react";
import { db, Filter, Row } from "../../lib/api";
import { OptionItem, useAutosave, useOptions, useRows } from "../../lib/hooks";
import { monthRange, today, won, ym } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { Chip, confirmDialog, toast, Empty, Field, Modal, OptionChip, OptionSelect, SearchBox, useDebounced } from "../../components/ui";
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

function remembered(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function remember(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* not remembered */
  }
}

/**
 * Remembered per device, shared by the list and the dashboard. The dashboard
 * counts money, so it has no delivery basis and reads that as the purchase day.
 */
export function useBasis(withDelivery = false) {
  const [b, setB] = useState<Basis>(() => {
    const v = remembered("ledger.basis");
    return v === "paid" || (withDelivery && v === "delivery") ? v : "purchase";
  });
  const set = (v: Basis) => (setB(v), remember("ledger.basis", v));
  return [b, set] as const;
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
  const [o, setO] = useState<Order>(() => (remembered("ledger.order") === "asc" ? "asc" : "desc"));
  const set = (v: Order) => (setO(v), remember("ledger.order", v));
  return [o, set] as const;
}

/** Several options of one set at once; none picked = no filter. */
function MultiFilter({ options, value, onChange, label }: { options: OptionItem[]; value: number[]; onChange: (v: number[]) => void; label: string }) {
  const [open, setOpen] = useState(false);
  const picked = options.filter((o) => value.includes(o.id));
  const visible = options.filter((o) => !o.archived || value.includes(o.id));
  const toggle = (id: number) => onChange(value.includes(id) ? value.filter((x) => x !== id) : [...value, id]);
  return (
    <div className="add-menu multi-filter">
      <button className={`btn ${picked.length ? "on" : ""}`} onClick={() => setOpen(!open)}>
        {picked.length === 0 ? `${label} 전체` : picked.length === 1 ? picked[0].label : `${label} ${picked.length}개`} ▾
      </button>
      {open && (
        <>
          <div className="add-menu-back" onClick={() => setOpen(false)} />
          <div className="add-menu-pop multi-filter-pop">
            {visible.length === 0 && <div className="faint small" style={{ padding: 8 }}>선택값이 없습니다</div>}
            {visible.map((o) => (
              <label key={o.id} className="multi-filter-item">
                <input type="checkbox" checked={value.includes(o.id)} onChange={() => toggle(o.id)} />
                <Chip label={o.label} color={o.color} />
              </label>
            ))}
            {value.length > 0 && <button onClick={() => onChange([])}>모두 해제</button>}
          </div>
        </>
      )}
    </div>
  );
}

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
  const [month, setMonth] = useState(ym(new Date()));
  const [q, setQ] = useState("");
  const [fLoc, setFLoc] = useState<number[]>([]);
  const [fItem, setFItem] = useState<number[]>([]);
  const [fStatus, setFStatus] = useState<number[]>([]);
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
  const o = useLedgerOptions();
  const [basis, setBasis] = useBasis(true);
  const [order, setOrder] = useOrder();
  const col = basisCol(basis);
  const search = useDebounced(q);
  const [from, to] = monthRange(new Date(`${month}-01T00:00`));
  const filters: Filter[] = [];
  if (!search) {
    filters.push({ col, op: ">=", value: from }, { col, op: "<", value: `${to} 99` });
  }
  if (fLoc.length) filters.push({ col: "location_id", op: "in", value: fLoc });
  if (fItem.length) filters.push({ col: "item_id", op: "in", value: fItem });
  if (fStatus.length) filters.push({ col: "status_id", op: "in", value: fStatus });
  const { rows } = useRows("expenses", { filters, search, order: [[col, order], ["id", order]], limit: 3000 });
  // The day shown first follows the basis; the other one shows under it when it differs.
  const dayOf = (r: Row) => (basis === "paid" ? paidDay(r) : basis === "delivery" ? r.expected_delivery ?? "" : r.purchased_at);
  const otherDay = (r: Row) => {
    if (basis === "delivery") return r.purchased_at ? `구매 ${md(r.purchased_at)}` : "";
    if (!r.paid_at || r.paid_at.slice(0, 10) === (r.purchased_at ?? "").slice(0, 10)) return "";
    return basis === "paid" ? `구매 ${md(r.purchased_at)}` : `출금 ${md(r.paid_at)}`;
  };
  const filtered = fLoc.length + fItem.length + fStatus.length > 0;
  const total = rows.reduce((s, r) => s + (r.amount ?? 0), 0);
  const shift = (n: number) => {
    const d = new Date(`${month}-01T00:00`);
    d.setMonth(d.getMonth() + n);
    setMonth(ym(d));
  };

  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <button className="icon-btn" onClick={() => shift(-1)}>‹</button>
        <input type="month" value={month} onChange={(e) => e.target.value && setMonth(e.target.value)} disabled={!!search} />
        <button className="icon-btn" onClick={() => shift(1)}>›</button>
        <SearchBox value={q} onChange={setQ} placeholder="전체 기간 검색" />
        <span className="spacer" />
        <button className="btn primary" onClick={() => setEdit({ purchased_at: today(), status_id: o.status[0]?.id ?? null })}>+ 지출 추가</button>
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
        <span className="muted">{rows.length}건 · <b style={{ color: "var(--text)" }}>{won(total)}</b></span>
      </div>
      {rows.length === 0 ? (
        <Empty>{basis === "delivery" && !search ? "이 달에 도착 예정인 지출이 없습니다 (예상 배송일을 넣은 지출만 보입니다)" : "지출 내역이 없습니다"}</Empty>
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
