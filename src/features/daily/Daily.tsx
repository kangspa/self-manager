import { useRef, useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { richPlain } from "../../lib/rich";
import { Link } from "react-router-dom";
import { api, Row } from "../../lib/api";
import { useLoad, useMediaQuery, useRows, useToday } from "../../lib/hooks";
import { daysBetween, fmtDate, monthRange, parseYmd, today, ViewMode, WEEKDAYS, weekHead, weekRange } from "../../lib/date";
import { useWeekStart } from "../../lib/weekStart";
import { Empty, PageHeader, pressable, run } from "../../components/ui";
import { Period, PeriodNav } from "../../components/Period";
import { DailyIcon } from "../../components/icons";
import { DayModal, EMPTY_DAY, noteAt, NoteAt, PresetButton, PresetChip, toggleCheck } from "./DayModal";
import { Icon } from "../../components/Icon";
import noteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import tuneIcon from "@material-symbols/svg-400/rounded/tune.svg?raw";

/**
 * The daily-routine page (일일 관리, route "/daily"): a week or month calendar
 * of the items set up in 설정 (presets such as 운동, 독서). Each day shows the
 * items done (logged), the items planned for it by the repeat rules but not
 * done yet (faded), and memos. Clicking a day opens DayModal to record it (a memo: to change it);
 * today's items stand above the calendar as buttons, ticked in one press.
 * Which items are planned on which day is computed in Rust (api.dailyView).
 *
 * Used by: app/App.tsx (route). The home "일일 관리" widget shows the same data.
 */

/**
 * Today's items (planned, or already done) as buttons: a check item is ticked in one press, a memo
 * item opens its note in the day's dialog, "더 기록" the dialog alone (`onOpen`). Whatever period is shown below, this is today (`t`).
 */
function Today({ t, presets, onOpen }: { t: string; presets: Row[]; onOpen: (note?: NoteAt) => void }) {
  const { data } = useLoad(() => api.dailyView(t, t), [t], ["daily_logs", "daily_rules", "daily_presets"]);
  // Items unticked here stay (an unplanned one would vanish and pull the next button under the pointer).
  const kept = useRef(new Set<number>());
  if (!data) return null;
  const day = data[t] ?? EMPTY_DAY;
  const done = new Set(day.logs.map((l) => l.preset_id));
  const shown = presets.filter((p) => day.planned.includes(p.id) || done.has(p.id) || kept.current.has(p.id));
  const press = (p: Row) => {
    if (p.kind === "memo") return onOpen(noteAt(day, p.id));
    kept.current.add(p.id);
    void run(() => toggleCheck(t, p.id, day.logs));
  };
  return (
    <section className="card daily-today" aria-label="오늘 할 일">
      <div className="section-title">
        <span>오늘 <span className="muted small">{fmtDate(t)}</span></span>
        <button className="btn sm" onClick={() => onOpen()}>더 기록</button>
      </div>
      {shown.length === 0 ? (
        <span className="faint small">오늘 하기로 정한 항목이 없습니다. "더 기록"에서 다른 항목을 고를 수 있습니다.</span>
      ) : (
        <div className="preset-pick">
          {shown.map((p) => <PresetButton key={p.id} p={p} done={done.has(p.id)} planned={day.planned.includes(p.id)} onClick={() => press(p)} />)}
        </div>
      )}
    </section>
  );
}

/** Stands for a deleted item: its records show as "메모" (its delete question says so). */
const GONE = { label: "메모", color: null, emoji: null } as unknown as Row;

/** The page. `anchor` is any day of the shown week/month; `open` = the day whose dialog is open, and the note to open in it. */
export default function Daily() {
  // Re-render when the first-day-of-week setting changes.
  useWeekStart();
  const [mode, setMode] = useChoice("daily.mode", ["week", "month"] as const, "week");
  const [anchor, setAnchor] = useState(today());
  const [open, setOpen] = useState<{ date: string; note?: NoteAt } | null>(null);
  // Phone layout (styles.css switches at 760px).
  const narrow = useMediaQuery("(max-width: 760px)");
  // Hidden items too: what was recorded for them still shows. Only the active ones can be picked.
  const presets = useRows("daily_presets", { order: [["sort", "asc"], ["id", "asc"]] });
  const active = presets.rows.filter((p) => !p.archived);
  // The days drawn: the week, or the month padded out to whole weeks.
  const [from, to] = mode === "week" ? weekRange(anchor) : (() => { const [a, b] = monthRange(parseYmd(anchor)); return [weekRange(a)[0], weekRange(b)[1]] as const; })();
  // The result carries its own period, and the grid draws that one: the previous week or
  // month stays (not usable) until the new one is read, instead of boxes that empty and refill.
  const { data } = useLoad(() => api.dailyView(from, to).then((days) => ({ mode, anchor, from, to, days })), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  // The chips need the items as well.
  const v = presets.loading ? null : data;
  const days = v ? daysBetween(v.from, v.to) : [];
  const pmap = new Map(presets.rows.map((p) => [p.id, p]));
  const t = useToday();
  // The shared period bar (as in 일정, 타임테이블, 업무). The mode stays in the
  // "daily.mode" preference this page has always used (the home widget sets it too).
  const period: Period = {
    mode,
    setMode: (m: ViewMode) => setMode(m === "month" ? "month" : "week"),
    anchor,
    setAnchor,
    openDay: (date) => setOpen({ date }),
    range: [from, to] as const,
  };
  const a = parseYmd(v?.anchor ?? anchor);

  // One day box. `compact` (month view): just the date, icon-only chips and a
  // memo count; days of the neighbouring months are faded.
  // Logs with a note are memos; logs without one are checks. An item ticked on
  // two devices before they synced has two logs that day: it shows once.
  const cell = (d: string, compact: boolean) => {
    const day = v?.days[d] ?? EMPTY_DAY;
    const loggedIds = new Set(day.logs.map((l) => l.preset_id));
    const pending = day.planned.filter((id) => !loggedIds.has(id));
    const ticks = day.logs.filter((l) => !l.note);
    const checks = ticks.filter((l, i) => ticks.findIndex((x) => x.preset_id === l.preset_id) === i);
    const notes = day.logs.filter((l) => l.note);
    const dd = parseYmd(d);
    // In a phone's month cell an item without an emoji is a colour dot (its
    // label would run into the next day); the label stays as its name.
    const item = (p: Row, key: string | number, faded?: boolean) =>
      compact && narrow && !p.emoji ? (
        <span key={key} role="img" aria-label={faded ? `${p.label} (남음)` : p.label} title={p.label} className={`w-dot ${faded ? "faded" : ""}`} style={{ ["--c" as any]: p.color || "#9b9b9b" }} />
      ) : (
        <PresetChip key={key} p={p} hideLabel={compact} faded={faded} />
      );
    return (
      // A div with pressable (not a <button>): the box holds block content (notes).
      <div
        key={d}
        className={`daily-day ${d === t ? "today" : ""}`}
        {...pressable(() => setOpen({ date: d }))}
        title={compact && narrow && pending.length > 0 ? `${pending.length}개 남음` : undefined}
        style={compact ? { minHeight: 96, minWidth: 0, overflow: "hidden", opacity: dd.getMonth() !== a.getMonth() ? 0.45 : 1 } : undefined}
      >
        <div className="daily-day-h">
          <span className={dd.getDay() === 0 ? "sun" : dd.getDay() === 6 ? "sat" : ""}>{compact ? dd.getDate() : `${dd.getMonth() + 1}/${dd.getDate()} ${WEEKDAYS[dd.getDay()]}`}</span>
          {/* A phone's month cell is too narrow for this text; it is in the cell's title there. */}
          {!(compact && narrow) && pending.length > 0 && <span className="faint small">{pending.length} 남음</span>}
        </div>
        {/* No empty row: it would add a second gap under the header on a day without chips. */}
        {checks.length + pending.length > 0 && (
          <div className="row" style={{ gap: 4 }}>
            {checks.map((l) => { const p = pmap.get(l.preset_id); return item(p ?? GONE, l.id); })}
            {pending.map((id) => { const p = pmap.get(id); return p ? item(p, `p${id}`, true) : null; })}
          </div>
        )}
        {/* An empty week box says it can be tapped, like the diary week's "쓰기". */}
        {!compact && checks.length + pending.length + notes.length === 0 && <span className="faint small">눌러서 기록</span>}
        {!compact && notes.map((l) => (
          // A press on a memo goes straight to its text (by keyboard: through the day's dialog).
          <div
            key={l.id}
            className="daily-note"
            title="눌러서 고치기"
            style={{ ["--c" as any]: pmap.get(l.preset_id)?.color }}
            onClick={(e) => {
              e.stopPropagation();
              setOpen({ date: d, note: { preset: l.preset_id, log: l.id } });
            }}
          >
            {richPlain(l.note)}
          </div>
        ))}
        {compact && notes.length > 0 && <span className="faint small row nowrap" style={{ gap: 2 }} title={`메모 ${notes.length}개`}><Icon svg={noteIcon} size={14} />{notes.length}</span>}
      </div>
    );
  };

  return (
    <div>
      <PageHeader title="일일 관리" icon={<DailyIcon size="1.25em" />} sub="매일 할 일과 한 일을 한눈에" actions={<Link to="/settings#daily" className="btn" aria-label="항목·반복 설정" title="항목·반복 설정"><Icon svg={tuneIcon} /> <span className="btn-label">항목·반복 설정</span></Link>} />
      {active.length > 0 && <Today key={t} t={t} presets={active} onOpen={(note) => { setAnchor(t); setOpen({ date: t, note }); }} />}
      <PeriodNav p={period} modes={["week", "month"]} />
      {!presets.loading && active.length === 0 && (
        <Empty action={<Link to="/settings#daily" className="btn primary"><Icon svg={tuneIcon} /> 항목 만들기</Link>}>매일 체크할 항목(운동, 독서 등)을 먼저 만들어 주세요</Empty>
      )}
      {v && (
        <div inert={v.from !== from || v.to !== to}>
          {v.mode === "week" ? (
            <div className="daily-week">{days.map((d) => cell(d, false))}</div>
          ) : (
            // minmax(0, 1fr): seven columns always fit a phone (44px minimums did not at 360px).
            <div className="daily-week month" style={{ gridTemplateColumns: "repeat(7, minmax(0, 1fr))", gap: 4 }}>
              {weekHead().map((w) => <div key={w} className="faint small" style={{ textAlign: "center" }}>{w}</div>)}
              {days.map((d) => cell(d, true))}
            </div>
          )}
        </div>
      )}
      {open && <DayModal date={open.date} note={open.note} day={v?.days[open.date] ?? EMPTY_DAY} presets={active} all={presets.rows} onClose={() => setOpen(null)} />}
    </div>
  );
}
