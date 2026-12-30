import { db, Filter, Row } from "../../../lib/api";
import { useRows, useToday } from "../../../lib/hooks";
import { addDays, daysUntil } from "../../../lib/date";
import { run } from "../../../components/ui";
import { useHeldRows } from "../../../lib/heldRows";
import { link } from "../../../lib/links";
import { F, labelOf, Note, pick, Seg } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import checklistIcon from "@material-symbols/svg-400/rounded/checklist.svg?raw";

/**
 * 할 일: 마감이 가까운(또는 남은 전체) 할 일, 체크하면 완료.
 * Checklist widget: open tasks due within 3 days (overdue included), or all
 * open tasks (setting `mode`). Ticking a box marks the task done right here and
 * the row stays, struck through, until the page is left; a tap on the title
 * opens that task, elsewhere the checklist page.
 * Used by: widgets/index.ts.
 */

// ---------- 체크리스트 ----------
const TASK_MODES = [["due", "3일 안 마감"], ["all", "미완료 전체"]] as const;
/** The most rows drawn; the others are on the checklist page. */
const MOST = 300;
/** Open tasks for the chosen mode; dated ones first, with a D-n / overdue badge. */
function TasksView({ cfg }: ViewProps) {
  const mode = pick(cfg.mode, TASK_MODES, "due");
  const t = useToday();
  // Before the start of the 4th day from now, so a time on the last day counts too (compared as text).
  const soon: Filter[] = mode === "due" ? [{ col: "due_at", op: "<", value: addDays(t, 4) }] : [];
  const { rows, loading, fresh } = useRows("tasks", { filters: [{ col: "done_at", op: "null" }, ...soon], order: [["due_at", "asc"], ["id", "desc"]], limit: mode === "due" ? MOST : 5000 });
  // Dated ones first (soonest), then the rest. The query already sorts by
  // due_at, but puts undated (null) ones first; the stable sort below only
  // moves those to the end, before the list is cut.
  const open = (mode === "all" ? [...rows] : rows.filter((x) => x.due_at && x.due_at.slice(0, 10) <= addDays(t, 3))).sort((a, b) => (a.due_at ? 0 : 1) - (b.due_at ? 0 : 1)).slice(0, MOST);
  // The query drops a task ticked here, but its row keeps its place: with it
  // gone the next one would slide under the finger, and a tick by mistake could
  // not be taken back.
  const { rows: list, keep } = useHeldRows("tasks", open, mode, fresh);
  const tick = async (x: Row) => {
    const done_at = x.done_at ? null : Date.now();
    keep({ ...x, done_at });
    // Not saved (the error shows as a toast): back to how it was.
    if (!(await run(() => db.upsert("tasks", { id: x.id, done_at })))) keep(x);
  };
  if (!list.length) return loading ? null : <Note>{mode === "all" ? "남은 할 일이 없습니다" : "3일 안에 마감인 할 일이 없습니다"}</Note>;
  return (
    <>
      {list.map((x) => {
        const n = x.due_at ? daysUntil(x.due_at) : null;
        const done = !!x.done_at;
        return (
          <div key={x.id} className="w-row" tabIndex={0} data-go={link.task(x.id)}>
            {/* The label widens the tap area: a near miss ticks instead of opening the page. */}
            <label className="w-tick"><input type="checkbox" checked={done} onChange={() => void tick(x)} aria-label={`${x.title} 완료`} /></label>
            <span className={`ellipsis grow ${done ? "done-text" : ""}`}>{x.title || "제목 없음"}</span>
            {n !== null && <span className="meta" style={{ color: n < 0 && !done ? "var(--danger)" : undefined }}>{n < 0 ? `${-n}일 지남` : n === 0 ? "오늘" : `D-${n}`}</span>}
          </div>
        );
      })}
    </>
  );
}
const TasksConfig = ({ cfg, set }: ConfigProps) => (
  <F label="보여 줄 할 일"><Seg value={pick(cfg.mode, TASK_MODES, "due")} items={TASK_MODES} onChange={(mode) => set({ mode })} /></F>
);

export const taskWidgets: WidgetDef[] = [
  { type: "tasks", icon: checklistIcon, label: "할 일", desc: "마감이 가까운 할 일, 또는 남은 할 일 전체", size: [2, 2], path: () => "/tasks", note: (c) => labelOf(TASK_MODES, pick(c.mode, TASK_MODES, "due")), View: TasksView, Config: TasksConfig },
];
