import { CSSProperties, ReactNode, useState } from "react";
import { monthGrid, parseYmd, periodLabel, periodRange, shiftPeriod, today, ViewMode, VIEW_LABEL, weekHead, WEEKDAYS } from "../lib/date";
import { useToday } from "../lib/hooks";
import { useWeekStart } from "../lib/weekStart";
import { usePref } from "../lib/uiPrefs";
import { readStore, writeStore } from "../lib/storage";
import { toTop } from "../lib/keepScroll";
import { Seg } from "./ui";
import { Icon } from "./Icon";
import prevIcon from "@material-symbols/svg-400/rounded/chevron_left.svg?raw";
import nextIcon from "@material-symbols/svg-400/rounded/chevron_right.svg?raw";

/*
 * The day / week / month browsing shared by the calendar, diary, timetable
 * and work pages: a state hook (usePeriod), its header bar (PeriodNav), and
 * the two layouts (MonthGrid, WeekColumns). The page supplies what goes in
 * each day cell through a `render(day)` callback.
 * Used by: features/calendar, features/diary, features/timetable, features/work.
 */

/**
 * Day / week / month view state for a page. The chosen mode is remembered per
 * page (and shared by the profile's devices); the date being viewed survives
 * navigating away and back in a session.
 * `key` names the page ("view-<key>" preference, "anchor-<key>" session value).
 * Returns the mode, the `anchor` day being viewed, their setters, and `range`
 * = [first, last] day of the period shown (for the page's DB query).
 */
export function usePeriod(key: string, def: ViewMode = "day") {
  // Only subscribes: `range` below depends on the week start, so re-render when it changes.
  useWeekStart();
  const [saved, saveMode] = usePref(`view-${key}`);
  const mode: ViewMode = saved === "day" || saved === "week" || saved === "month" ? saved : def;
  const [anchor, setAnchorS] = useState(() => readStore("session", `anchor-${key}`) || today());
  const setMode = (m: ViewMode) => saveMode(m);
  const setAnchor = (a: string) => {
    setAnchorS(a);
    writeStore("session", `anchor-${key}`, a);
  };
  /** Open one day in day view (from a week/month cell). */
  const openDay = (d: string) => {
    setAnchor(d);
    setMode("day");
    // From the top, not from where the week or month was scrolled to.
    toTop();
  };
  return { mode, setMode, anchor, setAnchor, openDay, range: periodRange(mode, anchor) };
}
/** What usePeriod returns (the type is derived from the function itself). */
export type Period = ReturnType<typeof usePeriod>;

/**
 * The header bar: 일/주/월 switch, previous / label / next, "오늘" (today), and optional `extra` at the right.
 * `modes`: the views offered (default all three; e.g. ["week", "month"]).
 */
export function PeriodNav({ p, extra, modes = ["day", "week", "month"] }: { p: Period; extra?: ReactNode; modes?: readonly ViewMode[] }) {
  const t = useToday();
  return (
    <div className="period-nav">
      {modes.length > 1 && <Seg value={p.mode} title="보기" items={modes.map((m) => [m, VIEW_LABEL[m]] as const)} onChange={p.setMode} />}
      <div className="row nowrap period-move">
        <button className="icon-btn" onClick={() => p.setAnchor(shiftPeriod(p.mode, p.anchor, -1))} aria-label="이전" title="이전"><Icon svg={prevIcon} size={20} /></button>
        <b className="period-label">{periodLabel(p.mode, p.anchor)}</b>
        <button className="icon-btn" onClick={() => p.setAnchor(shiftPeriod(p.mode, p.anchor, 1))} aria-label="다음" title="다음"><Icon svg={nextIcon} size={20} /></button>
      </div>
      <button className="btn period-today" onClick={() => p.setAnchor(today())} disabled={p.anchor === t}>오늘</button>
      {extra && (
        <>
          <span className="spacer" />
          {extra}
        </>
      )}
    </div>
  );
}


// CSS class that colours Sundays and Saturdays.
const dayClass = (d: string) => {
  const w = parseYmd(d).getDay();
  return w === 0 ? "sun" : w === 6 ? "sat" : "";
};

/**
 * Month calendar: the weeks the month needs, sharing one height (--weeks in
 * styles.css) so it stays about as tall from month to month and fits the window.
 * `onPick(day)` on click, `onDouble(day)` on double-click; `render(day)` fills
 * a cell. Days of the neighbouring months get the "other" class (dimmed).
 */
export function MonthGrid({ anchor, selected, onPick, onDouble, render }: { anchor: string; selected?: string; onPick: (d: string) => void; onDouble?: (d: string) => void; render: (d: string) => ReactNode }) {
  useWeekStart();
  const month = parseYmd(anchor).getMonth();
  const t = useToday();
  const days = monthGrid(anchor);
  return (
    <div className="cal" style={{ "--weeks": days.length / 7 } as CSSProperties}>
      {weekHead().map((w) => <div key={w} className={`cal-h ${w === "일" ? "sun" : w === "토" ? "sat" : ""}`}>{w}</div>)}
      {days.map((d) => (
        <div
          key={d}
          className={`cal-d ${parseYmd(d).getMonth() !== month ? "other" : ""} ${d === t ? "today" : ""} ${d === selected ? "sel" : ""}`}
          role="button"
          tabIndex={0}
          aria-current={d === t ? "date" : undefined}
          onClick={() => onPick(d)}
          onDoubleClick={onDouble && (() => onDouble(d))}
          // Keyboard: Enter / Space = click; Shift+Enter = double-click (create on that day).
          onKeyDown={(e) => {
            if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
            e.preventDefault();
            if (e.shiftKey && e.key === "Enter" && onDouble) onDouble(d);
            else onPick(d);
          }}
        >
          <span className={`cal-n ${dayClass(d)}`}>{parseYmd(d).getDate()}</span>
          {render(d)}
        </div>
      ))}
    </div>
  );
}

/**
 * Seven day columns (one column on phones); each day's content comes from `render`.
 * Clicking a day's title calls `onPick(day)`; `action(day)` adds a control
 * beside the title (e.g. a "+" button).
 */
export function WeekColumns({ days, onPick, render, action }: { days: string[]; onPick: (d: string) => void; render: (d: string) => ReactNode; action?: (d: string) => ReactNode }) {
  const t = useToday();
  return (
    <div className="week-cols">
      {days.map((d) => {
        const dd = parseYmd(d);
        return (
          <div key={d} className={`week-day ${d === t ? "today" : ""}`}>
            <div className="week-day-h">
              <button className={`link-btn ${dayClass(d)}`} onClick={() => onPick(d)}>{dd.getMonth() + 1}/{dd.getDate()} {WEEKDAYS[dd.getDay()]}</button>
              {action?.(d)}
            </div>
            <div className="week-day-body">{render(d)}</div>
          </div>
        );
      })}
    </div>
  );
}
