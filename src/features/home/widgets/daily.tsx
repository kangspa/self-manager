import { useState } from "react";
import { api, Row } from "../../../lib/api";
import { useLoad, useRows } from "../../../lib/hooks";
import { daysBetween, fmtDate, parseYmd, today, weekRange, WEEKDAYS } from "../../../lib/date";
import { setPref } from "../../../lib/uiPrefs";
import { useWeekStart } from "../../../lib/weekStart";
import { Chip, run } from "../../../components/ui";
import { PresetIcon } from "../../../components/EmojiPicker";
import { DayModal, toggleCheck } from "../../daily/DayModal";
import type { ViewProps, WidgetDef } from "./types";

/** 일일 관리 (이번 주): 요일별로 한 것·할 것, 바로 체크·기록. */

// ---------- 일일 관리 (이번 주) ----------
// A day opens the same record dialog as the 일일 관리 page (check, memo, free
// memo); when the widget is large enough, a check item's chip checks it at once.
function DailyWeekView({ w, h }: ViewProps) {
  useWeekStart(); // follows the week start setting
  const t = today();
  const [from, to] = weekRange(t);
  const presets = useRows("daily_presets", { filters: [{ col: "archived", op: "=", value: 0 }], order: [["sort", "asc"], ["id", "asc"]] }).rows;
  const { data } = useLoad(() => api.dailyView(from, to), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  const [open, setOpen] = useState<string | null>(null);
  const roomy = w * h >= 8;
  const empty = { planned: [] as number[], logs: [] as Row[] };
  return (
    <div className="w-week">
      {daysBetween(from, to).map((d) => {
        const day = data?.[d] ?? empty;
        const done = new Set(day.logs.map((l) => l.preset_id));
        const shown = presets.filter((p) => day.planned.includes(p.id) || done.has(p.id));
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
                      e.stopPropagation();
                      void run(() => toggleCheck(d, p.id, day.logs));
                    }}
                    onKeyDown={(e) => {
                      if ((e.key !== "Enter" && e.key !== " ") || p.kind === "memo") return;
                      e.preventDefault();
                      e.stopPropagation();
                      void run(() => toggleCheck(d, p.id, day.logs));
                    }}
                  >
                    <Chip label={p.label} color={p.color} faded={!done.has(p.id)} icon={p.emoji ? <PresetIcon emoji={p.emoji} color={p.color} size={14} /> : undefined} />
                  </span>
                ) : (
                  <span key={p.id} className={`w-dot ${done.has(p.id) ? "" : "faded"}`} title={p.label} style={{ ["--c" as any]: p.color || "#9b9b9b" }} />
                ),
              )}
            </span>
          </button>
        );
      })}
      {open && <DayModal date={open} day={data?.[open] ?? empty} presets={presets} onClose={() => setOpen(null)} />}
    </div>
  );
}

export const dailyWidgets: WidgetDef[] = [
  { type: "dailyWeek", icon: "📅", label: "일일 관리 (이번 주)", desc: "이번 주 요일별로 한 것·할 것", size: [4, 1], path: () => "/daily", onOpen: () => setPref("daily.mode", "week"), View: DailyWeekView },
];
