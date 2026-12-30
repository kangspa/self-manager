import { useLayoutEffect, useRef, useState } from "react";
import { api } from "../../../lib/api";
import { useLoad, useRows, useToday } from "../../../lib/hooks";
import { daysBetween, fmtDate, parseYmd, weekRange, WEEKDAYS } from "../../../lib/date";
import { setPref } from "../../../lib/uiPrefs";
import { useWeekStart } from "../../../lib/weekStart";
import { run } from "../../../components/ui";
import { DayModal, EMPTY_DAY, PresetChip, toggleCheck } from "../../daily/DayModal";
import type { ViewProps, WidgetDef } from "./types";
import weekIcon from "@material-symbols/svg-400/rounded/date_range.svg?raw";

/**
 * 일일 관리 (이번 주): 요일별로 한 것·할 것, 바로 체크·기록.
 * Daily-routine widget: one column per day of this week. Each day lists the
 * items planned for it or already logged (faded = not done yet). Opening the
 * page switches it to week view first (onOpen).
 * Used by: widgets/index.ts.
 */

// ---------- 일일 관리 (이번 주) ----------
// A day opens the same record dialog as the 일일 관리 page (check, memo, free
// memo); when the widget is large enough, a check item's chip checks it at once.
function DailyWeekView(_: ViewProps) {
  useWeekStart(); // follows the week start setting
  const t = useToday();
  const [from, to] = weekRange(t);
  // The items (presets) and, per day, which are planned and what was logged:
  // the same data the 일일 관리 page loads (api.dailyView is computed in Rust).
  // Hidden items show only where they were recorded.
  const presets = useRows("daily_presets", { order: [["sort", "asc"], ["id", "asc"]] }).rows;
  const { data } = useLoad(() => api.dailyView(from, to), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  const [open, setOpen] = useState<string | null>(null);
  // One day column's width and height in px, measured (a grid unit is ~40px on a phone
  // and much wider on a PC, so the widget's size in units says too little).
  const box = useRef<HTMLDivElement>(null);
  const [colW, setColW] = useState(0);
  const [colH, setColH] = useState(0);
  // Items unticked here, per day: an item that was not planned would vanish at
  // once and the next chip slide under the pointer, so it stays (faded, can be
  // ticked again) until the page is left.
  const unticked = useRef(new Map<string, Set<number>>());
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    // The widget body's own width, not what its scrollbar leaves: chips tall
    // enough to scroll would else shrink the column, turn into dots, stop
    // scrolling, and turn back into chips, over and over.
    const read = () => {
      const body = el.parentElement ?? el;
      const cs = getComputedStyle(body);
      setColW((body.offsetWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight)) / 7);
      setColH(body.offsetHeight);
    };
    read();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  // Labelled, clickable chips when a day column can hold a short label and is
  // tall enough for a few of them; otherwise colour dots (a chip cut to
  // "스트레" reads worse than a dot with the name as its tooltip).
  const roomy = colW >= 72 && colH >= 84;
  return (
    <div ref={box} className="w-week">
      {daysBetween(from, to).map((d) => {
        const day = data?.[d] ?? EMPTY_DAY;
        const done = new Set(day.logs.map((l) => l.preset_id));
        const shown = presets.filter((p) => done.has(p.id) || unticked.current.get(d)?.has(p.id) || (!p.archived && day.planned.includes(p.id)));
        const tick = (id: number) => {
          if (done.has(id)) unticked.current.set(d, new Set(unticked.current.get(d)).add(id));
          void run(() => toggleCheck(d, id, day.logs));
        };
        // Each day is a <button>, so the widget frame leaves its clicks alone
        // (no page change) and it opens the day dialog instead. The chips inside
        // are <span role="button">: HTML does not allow a button in a button.
        return (
          <button key={d} type="button" className={`w-day ${d === t ? "today" : ""}`} onClick={() => setOpen(d)} title={`${fmtDate(d)} 기록하기`}>
            <span className="w-day-head">{WEEKDAYS[parseYmd(d).getDay()]} {Number(d.slice(8))}</span>
            <span className="w-day-items">
              {shown.map((p) =>
                roomy ? (
                  <span
                    key={p.id}
                    role="button"
                    tabIndex={0}
                    className="w-check"
                    title={p.kind === "memo" ? `${p.label} 메모 쓰기` : done.has(p.id) ? `${p.label} 체크 해제` : `${p.label} 체크`}
                    onClick={(e) => {
                      if (p.kind === "memo") return; // the day dialog opens for the memo
                      // Keep the click from reaching the day button (which opens the dialog).
                      e.stopPropagation();
                      tick(p.id);
                    }}
                    onKeyDown={(e) => {
                      if ((e.key !== "Enter" && e.key !== " ") || p.kind === "memo") return;
                      e.preventDefault();
                      e.stopPropagation();
                      tick(p.id);
                    }}
                  >
                    <PresetChip p={p} size={14} faded={!done.has(p.id)} />
                  </span>
                ) : (
                  <span key={p.id} className={`w-dot ${done.has(p.id) ? "" : "faded"}`} title={p.label} style={{ ["--c" as any]: p.color || "#9b9b9b" }} />
                ),
              )}
            </span>
          </button>
        );
      })}
      {open && <DayModal date={open} day={data?.[open] ?? EMPTY_DAY} presets={presets.filter((p) => !p.archived)} all={presets} onClose={() => setOpen(null)} />}
    </div>
  );
}

export const dailyWidgets: WidgetDef[] = [
  { type: "dailyWeek", icon: weekIcon, label: "일일 관리 (이번 주)", desc: "이번 주 요일별로 한 것·할 것", size: [4, 1], path: () => "/daily", onOpen: () => setPref("daily.mode", "week"), View: DailyWeekView },
];
