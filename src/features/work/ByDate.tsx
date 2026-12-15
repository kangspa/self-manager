import { useEffect } from "react";
import { Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { daysBetween, fmtDate, monthSpan, overlaps } from "../../lib/date";
import { Empty, HeaderActions, pressable } from "../../components/ui";
import { MonthGrid, PeriodNav, usePeriod, WeekColumns } from "../../components/Period";
import { Icon } from "../../components/Icon";
import { addAiNote, addItem, AddMenu, AiNote, KIND, kindOf, WorkItem } from "./WorkItem";
import { Capped, LIMIT, newest, NEWEST, uniq, useMeetings, useNotes, usePhases } from "./workData";
import folderIcon from "@material-symbols/svg-400/rounded/folder.svg?raw";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";

// The "날짜별" (by date) view of the work page: a day / week / month period
// (usePeriod, remembered per page) and the work items and AI notes in it.
//   - Day: full WorkItem cards plus the day's AI notes not shown inside an item;
//     its "추가" menu sits in the app header (HeaderActions) while the day shows.
//   - Week / month: compact chips per day; clicking one opens that day.
// Phases span many days, so they appear once as a strip above the period.
// Shown by: Work.

/**
 * The by-date view. `projects` is the full project list (colors, names, move select).
 *
 * `focus`: an item a link asked for on a day (shown on that day even past the
 * list's cap). Leaving that day or the day view ends the request (`onLeave`):
 * coming back later never opens it again.
 */
export function ByDate({ projects, focus, onLeave }: { projects: Row[]; focus: { id: number; date: string } | null; onLeave: () => void }) {
  const p = usePeriod("work", "day");
  // The month view draws a 6x7 grid that includes days of the neighbouring
  // months, so it loads from the grid's first cell to its last (index 41).
  const [from, to] = p.mode === "month" ? monthSpan(p.anchor) : p.range;
  // Rows of this period only: starting in it, or starting earlier and still running.
  const starting = useRows("work_logs", { filters: [{ col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: NEWEST, limit: LIMIT }).rows;
  const running = useRows("work_logs", { filters: [{ col: "date", op: "<", value: from }, { col: "end_date", op: ">=", value: from }], order: NEWEST, limit: LIMIT }).rows;
  // One cap for the whole period: the newest SHOW rows of both queries together.
  const { rows: capItems, capped } = newest(uniq(starting, running));
  // The linked item counts only while its own day is shown in the day view.
  const wanted = focus && p.mode === "day" && p.anchor === focus.date ? focus.id : null;
  useEffect(() => {
    if (focus && !wanted) onLeave();
  }, [focus, wanted]);
  // Load the linked item by id, so it shows even when the cap cut it off.
  const target = useRows("work_logs", { filters: [{ col: "id", op: "=", value: wanted ?? -1 }], limit: 1 }).rows;
  const items = wanted ? uniq(capItems, target.filter((t) => t.id === wanted)) : capItems;
  // AI notes dated in the period (including those not attached to any item).
  const dated = useMeetings([{ col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }]).rows;
  const notes = useNotes(items, dated);
  const allPhases = usePhases();
  const projOf = (i: Row) => projects.find((x) => x.id === i.project_id);
  // Phases are periods: listed once for the range rather than on every day.
  const phasesNow = items.filter((i) => kindOf(i) === "phase");
  const work = items.filter((i) => kindOf(i) !== "phase");
  const onDay = (d: string) => work.filter((i) => overlaps(i.date, i.end_date, d, d));
  const notesOn = (d: string) => notes.filter((n) => n.date === d);
  // One item as a small calendar chip (week view); an item that started before
  // the period opens the period's first day instead.
  const chip = (i: Row) => (
    <div key={i.id} className="cal-ev click" style={{ ["--c" as any]: projOf(i)?.color || undefined, whiteSpace: "normal" }} {...pressable(() => p.openDay(i.date < from ? from : i.date))}>
      <Icon svg={KIND[kindOf(i)].icon} /> {i.title || "제목 없음"}{projOf(i) ? <span className="faint"> · {projOf(i)!.name}</span> : null}
    </div>
  );
  const day = p.anchor;
  // Notes inside an item shown today appear in that card; list only the rest.
  const shownIds = new Set(onDay(day).map((i) => i.id));
  const looseNotes = notesOn(day).filter((n) => !(n.work_log_id && shownIds.has(n.work_log_id)));
  const addMenu = <AddMenu className="btn primary" kinds={["log", "schedule", "ai"]} onPick={async (k) => (k === "ai" ? addAiNote({ date: day }) : addItem(k, { date: day }))} />;

  return (
    <div>
      {p.mode === "day" && (
        <HeaderActions>{addMenu}</HeaderActions>
      )}
      <PeriodNav p={p} />
      <Capped on={capped} />
      {phasesNow.length > 0 && (
        <div className="phase-strip">
          {phasesNow.map((ph) => (
            <span key={ph.id} className="chip" style={{ ["--c" as any]: projOf(ph)?.color || "#9b9b9b", gap: 4 }} title={`${fmtDate(ph.date)} ~ ${fmtDate(ph.end_date)}`}>
              <Icon svg={folderIcon} /> {projOf(ph)?.name ? `${projOf(ph)!.name} › ` : ""}{ph.title || "단계"}{ph.status ? ` · ${ph.status}` : ""}
            </span>
          ))}
        </div>
      )}
      {p.mode === "day" && (
        <>
          {onDay(day).length === 0 && looseNotes.length === 0 && <Empty action={addMenu}>이 날의 업무가 없습니다. 기록이나 일정을 만들어 보세요</Empty>}
          {onDay(day).map((i) => <WorkItem key={i.id} item={i} projects={projects} phases={allPhases} notes={notes} showProject focus={i.id === wanted} />)}
          {looseNotes.map((m) => <AiNote key={m.id} m={m} />)}
        </>
      )}
      {p.mode === "week" && (
        <WeekColumns
          days={daysBetween(from, to)}
          onPick={p.openDay}
          render={(d) => (
            <>
              {onDay(d).map(chip)}
              {notesOn(d).map((n) => <div key={`m${n.id}`} className="cal-ev click" {...pressable(() => p.openDay(d))}><Icon svg={micIcon} /> {n.title || "AI 노트"}</div>)}
            </>
          )}
        />
      )}
      {p.mode === "month" && (
        <MonthGrid
          anchor={p.anchor}
          onPick={p.openDay}
          render={(d) => {
            const list = onDay(d);
            const n = notesOn(d).length;
            return (
              <>
                {list.slice(0, 3).map((i) => <div key={i.id} className="cal-ev" style={{ ["--c" as any]: projOf(i)?.color || undefined }}><Icon svg={KIND[kindOf(i)].icon} /> {i.title || "제목 없음"}</div>)}
                {list.length > 3 && <span className="cal-more">+{list.length - 3}</span>}
                {n > 0 && <span className="cal-more" title={`AI 노트 ${n}개`}><Icon svg={micIcon} /> {n}</span>}
              </>
            );
          }}
        />
      )}
    </div>
  );
}
