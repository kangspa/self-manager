import { useEffect, useMemo, useRef, useState } from "react";
import { db, Row } from "../../lib/api";
import { useUnsaved } from "../../lib/unsaved";
import { userWrite } from "../../lib/failedWrites";
import { useRows } from "../../lib/hooks";
import { daysBetween, fmtDate, monthSpan, parseYmd, today, WEEKDAYS } from "../../lib/date";
import { MonthGrid, PeriodNav, usePeriod } from "../../components/Period";
import { confirmDialog, Empty, Field, Modal, PageHeader, pressable, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import scheduleIcon from "@material-symbols/svg-400/rounded/schedule.svg?raw";
import settingsIcon from "@material-symbols/svg-400/rounded/settings.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import { bookingAt, endFromInput, endToInput, overlapsSlot, rangeText, runsOf, Slot, slotsOf, toHm, toMin, TtConfig, unitLabel, UNITS, useTimetableConfig } from "./slots";

/**
 * 타임테이블 page (route /timetable): book fixed time slots per day (e.g.
 * lessons), each booking with a memo. The slot model lives in slots.ts.
 *
 * Views (usePeriod, components/Period):
 *   day   -> DayView: every slot; pick free ones -> BookingModal (new); click a booking -> BookingModal (edit)
 *   week  -> WeekGrid: a slot x day grid of booked/free; a click opens that day
 *   month -> MonthGrid: free slot count per day ("빈 N타임" / "마감")
 * "설정" (header) -> SetupModal (slot length, day start/end), synced via app_settings.
 * Saving checks for overlaps against the database, not the possibly stale list.
 */

/** A new booking (chosen slot runs of a day) or an existing one being edited. */
type Draft = { kind: "new"; date: string; runs: Slot[] } | { kind: "edit"; row: Row };

/** An end time for display: "24:00" reads as "자정" (midnight). */
const endLabel = (t: string) => (t === "24:00" ? "자정" : t);

/** The timetable page. No props; holds the period, the config and the open dialog. */
export default function Timetable() {
  const p = usePeriod("timetable", "day");
  const { config, save, loading: configLoading } = useTimetableConfig();
  const [setup, setSetup] = useState(false);
  const [draft, setDraft] = useState<Draft | null>(null);
  // Month view: every day of its weeks, so the edge days get counts too.
  const [from, to] = p.mode === "month" ? monthSpan(p.anchor) : p.range;
  const { rows, loading, fresh } = useRows("bookings", { filters: [{ col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: [["date", "asc"], ["start_time", "asc"]], limit: 5000 });
  // The period drawn: the previous one stays (not usable) until the bookings of a new
  // one are read. Drawn as all free first, its rows would grow a moment later.
  const drawn = useRef<{ mode: typeof p.mode; anchor: string; from: string; to: string; rows: Row[] } | null>(null);
  if (fresh || (!loading && !drawn.current)) drawn.current = { mode: p.mode, anchor: p.anchor, from, to, rows };
  // Nothing until the hours are known too: the default ones have another number of rows.
  const v = configLoading ? null : drawn.current;
  const shown = v?.rows;
  // useMemo = recompute only when the listed values change (config is a new object each render).
  const slots = useMemo(() => slotsOf(config), [config.unit, config.start, config.end]);
  // Bookings grouped by day: { "YYYY-MM-DD": [rows...] }.
  const byDay = useMemo(() => {
    const m: Record<string, Row[]> = {};
    for (const r of shown ?? []) (m[r.date] ??= []).push(r);
    return m;
  }, [shown]);
  const freeCount = (d: string) => slots.filter((s) => !bookingAt(byDay[d] ?? [], s)).length;

  return (
    <div>
      <PageHeader
        title="타임테이블"
        icon={<Icon svg={scheduleIcon} />}
        sub={configLoading ? "" : `${unitLabel(config.unit)} 단위 · ${config.start} ~ ${endLabel(config.end)} · 하루 ${slots.length}타임`}
        actions={<button className="btn" aria-label="타임테이블 설정" title="타임테이블 설정" onClick={() => setSetup(true)}><Icon svg={settingsIcon} /> <span className="btn-label">설정</span></button>}
      />
      <PeriodNav p={p} />
      <div inert={!fresh}>
        {/* key: another day starts with nothing picked. */}
        {v?.mode === "day" && <DayView key={v.anchor} slots={slots} list={byDay[v.anchor] ?? []} onNew={(runs) => setDraft({ kind: "new", date: v.anchor, runs })} onOpen={(row) => setDraft({ kind: "edit", row })} />}
        {v?.mode === "week" && <WeekGrid days={daysBetween(v.from, v.to)} slots={slots} byDay={byDay} onPick={p.openDay} />}
        {v?.mode === "month" && (
          <>
            <MonthGrid
              anchor={v.anchor}
              onPick={p.openDay}
              render={(d) => {
                // A past day only matters for what was booked on it.
                if (!slots.length || (d < today() && !byDay[d]?.length)) return null;
                const free = freeCount(d);
                const used = slots.length - free;
                return free === 0 ? <span className="tt-day full">마감</span> : <FreeChip kind={used ? "some" : "open"} n={free} />;
              }}
            />
            {/* Each sample stays with its text when the line wraps. */}
            <div className="row small muted" style={{ marginTop: 8, columnGap: 14 }}>
              <span className="label-pair"><span className="tt-day full">마감</span><span>더 넣을 수 없는 날</span></span>
              <span className="label-pair"><FreeChip kind="some" n="N" /><span>예약이 있고 빈 타임도 있는 날</span></span>
              <span className="label-pair"><FreeChip kind="open" n="N" /><span>예약이 없는 날</span></span>
            </div>
          </>
        )}
      </div>
      {setup && !configLoading && <SetupModal config={config} onSave={save} onClose={() => setSetup(false)} />}
      {draft && <BookingModal draft={draft} onClose={() => setDraft(null)} />}
    </div>
  );
}

/**
 * A month cell's "빈 N타임" chip (`some` = booked too, `open` = nothing booked).
 * A phone's cell is too narrow for the words: it shows only the number there,
 * and the words stay for screen readers (styles.css .tt-long).
 */
function FreeChip({ kind, n }: { kind: "some" | "open"; n: number | string }) {
  return (
    <span className={`tt-day ${kind}`} title={`빈 ${n}타임`}>
      <span className="tt-long">빈 </span>
      {n}
      <span className="tt-long">타임</span>
    </span>
  );
}

/** One day: every slot with its booking memo; free slots can be picked (several at once). */
function DayView({ slots, list, onNew, onOpen }: { slots: Slot[]; list: Row[]; onNew: (runs: Slot[]) => void; onOpen: (r: Row) => void }) {
  // Picked free slots, by start minute.
  const [sel, setSel] = useState<number[]>([]);
  useUnsaved(sel.length > 0);
  // A slot that got booked meanwhile (another device, a sync) leaves the selection.
  useEffect(
    () =>
      setSel((v) =>
        v.filter((s) => {
          const slot = slots.find((x) => x.start === s);
          return !!slot && !bookingAt(list, slot);
        }),
      ),
    [list, slots],
  );
  const toggle = (s: number) => setSel((v) => (v.includes(s) ? v.filter((x) => x !== s) : [...v, s]));
  const free = slots.filter((s) => !bookingAt(list, s)).length;
  // Bookings no slot shows (the hours or the unit changed since): listed apart, never hidden.
  // firstSlot: booking id -> start of the first slot it touches.
  const firstSlot = new Map<number, number>();
  for (const b of list) {
    const s = slots.find((x) => bookingAt([b], x));
    if (s) firstSlot.set(b.id, s.start);
  }
  const outside = list.filter((b) => !firstSlot.has(b.id));
  const runs = runsOf(sel, slots);
  // This early return is placed after all hooks above, as React requires.
  if (!slots.length) return <Empty>설정에서 시작·종료 시각을 정해 주세요</Empty>;
  return (
    <div>
      <div className="row small muted" style={{ marginBottom: 8 }}>
        {/* One span, so the "·" has a plain space on each side (not the row gap on one side). */}
        <span className="tabnum">예약 <b style={{ color: "var(--text)" }}>{slots.length - free}</b>타임 · 빈 타임 <b style={{ color: "var(--ok)" }}>{free}</b></span>
        <span className="spacer" />
        <span className="faint">빈 타임을 눌러 여러 개 고른 뒤 예약을 추가하세요</span>
      </div>
      <div className="tt-day-list">
        {slots.map((s) => {
          const b = bookingAt(list, s);
          if (b) {
            // Every booking is shown once, in the first slot it touches; a slot
            // can hold several (bookings made with another unit or hours).
            const here = list.filter((x) => firstSlot.get(x.id) === s.start);
            return (
              <div key={s.start} className={`tt-row booked ${here.length ? "first" : "cont"}`} onClick={() => onOpen(here[0] ?? b)}>
                <span className="tt-time">{toHm(s.start)}</span>
                <div className="tt-cell tt-cell-list">
                  {here.length ? (
                    here.map((x) => (
                      <div key={x.id} className="tt-entry" {...pressable((e) => (e.stopPropagation(), onOpen(x)))}>
                        <span className="tt-range">{x.start_time}~{endLabel(x.end_time)}</span>
                        <span className="tt-memo">{x.memo || <span className="faint">(메모 없음)</span>}</span>
                      </div>
                    ))
                  ) : (
                    <span className="faint small">〃</span>
                  )}
                </div>
              </div>
            );
          }
          const on = sel.includes(s.start);
          return (
            // pressable gives the Tab stop and Enter / Space; the role is then a checkbox.
            <div key={s.start} className={`tt-row free ${on ? "on" : ""}`} {...pressable(() => toggle(s.start))} role="checkbox" aria-checked={on}>
              <span className="tt-time">{toHm(s.start)}</span>
              <div className="tt-cell">
                <span className="tt-check">{on && <Icon svg={checkIcon} size={14} />}</span>
                <span className="faint small">비어 있음</span>
              </div>
            </div>
          );
        })}
      </div>
      {outside.length > 0 && (
        <div className="notice" style={{ marginTop: 10 }}>
          설정한 시간 밖의 예약
          {outside.map((b) => (
            <div key={b.id} className="click" style={{ padding: "4px 0" }} {...pressable(() => onOpen(b))}>
              <b>{b.start_time}~{endLabel(b.end_time)}</b> {b.memo}
            </div>
          ))}
        </div>
      )}
      {/* Bottom bar: the picked slots as merged ranges, clear, and "예약 추가". Always there,
          so picking the first slot (or clearing) does not change the page's height. */}
      <div className="tt-bar">
        <span className="ellipsis grow">
          {sel.length > 0 ? (
            <><b>{sel.length}타임</b> <span className="muted">{runs.map(rangeText).join(", ")}</span></>
          ) : (
            <span className="muted">고른 타임 없음</span>
          )}
        </span>
        <button className="btn sm" disabled={!sel.length} onClick={() => setSel([])}>선택 해제</button>
        <button className="btn sm primary" disabled={!sel.length} onClick={() => onNew(runs)}>예약 추가</button>
      </div>
    </div>
  );
}

/** A week: booked and free slots only (no memos); clicking a column or cell opens that day. */
function WeekGrid({ days, slots, byDay, onPick }: { days: string[]; slots: Slot[]; byDay: Record<string, Row[]>; onPick: (d: string) => void }) {
  const t = today();
  if (!slots.length) return <Empty>설정에서 시작·종료 시각을 정해 주세요</Empty>;
  return (
    <div className="tt-week-wrap">
      <table className="tt-week">
        <thead>
          <tr>
            <th />
            {days.map((d) => {
              const dd = parseYmd(d);
              const w = dd.getDay();
              return (
                // The button is the keyboard way in (Enter opens the day); its click
                // bubbles to the th, which also takes mouse clicks around it.
                <th key={d} className={`click ${d === t ? "today" : ""} ${w === 0 ? "sun" : w === 6 ? "sat" : ""}`} onClick={() => onPick(d)}>
                  <button type="button" className="link-btn" title={`${fmtDate(d)} 하루 보기`}>
                    {dd.getMonth() + 1}/{dd.getDate()} {WEEKDAYS[w]}
                  </button>
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {slots.map((s) => (
            <tr key={s.start}>
              <td className="tt-time">{toHm(s.start)}</td>
              {days.map((d) => {
                const on = !!bookingAt(byDay[d] ?? [], s);
                return <td key={d} className={`tt-cellw ${on ? "on" : ""}`} title={`${fmtDate(d)} ${rangeText(s)} · ${on ? "예약" : "빈 타임"}`} onClick={() => onPick(d)} />;
              })}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="row small muted" style={{ marginTop: 8 }}>
        <span className="tt-swatch on" /> 예약 <span className="tt-swatch" /> 빈 타임
      </div>
    </div>
  );
}

/**
 * "타임테이블 설정": slot length and the day's start/end, with a live slot count.
 * Existing bookings are not changed; ones that no longer line up show in
 * DayView's "설정한 시간 밖의 예약" box.
 */
function SetupModal({ config, onSave, onClose }: { config: TtConfig; onSave: (c: TtConfig) => Promise<unknown>; onClose: () => void }) {
  const [unit, setUnit] = useState(config.unit);
  const [start, setStart] = useState(config.start);
  // A time input can't hold 24:00: midnight is shown (and picked) as 00:00.
  const [end, setEnd] = useState(endToInput(config.end));
  const endN = endFromInput(end);
  const ok = !!start && !!end && toMin(start) < toMin(endN);
  const count = ok ? slotsOf({ unit, start, end: endN }).length : 0;
  // Keep a saved unit that is not in UNITS (e.g. set on another version) selectable.
  const units = UNITS.includes(unit) ? UNITS : [...UNITS, unit].sort((a, b) => a - b);
  return (
    <Modal
      open
      form
      onClose={onClose}
      title="타임테이블 설정"
      footer={
        <>
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" disabled={!ok} onClick={async () => (await onSave({ unit, start, end: endN }), onClose())}>저장</button>
        </>
      }
    >
      <Field label="시간 단위" hint="한 타임의 길이입니다">
        <select value={unit} onChange={(e) => setUnit(Number(e.target.value))}>
          {units.map((u) => <option key={u} value={u}>{unitLabel(u)}</option>)}
        </select>
      </Field>
      <div className="grid2" style={{ gap: "0 14px" }}>
        <Field label="시작 시각">
          <input type="time" value={start} onChange={(e) => setStart(e.target.value)} />
        </Field>
        <Field label="종료 시각" hint="00:00이면 자정까지">
          <input type="time" value={end} onChange={(e) => setEnd(e.target.value)} />
        </Field>
      </div>
      <div className={ok ? "muted small" : "small"} style={ok ? undefined : { color: "var(--danger)" }}>
        {ok ? `매일 ${start} ~ ${endLabel(endN)}, ${unitLabel(unit)}씩 ${count}타임` : "종료 시각은 시작 시각보다 늦어야 합니다"}
      </div>
      <div className="faint small" style={{ marginTop: 6 }}>바꿔도 이미 넣은 예약은 그대로 남습니다.</div>
    </Modal>
  );
}

/**
 * Overlap with another booking of that day (the list is read fresh, so other devices' bookings count).
 * Returns the first clashing booking, or undefined. `except` = the booking being edited.
 */
/** The message when a save would overlap booking `hit`. */
const bookedMsg = (hit: Row) => `${hit.start_time}~${endLabel(hit.end_time)}에 이미 예약이 있습니다`;

async function clash(date: string, ranges: Slot[], except?: number) {
  const others = (await db.list("bookings", { filters: [{ col: "date", op: "=", value: date }], limit: 1000 })).filter((b) => b.id !== except);
  return others.find((b) => ranges.some((r) => overlapsSlot(b, r)));
}

/**
 * Add or edit a booking. New: the picked runs are fixed (shown, not editable)
 * and each run is saved as its own row with the same memo, in one db.bulk call.
 * Edit: date, start and end can be changed; only what was changed is written. Both refuse to save over another
 * booking (see clash).
 */
function BookingModal({ draft, onClose }: { draft: Draft; onClose: () => void }) {
  const row = draft.kind === "edit" ? draft.row : null;
  const [memo, setMemo] = useState<string>(row?.memo ?? "");
  const [date, setDate] = useState<string>(row?.date ?? (draft.kind === "new" ? draft.date : today()));
  const [start, setStart] = useState<string>(row?.start_time ?? "");
  // Same midnight rule as SetupModal: the time input shows "24:00" as "00:00".
  const [end, setEnd] = useState<string>(endToInput(row?.end_time ?? ""));
  const [busy, setBusy] = useState(false);
  const endN = endFromInput(end);

  // A booking whose check could not read is not stored either.
  const free = (...a: Parameters<typeof clash>) => userWrite("booking:" + (draft.kind === "new" ? JSON.stringify([draft.date, draft.runs]) : draft.row.id), () => clash(...a));
  const save = async () => {
    setBusy(true);
    try {
      if (draft.kind === "new") {
        const hit = await free(draft.date, draft.runs);
        if (hit) return toast(bookedMsg(hit), "error");
        await db.bulk(draft.runs.map((r) => ({ table: "bookings" as const, row: { date: draft.date, start_time: toHm(r.start), end_time: toHm(r.end), memo } })));
      } else {
        // Only what was changed here: a sync may have moved the booking since the dialog opened.
        // Day, start and end go together, as only the three as a whole were checked.
        const moved = date !== row!.date || start !== row!.start_time || endN !== row!.end_time;
        const changed: Record<string, unknown> = memo !== (row!.memo ?? "") ? { memo } : {};
        if (moved) {
          if (!date || !start || !end || toMin(start) >= toMin(endN)) return toast("종료 시각은 시작 시각보다 늦어야 합니다", "error");
          const hit = await free(date, [{ start: toMin(start), end: toMin(endN) }], row!.id);
          if (hit) return toast(bookedMsg(hit), "error");
          Object.assign(changed, { date, start_time: start, end_time: endN });
        }
        const saved: Row | null = Object.keys(changed).length ? await db.upsert("bookings", { id: row!.id, ...changed }) : await db.get("bookings", row!.id);
        if (!saved) return toast("예약이 지워져 저장하지 못했습니다", "error");
      }
      onClose();
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open
      form
      onClose={onClose}
      title={draft.kind === "new" ? "예약 추가" : "예약"}
      footer={
        <>
          {row && (
            <button className="btn danger" onClick={async () => (await confirmDialog("이 예약을 삭제할까요?", true)) && (await db.remove("bookings", row.id), onClose())}>삭제</button>
          )}
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" disabled={busy} onClick={save}>{draft.kind === "new" ? "추가" : "저장"}</button>
        </>
      }
    >
      {draft.kind === "new" ? (
        <div className="notice" style={{ marginBottom: 12 }}>
          <b>{fmtDate(draft.date)}</b> · {draft.runs.map(rangeText).join(", ")}
          {draft.runs.length > 1 && <div className="faint small">떨어진 시간대는 같은 메모로 따로 저장됩니다</div>}
        </div>
      ) : (
        <div className="grid3" style={{ gap: "0 12px" }}>
          <Field label="날짜"><input type="date" value={date} onChange={(e) => e.target.value && setDate(e.target.value)} /></Field>
          <Field label="시작"><input type="time" value={start} onChange={(e) => setStart(e.target.value)} /></Field>
          <Field label="종료"><input type="time" value={end} onChange={(e) => setEnd(e.target.value)} /></Field>
        </div>
      )}
      {/* A booking opened to be read must not bring up a phone's keyboard, which would push the sheet up. */}
      <Field label="메모">
        <textarea rows={4} value={memo} onChange={(e) => setMemo(e.target.value)} placeholder="누구와 어떤 일을 하는지 (예: 김OO 학생 수학 과외)" autoFocus={!row || matchMedia("(pointer: fine)").matches} />
      </Field>
    </Modal>
  );
}
