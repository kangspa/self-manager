import { useRows } from "../../../lib/hooks";
import { addDays, today } from "../../../lib/date";
import { mmdd as md } from "../../../lib/date";
import { F, labelOf, Note, pick, Seg } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";

/**
 * 일정: 오늘(또는 며칠 안)의 일정.
 * Calendar widget: the events starting today or within the next 3 / 7 days
 * (setting `days`). A tap opens the calendar page.
 * Used by: widgets/index.ts.
 */

// ---------- 일정 ----------
// The `days` choices: [value, button label].
const EVENT_DAYS = [[1, "오늘"], [3, "3일"], [7, "7일"]] as const;
/** Events from today 00:00 up to (not including) `days` days later, earliest first. */
function EventsView({ cfg }: ViewProps) {
  const days = pick(cfg.days, EVENT_DAYS, 1);
  const t = today();
  const { rows, fresh } = useRows("events", { filters: [{ col: "start_at", op: ">=", value: t }, { col: "start_at", op: "<", value: addDays(t, days) }], order: [["start_at", "asc"]], limit: 200 });
  // Nothing until the rows for these settings arrived (no flash of old rows).
  if (!fresh) return null;
  if (!rows.length) return <Note>일정 없음</Note>;
  return (
    <>
      {rows.map((e) => (
        <div key={e.id} className="w-row">
          <span className="meta">{days > 1 ? `${md(e.start_at)} ` : ""}{e.all_day ? "종일" : e.start_at.slice(11, 16)}</span>
          <span className="ellipsis grow">{e.title}</span>
        </div>
      ))}
    </>
  );
}
const EventsConfig = ({ cfg, set }: ConfigProps) => (
  <F label="기간"><Seg value={pick(cfg.days, EVENT_DAYS, 1)} items={EVENT_DAYS} onChange={(days) => set({ days })} /></F>
);

export const calendarWidgets: WidgetDef[] = [
  { type: "events", icon: calendarIcon, label: "일정", desc: "오늘(또는 며칠 안)의 일정", size: [2, 2], path: () => "/calendar", note: (c) => labelOf(EVENT_DAYS, pick(c.days, EVENT_DAYS, 1)), View: EventsView, Config: EventsConfig },
];
