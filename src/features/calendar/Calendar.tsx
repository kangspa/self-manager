import { useMemo, useRef, useState } from "react";
import { richFirstLine } from "../../lib/rich";
import { api, db, Row } from "../../lib/api";
import { useMediaQuery, useOnce, useRows } from "../../lib/hooks";
import { isDay, isHm, useLinkQuery } from "../../lib/links";
import { addDays, daysBetween, eventLastDay, fmtDate, joinEvents, keepLength, monthSpan, overlaps, today } from "../../lib/date";
import { MonthGrid, PeriodNav, usePeriod, WeekColumns } from "../../components/Period";
import { scheduleReminder, cancelReminder } from "./reminders";
import { confirmDialog, Empty, Field, FootError, Modal, PageHeader, pressable, run, toast } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { ColorField } from "../../components/ColorField";
import { Icon } from "../../components/Icon";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import syncIcon from "@material-symbols/svg-400/rounded/sync.svg?raw";
import bellIcon from "@material-symbols/svg-400/rounded/notifications.svg?raw";

/**
 * 일정 page (route /calendar): events in a day, week or month view.
 *
 * Flow: usePeriod (components/Period) holds the view mode and the anchor day
 * -> useRows reads the events that can touch the visible range -> onDay picks
 * each day's events -> day list / week columns / month grid plus the selected
 * day's list. Clicking an event (or "+", or double-clicking a month cell)
 * opens EventEditor. "동기화" (header) runs the two-way Google Calendar sync in Rust.
 * A link.newEvent address (a memo that reads like an appointment) moves to
 * that day and opens EventEditor as a new event already filled in; link.event opens a stored one.
 *
 * Event times are local strings: "YYYY-MM-DDTHH:MM", or "YYYY-MM-DD" for
 * all-day events.
 */

/** Reminder choices: minutes before the start ("" = none). */
const REMIND: [string, string][] = [["", "알림 없음"], ["0", "정시"], ["5", "5분 전"], ["10", "10분 전"], ["30", "30분 전"], ["60", "1시간 전"], ["1440", "하루 전"]];

/** `t` in the shape of the all-day flag: a date, or a date + time (`time` for one that has none). */
const shaped = (t: string, allDay: boolean, time: string) => (allDay ? t.slice(0, 10) : t.length === 10 ? `${t}T${time}` : t);

/** The columns that say when an event is: written together or not at all. */
const TIME = ["all_day", "start_at", "end_at"];

/**
 * Add/edit dialog for one event (`ev` without id = new). A new start takes the end along; an
 * end before the start is not saved (such an event showed on no day at all), nor one without a start. Written on "저장"
 * (no autosave); saving also (re)schedules the Android reminder, deleting
 * cancels it. An event linked to Google Calendar is deleted there on the next sync.
 */
function EventEditor({ ev, onClose }: { ev: Partial<Row>; onClose: () => void }) {
  const [d, setD] = useState<Partial<Row>>({ all_day: 0, remind_minutes: 10, ...ev });
  const set = (k: string, v: unknown) => setD((x) => ({ ...x, [k]: v }));
  const allDay = !!d.all_day;
  const start = d.start_at ? shaped(d.start_at, allDay, "09:00") : "";
  const end = d.end_at ? shaped(d.end_at, allDay, "10:00") : "";
  const title = useRef<HTMLInputElement>(null);
  const startBox = useRef<HTMLInputElement>(null);
  // "저장" was pressed: from then on the message tells what is still missing.
  const [tried, setTried] = useState(false);
  // A year still being typed ("0002") is no day either.
  const noStart = start < "1000";
  const wrong = end && !noStart && end < start ? "종료가 시작보다 빠릅니다" : tried && !d.title?.trim() ? "제목을 적어 주세요" : tried && noStart ? "시작 날짜를 골라 주세요" : "";
  // The start and end as they stood when the start box was entered, if they fit together: the end follows
  // at that length through every step of typing. An end that does not fit was just set by hand: it stays.
  const pair = useRef<{ start: string; end: string } | null>(null);
  const inStart = useRef(false);
  const enterStart = () => {
    // The browser reports the focus again when the value is set from outside: not a new visit.
    if (inStart.current) return;
    inStart.current = true;
    pair.current = !noStart && end >= start ? { start, end } : null;
  };
  const setStart = (v: string) => {
    const real = v >= "1000"; // a year being typed passes through "0002": the end waits
    const p = pair.current;
    setD((x) => ({ ...x, start_at: v, ...(real && p ? { end_at: keepLength(shaped(p.start, allDay, "09:00"), shaped(p.end, allDay, "10:00"), v) } : {}) }));
  };
  const save = useOnce(async () => {
    const untitled = !d.title?.trim();
    if (untitled || noStart) {
      setTried(true);
      (untitled ? title : startBox).current?.focus();
      return;
    }
    if (wrong) return;
    // Leave out the columns this form must not write: timestamps and the Google sync bookkeeping.
    const { id, created_at, updated_at, gcal_id, gcal_etag, gcal_updated, ...rest } = d;
    const next: Record<string, unknown> = { ...rest, start_at: start, end_at: end || null };
    let saved: Row | null;
    if (!id) saved = await db.upsert("events", next);
    else {
      // Only what was changed here: a sync may have brought other values in since the dialog opened.
      const differs = (k: string) => (next[k] ?? null) !== (ev[k] ?? null);
      const cols = Object.keys(next).filter(differs);
      // The three time columns only make sense together (16:00 from the PC with an end of 15:30 from here).
      const changed = cols.some((k) => TIME.includes(k)) ? [...new Set([...cols, ...TIME])] : cols;
      saved = changed.length ? await db.upsert("events", { id, ...Object.fromEntries(changed.map((k) => [k, next[k]])) }) : await db.get("events", id);
      if (!saved) return toast("일정이 지워져 저장하지 못했습니다", "error");
    }
    onClose();
    // Not waited for: on Android it can ask for the notification permission. It never throws.
    void scheduleReminder(saved);
  });
  return (
    <Modal
      open
      form
      onClose={onClose}
      title={ev.id ? "일정 수정" : "새 일정"}
      footer={
        <>
          {ev.id && (
            <button className="btn danger" onClick={async () => { if (await confirmDialog("일정을 삭제할까요?" + (ev.gcal_id ? "\n구글 캘린더에서도 다음 동기화 때 삭제됩니다." : ""), true)) { await cancelReminder(ev.id!); await api.eventDelete(ev.id!); onClose(); } }}>삭제</button>
          )}
          <FootError>{wrong}</FootError>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={save}>저장</button>
        </>
      }
    >
      {/* An event opened to be read must not bring up a phone's keyboard, which would push the sheet up. */}
      <Field label="제목"><input ref={title} value={d.title ?? ""} onChange={(e) => set("title", e.target.value)} autoFocus={!ev.id || matchMedia("(pointer: fine)").matches} /></Field>
      <label className="row" style={{ marginBottom: 10 }}><input type="checkbox" checked={allDay} onChange={(e) => set("all_day", e.target.checked ? 1 : 0)} /> 종일</label>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="시작">
          <input type={allDay ? "date" : "datetime-local"} ref={startBox} value={start} onFocus={enterStart} onBlur={() => { inStart.current = false; }} aria-invalid={tried && noStart} onChange={(e) => setStart(e.target.value)} />
        </Field>
        <Field label="종료">
          <input type={allDay ? "date" : "datetime-local"} value={end} aria-invalid={!!end && end < start} onChange={(e) => set("end_at", e.target.value)} />
        </Field>
        <Field label="알림">
          <select value={d.remind_minutes ?? ""} onChange={(e) => set("remind_minutes", e.target.value === "" ? null : Number(e.target.value))}>
            {REMIND.map(([v, l]) => <option key={v} value={v}>{l}</option>)}
          </select>
        </Field>
        <Field label="장소"><input value={d.location ?? ""} onChange={(e) => set("location", e.target.value)} /></Field>
      </div>
      {/* Not a <Field> (a <label>): a press on its caption would press the first colour. */}
      <div className="field">
        <span className="field-label">색</span>
        <ColorField value={d.color} onChange={(c) => set("color", c)} none="var(--accent)" />
      </div>
      <Field label="설명"><RichText value={d.description ?? ""} onChange={(v) => set("description", v)} owner={ev.id ? { table: "events", id: ev.id } : undefined} /></Field>
      {ev.gcal_id && <div className="faint small">구글 캘린더와 연결된 일정</div>}
    </Modal>
  );
}

/** "09:00~10:00" / "종일" / multi-day ranges, as seen from day `d`. */
function timeText(e: Row, d: string) {
  if (e.all_day) return "종일";
  const s = e.start_at.slice(0, 10), en = eventLastDay(e);
  const st = s === d ? e.start_at.slice(11, 16) : "…";
  const et = e.end_at ? (en === d ? e.end_at.slice(11, 16) : "…") : "";
  return et ? `${st}~${et}` : st;
}

/** The event list of one day (day view, and under the month grid). */
function EventRows({ events, day, onOpen }: { events: Row[]; day: string; onOpen: (e: Row) => void }) {
  if (events.length === 0) return <Empty>일정이 없습니다</Empty>;
  return (
    <div className="list">
      {events.map((e) => (
        <div key={e.id} className="list-row click" {...pressable(() => onOpen(e))}>
          <span className="dot" style={{ ["--c" as any]: e.color || "var(--accent)" }} />
          <span className="meta" style={{ width: 96 }}>{timeText(e, day)}</span>
          <div className="grow">
            <b>{e.title}</b>
            {e.location && <span className="faint small"> · {e.location}</span>}
            {e.description && <div className="faint small ellipsis">{richFirstLine(e.description)}</div>}
          </div>
          {e.remind_minutes != null && <Icon svg={bellIcon} size={16} label="알림" className="faint" />}
          {e.gcal_id && <span className="badge">Google</span>}
        </div>
      ))}
    </div>
  );
}

/** All-day events first, then by start. */
const EVENT_ORDER: [string, "asc" | "desc"][] = [["all_day", "desc"], ["start_at", "asc"]];

/** The calendar page. No props. */
export default function Calendar() {
  const p = usePeriod("calendar", "month");
  // Phone layout (styles.css switches at 760px).
  const narrow = useMediaQuery("(max-width: 760px)");
  // The day picked in the month grid (its events list below the grid).
  const [sel, setSel] = useState(today());
  const [edit, setEditState] = useState<Partial<Row> | null>(null);
  // Counts editor openings: each new event gets a fresh EventEditor (never an earlier draft).
  const [opened, setOpened] = useState(0);
  const setEdit = (e: Partial<Row> | null) => {
    if (e) setOpened((n) => n + 1);
    setEditState(e);
  };
  // The month view shows whole weeks (see monthSpan in lib/date).
  const [from, to] = p.mode === "month" ? monthSpan(p.anchor) : p.range;
  // Two queries: the events that start in the range or shortly before it, and the
  // older ones still running in it. (`${to}T99` sorts after any time on the last day.)
  const since = addDays(from, -40);
  const near = useRows("events", { filters: [{ col: "start_at", op: "<=", value: `${to}T99` }, { col: "start_at", op: ">=", value: since }], order: EVENT_ORDER, limit: 5000 });
  const older = useRows("events", { filters: [{ col: "start_at", op: "<", value: since }, { col: "end_at", op: ">=", value: from }], order: EVENT_ORDER, limit: 5000 });
  const fresh = near.fresh && older.fresh;
  // In EVENT_ORDER as a whole: every day lists its all-day events first.
  const rows = useMemo(() => joinEvents(older.rows, near.rows).sort((a, b) => (b.all_day ?? 0) - (a.all_day ?? 0) || (a.start_at < b.start_at ? -1 : a.start_at > b.start_at ? 1 : 0)), [older.rows, near.rows]);
  // The period drawn: the previous one stays (not usable) until the events of a new
  // one are read. Drawn empty first, the weeks and lists would shrink and grow back.
  const drawn = useRef<{ mode: typeof p.mode; anchor: string; from: string; to: string; rows: Row[] } | null>(null);
  if (fresh) drawn.current = { mode: p.mode, anchor: p.anchor, from, to, rows };
  const v = drawn.current;
  const onDay = (d: string) => (v?.rows ?? []).filter((e) => overlaps(e.start_at, eventLastDay(e), d, d));
  const newAt = (d: string) => setEdit({ start_at: `${d}T09:00`, end_at: `${d}T10:00` });
  // The day "일정 추가" (header) uses: the picked day in month view, else the shown day/week.
  const focus = p.mode === "month" ? sel : p.anchor;
  // link.event: show its day and open it. link.newEvent: show that day and open a new, unsaved event
  // filled from the link (closing the editor without 저장 leaves nothing behind).
  useLinkQuery("/calendar", (q) => {
    const id = Number(q.get("open"));
    if (id) {
      void run(async () => {
        const e = await db.get("events", id);
        if (!e) throw new Error("일정을 찾을 수 없습니다 (지워졌을 수 있습니다)");
        p.setAnchor(e.start_at.slice(0, 10));
        setSel(e.start_at.slice(0, 10));
        setEdit(e);
      });
      return;
    }
    if (q.get("new") !== "1") return false;
    const date = q.get("date");
    if (!isDay(date)) return;
    const start = q.get("start"), end = q.get("end"), until = q.get("until");
    const timed = isHm(start);
    p.setAnchor(date);
    setSel(date);
    // Timed: the end on `until` when given (an end past midnight, "23:00~01:00"), else on
    // `date`; kept only when after the start. All-day: `until` is the last day.
    const endDay = isDay(until) && until > date ? until : null;
    const startAt = timed ? `${date}T${start}` : date;
    const endAt = timed && isHm(end) ? `${endDay ?? date}T${end}` : null;
    setEdit({
      title: q.get("title") ?? "",
      all_day: timed ? 0 : 1,
      start_at: startAt,
      end_at: timed ? (endAt && endAt > startAt ? endAt : null) : endDay,
    });
  });

  return (
    <div>
      <PageHeader
        title="일정"
        icon={<Icon svg={calendarIcon} />}
        actions={
          <>
            <button className="btn" aria-label="구글 캘린더 동기화" title="구글 캘린더 동기화" onClick={async () => { const r = await run(() => api.gcalSync()); if (r) toast(`구글 캘린더 동기화 완료: 보냄 ${r.pushed} · 받음 ${r.pulled} · 삭제 ${r.deleted}`, "ok"); if (r?.failed.length) toast(`구글 캘린더가 받아 주지 않은 일정: ${r.failed.join(", ")}`, "error"); }}><Icon svg={syncIcon} /> <span className="btn-label">동기화</span></button>
            <button className="btn primary" aria-label="일정 추가" title="일정 추가" onClick={() => newAt(focus)}><Icon svg={addIcon} /> <span className="btn-label">일정 추가</span></button>
          </>
        }
      />
      <PeriodNav p={p} />
      <div inert={!fresh}>
        {v?.mode === "day" && <EventRows events={onDay(v.anchor)} day={v.anchor} onOpen={setEdit} />}
        {v?.mode === "week" && (
          <WeekColumns
            days={daysBetween(v.from, v.to)}
            onPick={p.openDay}
            action={(d) => <button className="icon-btn" aria-label="일정 추가" title="일정 추가" onClick={() => newAt(d)}><Icon svg={addIcon} size={20} /></button>}
            render={(d) =>
              onDay(d).map((e) => (
                <div key={e.id} className="cal-ev click" style={{ ["--c" as any]: e.color || undefined, whiteSpace: "normal" }} {...pressable(() => setEdit(e))}>
                  <span className="faint">{timeText(e, d)}</span> {e.title}
                </div>
              ))
            }
          />
        )}
        {v?.mode === "month" && (
          <>
            <MonthGrid
              anchor={v.anchor}
              selected={sel}
              onPick={setSel}
              onDouble={newAt}
              render={(d) => {
                const evs = onDay(d);
                return (
                  <>
                    {/* At most three events per cell, then "+N"; the time shows only on the start day.
                        A chip opens its event with a mouse; on a phone the cell is too small to aim
                        at a chip, so a tap anywhere picks the day (its list below opens events).
                        The chips are not Tab stops: the cell is the button, the list has them. */}
                    {evs.slice(0, 3).map((e) => (
                      <div key={e.id} className="cal-ev" style={{ ["--c" as any]: e.color || undefined }} onClick={narrow ? undefined : (x) => { x.stopPropagation(); setEdit(e); }}>
                        {!e.all_day && e.start_at.slice(0, 10) === d && <span className="cal-ev-time">{e.start_at.slice(11, 16)} </span>}{e.title}
                      </div>
                    ))}
                    {evs.length > 3 && <span className="cal-more">+{evs.length - 3}</span>}
                  </>
                );
              }}
            />
            <div className="section">
              <div className="section-title">
                {fmtDate(sel)} 일정
                <span className="row">
                  <button className="btn sm" onClick={() => p.openDay(sel)}>이 날 보기</button>
                  <button className="btn sm" onClick={() => newAt(sel)}><Icon svg={addIcon} /> 추가</button>
                </span>
              </div>
              {/* .cal-day-list: keeps some height, so picking a day with fewer events does not scroll the page. */}
              <div className="cal-day-list">
                <EventRows events={onDay(sel)} day={sel} onOpen={setEdit} />
              </div>
            </div>
          </>
        )}
      </div>
      {edit && <EventEditor key={edit.id ?? `new-${opened}`} ev={edit} onClose={() => setEdit(null)} />}
    </div>
  );
}
