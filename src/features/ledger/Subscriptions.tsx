import { useEffect, useRef, useState } from "react";
import { api, db, Row } from "../../lib/api";
import { useLoad, useRows, useSettingRow, useToday } from "../../lib/hooks";
import { changedOnly } from "../../lib/json";
import { addDays, daysUntil, fmtDate, monthRange, parseYmd, WEEKDAYS, won } from "../../lib/date";
import { Block, confirmDialog, Empty, Field, Modal, MoneyInput, OptionChip, OptionSelect, pressable, run, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import { RichText } from "../../components/RichText";
import { askNotifyPermission, notifyAllowed, NOTIFY_OFF } from "../../lib/notify";
import { isAndroid } from "../../lib/platform";
import { useLedgerOptions } from "./ledgerShared";
import { parseRemind, REMIND_KEY, remindValue } from "./reminders";
import { DayBox } from "../../components/DayBox";
import { firstLive } from "../../lib/filters";

/**
 * 가계부 > "정기 결제" tab: recurring payments (subscriptions, phone bill, ...).
 *
 * Left column: the registered subscriptions with their next payment day.
 * Right column: this month's schedule; a past or upcoming payment can be
 * copied into the expense list with "지출로 기록" (marked 기록됨 once an
 * expense with that subscription_id exists on that day).
 * Above both: whether and when a notification tells of a payment the day before.
 * The schedule itself (which dates a cycle falls on, month-end clamping,
 * start/end dates) is computed in Rust by api.subscriptionSchedule.
 */

/** Cycle values stored in `subscriptions.cycle`, with their labels. */
const CYCLES: [string, string][] = [["monthly", "매월"], ["yearly", "매년"], ["weekly", "매주"]];

/** "매월 25일" / "매년 3월 1일" / "매주 월요일". For weekly, `day` is a weekday index (0 = Sunday). */
function cycleText(s: Row) {
  if (s.cycle === "weekly") return `매주 ${WEEKDAYS[(s.day ?? 1) % 7]}요일`;
  if (s.cycle === "yearly") return `매년 ${s.month ?? 1}월 ${s.day ?? 1}일`;
  return `매월 ${s.day ?? 1}일`;
}

/** A typed day or month as a whole number from 1 to `max`, as Rust reads it (an emptied box is 0). */
const within = (v: unknown, max: number) => Math.min(max, Math.max(1, Math.trunc(Number(v)) || 1));

/**
 * Add/edit dialog for one subscription (`row` without id = new). Unlike
 * ExpenseEditor it does not autosave: changes are written on "저장", and of an
 * existing one only the fields changed here (see changedOnly).
 */
function SubEditor({ row, onClose }: { row: Partial<Row>; onClose: () => void }) {
  const o = useLedgerOptions();
  const [d, setD] = useState<Partial<Row>>({ cycle: "monthly", day: new Date().getDate(), active: 1, ...row });
  const set = (k: string, v: unknown) => setD((x) => ({ ...x, [k]: v }));
  // One write at a time: a double tap on 저장 must not add the subscription twice.
  const [busy, setBusy] = useState(false);
  // `day` is a weekday (0-6) for a weekly payment and a day of the month for the
  // others, so it is chosen anew between the two; the stored cycle gets its stored day back.
  const setCycle = (c: string) =>
    setD((x) => (c === x.cycle ? x : { ...x, cycle: c, day: c === row.cycle ? row.day : c === "weekly" ? new Date().getDay() : x.cycle === "weekly" ? new Date().getDate() : x.day }));
  /** Runs `fn` (save or delete) once; closes on success, keeps the dialog open with a message on failure. */
  const write = async (fn: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(true);
    try {
      await fn();
      onClose();
    } catch (e) {
      toast(String(e), "error");
      setBusy(false);
    }
  };
  const save = () => {
    // Drop the timestamp columns (the backend sets them) and send id only when editing.
    const { id, created_at, updated_at, ...rest } = d;
    const next: Record<string, unknown> = { ...rest, amount: Number(d.amount) || 0 };
    // A weekly `day` stays as stored: an old one above 6 is read as day % 7.
    if (d.cycle !== "weekly") next.day = within(d.day, 31);
    if (d.cycle === "yearly") next.month = within(d.month, 12);
    const cols = id ? changedOnly(row, next) : next;
    return write(async () => {
      if (Object.keys(cols).length) await db.upsert("subscriptions", id ? { id, ...cols } : cols);
    });
  };
  const del = async () => {
    if (row.id && (await confirmDialog("삭제할까요?", true))) await write(() => db.remove("subscriptions", row.id!));
  };
  return (
    <Modal
      open
      form
      wide
      steady
      onClose={onClose}
      title={row.id ? "정기 결제 수정" : "정기 결제 추가"}
      footer={
        <>
          {row.id && <button className="btn danger" onClick={del} disabled={busy}>삭제</button>}
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={save} disabled={busy}>저장</button>
        </>
      }
    >
      <Field label="이름"><input value={d.name ?? ""} onChange={(e) => set("name", e.target.value)} autoFocus={!row.id} placeholder="예: 넷플릭스, 통신비" /></Field>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="금액 (원)"><MoneyInput value={d.amount} onChange={(v) => set("amount", v)} /></Field>
        <Field label="주기">
          <select value={d.cycle} onChange={(e) => setCycle(e.target.value)}>
            {CYCLES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
          </select>
        </Field>
        {/* One cell with one hint line for every cycle, so the fields after it stay where they are. */}
        <Block label="결제일" hint={d.cycle === "weekly" ? "매주 이 요일에 결제됩니다" : "말일보다 크면 그 달 말일에 결제된 것으로 봅니다"}>
          <div className="sub-day">
            {d.cycle === "yearly" && (
              <>
                <input type="number" aria-label="결제 월" min={1} max={12} value={d.month ?? 1} onChange={(e) => set("month", Number(e.target.value))} />
                <span>월</span>
              </>
            )}
            {d.cycle === "weekly" ? (
              <select aria-label="결제 요일" value={(d.day ?? 1) % 7} onChange={(e) => set("day", Number(e.target.value))}>
                {WEEKDAYS.map((w, i) => <option key={i} value={i}>{w}요일</option>)}
              </select>
            ) : (
              <>
                <input type="number" aria-label="결제일" min={1} max={31} value={d.day ?? 1} onChange={(e) => set("day", Number(e.target.value))} />
                <span>일</span>
              </>
            )}
          </div>
        </Block>
        <Field label="결제 위치"><OptionSelect options={o.loc} value={d.location_id} onChange={(v) => set("location_id", v)} setKey="expense.location" /></Field>
        <Field label="품목"><OptionSelect options={o.item} value={d.item_id} onChange={(v) => set("item_id", v)} setKey="expense.item" /></Field>
        <Field label="URL"><input type="url" value={d.url ?? ""} onChange={(e) => set("url", e.target.value)} /></Field>
        <Field label="시작일 (선택)"><DayBox value={d.start_date ?? ""} onChange={(v) => set("start_date", v || null)} /></Field>
        <Field label="종료일 (선택)"><DayBox value={d.end_date ?? ""} onChange={(v) => set("end_date", v || null)} /></Field>
      </div>
      <Block label="메모"><RichText value={d.memo ?? ""} onChange={(v) => set("memo", v)} owner={row.id ? { table: "subscriptions", id: row.id } : undefined} /></Block>
      <label className="row"><input type="checkbox" checked={!!d.active} onChange={(e) => set("active", e.target.checked ? 1 : 0)} /> 사용 중</label>
    </Modal>
  );
}

/** The payments between two days; none (with the error shown) when they cannot be read, so the lists still draw. */
const schedule = (from: string, to: string) =>
  api.subscriptionSchedule(from, to).catch((e) => {
    toast(String(e), "error");
    return [];
  });

/** The notification of the day before a payment: on or off, and its time (see ./reminders). Saved as soon as it is changed. */
function RemindRow() {
  const { value, loading, save } = useSettingRow(REMIND_KEY);
  const { on, time } = parseRemind(value);
  // What is being typed, until it is stored: the box must not fall back to the
  // stored time between two keys.
  const [typed, setTyped] = useState<string | null>(null);
  const saving = useRef<Promise<unknown>>(Promise.resolve());
  const change = (next: boolean, at: string) => {
    saving.current = save(remindValue(next, at));
    return saving.current;
  };
  // On from the start, so a phone that refused the permission would show a
  // reminder that never rings: said here, also after a visit to its settings.
  const [allowed, setAllowed] = useState(true);
  useEffect(() => {
    if (!isAndroid) return;
    const look = () => void notifyAllowed().then(setAllowed);
    look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  }, []);
  const turn = async (next: boolean) => {
    if (next) {
      const ok = await askNotifyPermission();
      setAllowed(ok);
      if (!ok) toast(NOTIFY_OFF, "error");
    }
    await change(next, time);
  };
  return (
    <div className="row" style={{ marginBottom: 14, visibility: loading ? "hidden" : undefined }}>
      <label className="row nowrap"><input type="checkbox" checked={on} onChange={(e) => turn(e.target.checked)} /> 결제 하루 전에 알림</label>
      <input
        type="time"
        aria-label="알림 시각"
        value={typed ?? time}
        disabled={!on}
        onChange={(e) => {
          setTyped(e.target.value);
          // A phone's picker gives the time once. Typed on a PC it passes through
          // others ("오전 8시" on the way to "오후 8시"), and one already past
          // would ring at once: stored when the box is left.
          if (e.target.value && isAndroid) void change(on, e.target.value);
        }}
        onBlur={() => {
          if (typed && typed !== time && !isAndroid) void change(on, typed);
          void saving.current.catch(() => undefined).then(() => setTyped(null));
        }}
        style={{ flex: "none", minWidth: 130 }}
      />
      {/* One line in every case, so nothing below it moves. */}
      <span className="faint small">{!isAndroid ? "PC는 앱이 켜져 있는 동안 알려요" : allowed ? "휴대폰 알림으로 알려요" : "휴대폰 설정에서 알림을 켜 주세요"}</span>
    </div>
  );
}

/** The subscriptions screen. No props. */
export default function Subscriptions() {
  const o = useLedgerOptions();
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
  const { rows, loading } = useRows("subscriptions", { order: [["active", "desc"], ["day", "asc"]] });
  const t = useToday();
  const [mFrom, mTo] = monthRange(parseYmd(t));
  // Payments from today on; 400 days so even a yearly one has its next date.
  const next = useLoad(() => schedule(t, addDays(t, 400)), [t], ["subscriptions"]);
  const month = useLoad(() => schedule(mFrom, mTo), [mFrom], ["subscriptions"]);
  // Expenses already recorded from a subscription this month (for the 기록됨 badge).
  const recorded = useRows("expenses", { filters: [{ col: "subscription_id", op: "notnull" }, { col: "purchased_at", op: ">=", value: mFrom }] });
  // Both lists are drawn once, whole: no "nothing yet" message first, and no
  // next payment day or 기록됨 mark that comes a moment later and moves the rows.
  const ready = !loading && !!next.data && !!month.data && !recorded.loading;
  const nextOf = (id: number) => next.data?.find((s) => s.subscription_id === id)?.date;
  // Same monthly equivalent as Rust's dashboard figure (queries.rs): yearly / 12, weekly * 52 / 12.
  const monthlyTotal = rows.filter((r) => r.active).reduce((s, r) => s + (r.cycle === "yearly" ? r.amount / 12 : r.cycle === "weekly" ? (r.amount * 52) / 12 : r.amount), 0);
  const isRecorded = (sid: number, date: string) => recorded.rows.some((e) => e.subscription_id === sid && (e.purchased_at ?? "").startsWith(date));

  // Payments being recorded: kept until the list shows the new expense (and so
  // hides the button), or a double tap would record it twice.
  const recording = useRef(new Set<string>());
  /** Copies one scheduled payment `s` into the expense list, tagged with its subscription_id. */
  const record = async (s: any) => {
    const key = `${s.subscription_id}|${s.date}`;
    if (recording.current.has(key)) return;
    recording.current.add(key);
    const r = await run(
      () => db.upsert("expenses", { name: s.name, amount: s.amount, purchased_at: s.date, item_id: s.item_id, location_id: s.location_id, status_id: firstLive(o.status), subscription_id: s.subscription_id, source: "subscription" }),
      "지출 내역에 기록했습니다",
    );
    if (r) await recorded.reload();
    recording.current.delete(key);
  };

  return (
    <div>
      {/* The add button sits at the right end of the total's row (the app header
          keeps the ledger-wide buttons, the same on every tab). */}
      <div className="row nowrap" style={{ marginBottom: 14 }}>
        <span className="muted">월 환산 합계 <b style={{ color: "var(--text)" }}>{loading ? "…" : won(monthlyTotal)}</b></span>
        <span className="spacer" />
        <button className="btn primary" onClick={() => setEdit({})}>
          <Icon svg={addIcon} /> 정기 결제 추가
        </button>
      </div>
      <RemindRow />
      <div className="grid2">
        <div>
          <div className="section-title">등록된 정기 결제</div>
          {ready && rows.length === 0 && <Empty action={<button className="btn primary" onClick={() => setEdit({})}>정기 결제 추가</button>}>매달 나가는 구독·통신비·보험료 등을 등록해 두세요</Empty>}
          {ready && rows.length > 0 && <div className="list">
            {rows.map((s) => {
              const n = nextOf(s.id);
              return (
                <div key={s.id} className="list-row click" {...pressable(() => setEdit(s))} style={{ opacity: s.active ? 1 : 0.5 }}>
                  <div className="grow">
                    <div className="row nowrap"><b className="ellipsis">{s.name}</b><OptionChip options={o.item} id={s.item_id} /></div>
                    <div className="faint small">{cycleText(s)}{n ? ` · 다음 결제 ${fmtDate(n)} (D-${daysUntil(n)})` : ""}</div>
                  </div>
                  <b>{won(s.amount)}</b>
                </div>
              );
            })}
          </div>}
        </div>
        <div>
          <div className="section-title">이번 달 결제 일정</div>
          {ready && (month.data ?? []).length === 0 && <Empty>이번 달 결제 일정이 없습니다</Empty>}
          {ready && (month.data ?? []).length > 0 && <div className="list">
            {(month.data ?? []).map((s, i) => {
              const done = isRecorded(s.subscription_id, s.date);
              const past = s.date <= t;
              // Upcoming payments dim their text only, so the button does not look disabled.
              const dim = { opacity: past ? 1 : 0.6 };
              return (
                <div key={i} className="list-row">
                  <span className="meta" style={{ width: 70, ...dim }}>{fmtDate(s.date)}</span>
                  <span className="grow ellipsis" style={dim}>{s.name}</span>
                  <span className="small" style={dim}>{won(s.amount)}</span>
                  {/* A shared minimum width keeps the amounts in one column. The mark is drawn over
                      the (then invisible) button, so a recorded row keeps its width and height. */}
                  <span style={{ minWidth: 88, flexShrink: 0, display: "grid", justifyItems: "end", alignItems: "center" }}>
                    <button className="btn sm" style={{ gridArea: "1 / 1", visibility: done ? "hidden" : undefined }} onClick={() => record(s)}>지출로 기록</button>
                    {done && <span className="badge ok" style={{ gridArea: "1 / 1" }}>기록됨</span>}
                  </span>
                </div>
              );
            })}
          </div>}
        </div>
      </div>
      {edit && <SubEditor row={edit} onClose={() => setEdit(null)} />}
    </div>
  );
}
