import { useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { db, Row } from "../../lib/api";
import { useAutosave, useRows } from "../../lib/hooks";
import { today } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, toast, Field, FootError, Modal, MoneyInput, OptionSelect } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { Icon } from "../../components/Icon";
import openIcon from "@material-symbols/svg-400/rounded/open_in_new.svg?raw";
import { Block, paidDay, useLedgerOptions } from "./ledgerShared";
import { DayBox } from "../../components/DayBox";

/**
 * The expense dialog (지출 추가 / 지출 상세): name, amount, purchase and
 * withdrawal days, location/item/status, expected delivery, URL, rich memo,
 * attachments and, for imported ones, the original notification text.
 *
 * Two modes:
 * - Existing expense: every edit autosaves (useAutosave); closing flushes the
 *   pending save. The footer can delete it.
 * - New expense (no id): nothing is written until "추가" (it needs a name or an amount);
 *   closing discards it.
 *
 * Used by: Ledger (row clicks in 지출 내역 and 리스트, the header's "지출 추가",
 * link.expense and "?edit=" links) and Inbox (turn a payment notification into
 * an expense).
 */
/**
 * `url` as a web address the browser can open ("shop.com/1" gets "https://"),
 * or null when it is empty or another kind of link (javascript:, file:, ...).
 */
function webUrl(url: unknown): string | null {
  const t = typeof url === "string" ? url.trim() : "";
  if (!t) return null;
  const full = /^[a-z][a-z0-9+.-]*:/i.test(t) ? t : `https://${t}`;
  try {
    const u = new URL(full);
    return u.protocol === "http:" || u.protocol === "https:" ? u.href : null;
  } catch {
    return null;
  }
}

/** Full editor for one expense. `row` without id = new expense. */
/**
 * `create` replaces the plain insert of a new expense (the inbox adds it and
 * links the notification in one step); when it throws, the editor stays open.
 */
export function ExpenseEditor({ row, onClose, create }: { row: Partial<Row>; onClose: () => void; create?: (r: Record<string, unknown>) => Promise<Row> }) {
  const o = useLedgerOptions();
  const isNew = !row.id;
  // The row as stored now: a sync merged while the dialog is open reaches the
  // fields not edited here, instead of being written back. A new one has no row yet.
  const live = useRows("expenses", { filters: [{ col: "id", op: "=", value: row.id ?? -1 }], limit: 1 }).rows[0];
  // d = the form's working copy; edits autosave only for an existing row.
  const [d, setD, flush] = useAutosave<Partial<Row>>(row.id ? live ?? row : row, async (v) => {
    if (!isNew) await db.upsert("expenses", { ...v, id: row.id });
  });
  const set = (k: string, v: unknown) => setD((x) => ({ ...x, [k]: v }));
  // A second press while the first add is still saving must not add it again.
  const saving = useRef(false);
  const [busy, setBusy] = useState(false);
  const blank = !(d.name ?? "").trim() && !Number(d.amount);
  const [refused, setRefused] = useState(false);
  const name = useRef<HTMLInputElement>(null);
  /** "추가"/"완료" (and closing an existing one): insert the new row, or flush the autosave; then close. */
  const save = async () => {
    if (isNew) {
      if (saving.current) return;
      if (blank) {
        setRefused(true);
        name.current?.focus();
        return;
      }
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
      form={isNew}
      wide
      steady
      onClose={isNew ? onClose : save}
      title={isNew ? "지출 추가" : "지출 상세"}
      footer={
        <>
          {!isNew && <button className="btn danger" onClick={async () => (await confirmDialog("이 지출을 삭제할까요?", true)) && (await db.remove("expenses", row.id!), onClose())}>삭제</button>}
          <FootError>{isNew && refused && blank && "지출명이나 금액을 적어 주세요"}</FootError>
          {isNew && <button className="btn" onClick={onClose}>취소</button>}
          <button className="btn primary" onClick={save} disabled={busy}>{isNew ? "추가" : "완료"}</button>
        </>
      }
    >
      <div className="grid2" style={{ gap: "0 14px" }}>
        <Field label="지출명">
          <input ref={name} value={d.name ?? ""} onChange={(e) => set("name", e.target.value)} autoFocus={isNew} />
        </Field>
        <Field label="구매 금액 (원)">
          <MoneyInput value={d.amount} onChange={(v) => set("amount", v)} />
        </Field>
        <Field label="구매 날짜">
          <DayBox value={(d.purchased_at ?? "").slice(0, 10)} onChange={(v) => v && set("purchased_at", v)} />
        </Field>
        {/* Block, not Field (a <label>): its hint holds a button. */}
        <Block
          label="출금 날짜"
          hint={
            d.paid_at ? (
              <button type="button" className="link-btn" onClick={() => set("paid_at", null)}>구매 날짜와 같게</button>
            ) : (
              "구매 날짜를 따라갑니다"
            )
          }
        >
          <DayBox aria-label="출금 날짜" value={paidDay(d)} onChange={(v) => v && set("paid_at", v)} />
        </Block>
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
          <DayBox value={d.expected_delivery ?? ""} onChange={(v) => set("expected_delivery", v || null)} />
        </Field>
        <Block label="URL">
          <div className="row nowrap" style={{ gap: 6 }}>
            <input type="url" aria-label="URL" value={d.url ?? ""} placeholder="https://" onChange={(e) => set("url", e.target.value)} style={{ flex: 1, minWidth: 0 }} />
            {/* Always there: coming and going with the text, it would resize the box being typed in. */}
            <button
              type="button"
              className="btn sm"
              title="브라우저에서 열기"
              disabled={!webUrl(d.url)}
              onClick={() => {
                const u = webUrl(d.url);
                if (u) openUrl(u).catch((e) => toast(`열 수 없습니다: ${e}`, "error"));
              }}
            >
              <Icon svg={openIcon} /> 열기
            </button>
          </div>
        </Block>
      </div>
      <Field label="메모">
        <RichText value={d.memo ?? ""} onChange={(v) => set("memo", v)} placeholder="구매 이유, 옵션, 교환/환불 메모 등 자유롭게" owner={row.id ? { table: "expenses", id: row.id } : undefined} />
      </Field>
      {/* Attachments need a saved row to hang on, so only for an existing expense. */}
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
