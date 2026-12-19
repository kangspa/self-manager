import { db } from "../../../lib/api";
import { useRows } from "../../../lib/hooks";
import { addDays, daysUntil, today } from "../../../lib/date";
import { F, labelOf, Note, pick, Seg } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import checklistIcon from "@material-symbols/svg-400/rounded/checklist.svg?raw";

/**
 * 할 일: 마감이 가까운(또는 남은 전체) 할 일, 체크하면 완료.
 * Checklist widget: open tasks due within 3 days (overdue included), or all
 * open tasks (setting `mode`). Ticking a box marks the task done right here;
 * a tap elsewhere opens the checklist page.
 * Used by: widgets/index.ts.
 */

// ---------- 체크리스트 ----------
const TASK_MODES = [["due", "3일 안 마감"], ["all", "미완료 전체"]] as const;
/** Open tasks for the chosen mode; dated ones first, with a D-n / overdue badge. */
function TasksView({ cfg }: ViewProps) {
  const mode = pick(cfg.mode, TASK_MODES, "due");
  const t = today();
  const { rows, loading } = useRows("tasks", { filters: [{ col: "done_at", op: "null" }], order: [["due_at", "asc"], ["id", "desc"]], limit: 300 });
  // Dated ones first (soonest), then the rest. The query already sorts by
  // due_at, but puts undated (null) ones first; the stable sort below only
  // moves those to the end. "due" mode compares the date part as text.
  const list = (mode === "all" ? [...rows] : rows.filter((x) => x.due_at && x.due_at.slice(0, 10) <= addDays(t, 3))).sort((a, b) => (a.due_at ? 0 : 1) - (b.due_at ? 0 : 1));
  if (!list.length) return loading ? null : <Note>{mode === "all" ? "남은 할 일이 없습니다" : "3일 안에 마감인 할 일이 없습니다"}</Note>;
  return (
    <>
      {list.map((x) => {
        const n = x.due_at ? daysUntil(x.due_at) : null;
        return (
          <div key={x.id} className="w-row">
            {/* The label widens the tap area: a near miss ticks instead of opening the page. */}
            <label className="w-tick"><input type="checkbox" onChange={() => db.upsert("tasks", { id: x.id, done_at: Date.now() })} aria-label={`${x.title} 완료`} /></label>
            <span className="ellipsis grow">{x.title || "제목 없음"}</span>
            {n !== null && <span className="meta" style={{ color: n < 0 ? "var(--danger)" : undefined }}>{n < 0 ? `${-n}일 지남` : n === 0 ? "오늘" : `D-${n}`}</span>}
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
