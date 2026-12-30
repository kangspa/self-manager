import { useRows, useToday } from "../../../lib/hooks";
import { addDays, eventLastDay, joinEvents, overlaps } from "../../../lib/date";
import { mmdd as md } from "../../../lib/date";
import { link } from "../../../lib/links";
import { F, labelOf, Note, pick, Seg } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";

/**
 * 일정: 오늘(또는 며칠 안)의 일정.
 * Calendar widget: the events under way today or starting within the next 3 / 7 days
 * (setting `days`). A tap on one opens it, elsewhere the calendar page.
 * Used by: widgets/index.ts.
 */

// ---------- 일정 ----------
// The `days` choices: [value, button label].
const EVENT_DAYS = [[1, "오늘"], [3, "3일"], [7, "7일"]] as const;
/** Events from today 00:00 up to (not including) `days` days later, earliest first; one begun before today shows its last day. */
function EventsView({ cfg }: ViewProps) {
  const days = pick(cfg.days, EVENT_DAYS, 1);
  const t = useToday();
  // Two queries, like the calendar page: the recent ones, and those begun earlier but still under way.
  const since = addDays(t, -40);
  const near = useRows("events", { filters: [{ col: "start_at", op: ">=", value: since }, { col: "start_at", op: "<", value: addDays(t, days) }], order: [["start_at", "asc"]], limit: 1000 });
  const older = useRows("events", { filters: [{ col: "start_at", op: "<", value: since }, { col: "end_at", op: ">=", value: t }], order: [["start_at", "asc"]], limit: 1000 });
  const fresh = near.fresh && older.fresh;
  const rows = joinEvents(older.rows, near.rows).filter((e) => overlaps(e.start_at, eventLastDay(e), t, addDays(t, days - 1)));
  // Nothing until the rows for these settings arrived (no flash of old rows).
  if (!fresh) return null;
  if (!rows.length) return <Note>일정 없음</Note>;
  return (
    <>
      {rows.map((e) => (
        <div key={e.id} className="w-row" tabIndex={0} data-go={link.event(e.id)}>
          <span className="meta">{e.start_at.slice(0, 10) < t ? `~${md(eventLastDay(e))}` : <>{days > 1 ? `${md(e.start_at)} ` : ""}{e.all_day ? "종일" : e.start_at.slice(11, 16)}</>}</span>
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
