import { useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { richPlain } from "../../lib/rich";
import { Link } from "react-router-dom";
import { api } from "../../lib/api";
import { useLoad, useRows } from "../../lib/hooks";
import { addDays, daysBetween, mmdd, monthRange, parseYmd, today, WEEKDAYS, weekHead, weekRange, ym } from "../../lib/date";
import { useWeekStart } from "../../lib/weekStart";
import { Empty, PageHeader, Seg } from "../../components/ui";
import { DailyIcon } from "../../components/icons";
import { DayModal, EMPTY_DAY, PresetChip } from "./DayModal";
import { Icon } from "../../components/Icon";
import prevIcon from "@material-symbols/svg-400/rounded/chevron_left.svg?raw";
import nextIcon from "@material-symbols/svg-400/rounded/chevron_right.svg?raw";
import noteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import tuneIcon from "@material-symbols/svg-400/rounded/tune.svg?raw";

/**
 * The daily-routine page (일일 관리, route "/daily"): a week or month calendar
 * of the items set up in 설정 (presets such as 운동, 독서). Each day shows the
 * items done (logged), the items planned for it by the repeat rules but not
 * done yet (faded), and memos. Clicking a day opens DayModal to record it.
 * Which items are planned on which day is computed in Rust (api.dailyView).
 *
 * Used by: app/App.tsx (route). The home "일일 관리" widget shows the same data.
 */

/** The page. `anchor` is any day of the shown week/month; `open` = the day whose dialog is open. */
export default function Daily() {
  // Re-render when the first-day-of-week setting changes.
  useWeekStart();
  const [mode, setMode] = useChoice("daily.mode", ["week", "month"] as const, "week");
  const [anchor, setAnchor] = useState(today());
  const [open, setOpen] = useState<string | null>(null);
  const presets = useRows("daily_presets", { filters: [{ col: "archived", op: "=", value: 0 }], order: [["sort", "asc"], ["id", "asc"]] });
  // The days drawn: the week, or the month padded out to whole weeks.
  const [from, to] = mode === "week" ? weekRange(anchor) : (() => { const [a, b] = monthRange(parseYmd(anchor)); return [weekRange(a)[0], weekRange(b)[1]] as const; })();
  const { data } = useLoad(() => api.dailyView(from, to), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  const days = daysBetween(from, to);
  const pmap = new Map(presets.rows.map((p) => [p.id, p]));
  const t = today();
  // Previous / next buttons: n weeks, or n months (to the 1st, so e.g. Jan 31 + 1 never skips February).
  const shift = (n: number) => {
    if (mode === "week") setAnchor(addDays(anchor, 7 * n));
    else {
      const d = parseYmd(anchor);
      d.setMonth(d.getMonth() + n, 1);
      setAnchor(`${ym(d)}-01`);
    }
  };
  const a = parseYmd(anchor);

  // One day box. `compact` (month view): just the date, icon-only chips and a
  // memo count; days of the neighbouring months are faded.
  // Logs with a note are memos; logs without one are checks.
  const cell = (d: string, compact: boolean) => {
    const day = data?.[d] ?? EMPTY_DAY;
    const loggedIds = new Set(day.logs.map((l) => l.preset_id));
    const pending = day.planned.filter((id) => !loggedIds.has(id));
    const checks = day.logs.filter((l) => !l.note);
    const notes = day.logs.filter((l) => l.note);
    const dd = parseYmd(d);
    return (
      <div key={d} className={`daily-day ${d === t ? "today" : ""}`} onClick={() => setOpen(d)} style={compact ? { minHeight: 96, opacity: mode === "month" && dd.getMonth() !== a.getMonth() ? 0.45 : 1 } : undefined}>
        <div className="daily-day-h">
          <span className={dd.getDay() === 0 ? "sun" : dd.getDay() === 6 ? "sat" : ""}>{compact ? dd.getDate() : `${dd.getMonth() + 1}/${dd.getDate()} ${WEEKDAYS[dd.getDay()]}`}</span>
          {pending.length > 0 && <span className="faint small">{pending.length} 남음</span>}
        </div>
        <div className="row" style={{ gap: 4 }}>
          {checks.map((l) => { const p = pmap.get(l.preset_id); return p ? <PresetChip key={l.id} p={p} hideLabel={compact} /> : null; })}
          {pending.map((id) => { const p = pmap.get(id); return p ? <PresetChip key={`p${id}`} p={p} hideLabel={compact} faded /> : null; })}
        </div>
        {!compact && notes.map((l) => (
          <div key={l.id} className="daily-note" style={{ ["--c" as any]: pmap.get(l.preset_id)?.color }}>{richPlain(l.note)}</div>
        ))}
        {compact && notes.length > 0 && <span className="faint small row nowrap" style={{ gap: 2 }} title={`메모 ${notes.length}개`}><Icon svg={noteIcon} size={14} />{notes.length}</span>}
      </div>
    );
  };

  return (
    <div>
      <PageHeader title="일일 관리" icon={<DailyIcon size="1.25em" />} sub="매일 할 일과 한 일을 한눈에" actions={<Link to="/settings#daily" className="btn" aria-label="항목·반복 설정" title="항목·반복 설정"><Icon svg={tuneIcon} /> <span className="btn-label">항목·반복 설정</span></Link>} />
      <div className="row" style={{ marginBottom: 14 }}>
        <Seg value={mode} items={[["week", "주"], ["month", "월"]]} onChange={setMode} />
        <button className="icon-btn" onClick={() => shift(-1)} aria-label={mode === "week" ? "이전 주" : "이전 달"} title={mode === "week" ? "이전 주" : "이전 달"}><Icon svg={prevIcon} size={20} /></button>
        <b>{mode === "week" ? `${mmdd(from)} ~ ${mmdd(to)}` : `${a.getFullYear()}년 ${a.getMonth() + 1}월`}</b>
        <button className="icon-btn" onClick={() => shift(1)} aria-label={mode === "week" ? "다음 주" : "다음 달"} title={mode === "week" ? "다음 주" : "다음 달"}><Icon svg={nextIcon} size={20} /></button>
        <button className="btn sm" onClick={() => setAnchor(today())}>오늘</button>
      </div>
      {presets.rows.length === 0 && <Empty>설정에서 매일 체크할 항목(운동, 독서 등)을 먼저 만들어 주세요</Empty>}
      {mode === "week" ? (
        <div className="daily-week">{days.map((d) => cell(d, false))}</div>
      ) : (
        <div className="daily-week month" style={{ gridTemplateColumns: "repeat(7, minmax(44px, 1fr))", gap: 4 }}>
          {weekHead().map((w) => <div key={w} className="faint small" style={{ textAlign: "center" }}>{w}</div>)}
          {days.map((d) => cell(d, true))}
        </div>
      )}
      {open && <DayModal date={open} day={data?.[open] ?? EMPTY_DAY} presets={presets.rows} onClose={() => setOpen(null)} />}
    </div>
  );
}
