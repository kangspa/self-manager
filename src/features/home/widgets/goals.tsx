import { Filter } from "../../../lib/api";
import { useOptions, useRows } from "../../../lib/hooks";
import { GOAL_ORDER, GOAL_SORTS, GoalSort, sortGoals } from "../../goals/goalSort";
import { OptionChip } from "../../../components/ui";
import { MultiFilter } from "../../../components/MultiFilter";
import { link } from "../../../lib/links";
import { liveIds as live } from "../../../lib/filters";
import { mmdd as md } from "../../../lib/date";
import { F, ids, Note, pick, useOpts } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import flagIcon from "@material-symbols/svg-400/rounded/flag.svg?raw";

/**
 * 목표: 고른 카테고리·상태의 목표 목록.
 * Goals widget: goals filtered by category / status (settings `cat`, `status`:
 * lists of option ids, empty = all) in the chosen sort (`sort`, the same
 * choices as the goals page). Each row opens that goal (link.goal).
 * Used by: widgets/index.ts.
 */

// ---------- 목표 ----------
/** The filtered, sorted goals with their end date and status chip. */
function GoalsView({ cfg }: ViewProps) {
  const cat = useOpts("goal.category");
  const status = useOpts("goal.status");
  // Only ids that still exist: a deleted category or status must not leave a
  // filter that matches nothing. The filters wait for the option sets (ready).
  const lCat = live(ids(cfg.cat), cat.rows);
  const lStatus = live(ids(cfg.status), status.rows);
  const filters: Filter[] = [
    ...(lCat.length ? [{ col: "category_id", op: "in" as const, value: lCat }] : []),
    ...(lStatus.length ? [{ col: "status_id", op: "in" as const, value: lStatus }] : []),
  ];
  const { rows, fresh } = useRows("goals", { filters, order: GOAL_ORDER, limit: 500 });
  if (!cat.ready || !status.ready || !fresh) return null;
  const list = sortGoals(rows, pick<GoalSort>(cfg.sort, GOAL_SORTS, "manual"));
  if (!list.length) return <Note>보여 줄 목표가 없습니다</Note>;
  return (
    <>
      {list.map((g) => (
        <div key={g.id} className="w-row" tabIndex={0} data-go={link.goal(g.id)}>
          <span className="ellipsis grow">{g.title || "제목 없음"}</span>
          {g.end_date && <span className="meta">~{md(g.end_date)}</span>}
          <OptionChip options={status.rows} id={g.status_id} />
        </div>
      ))}
    </>
  );
}
/** Settings: category / status filters and the sort order. */
function GoalsConfig({ cfg, set }: ConfigProps) {
  const cat = useOptions("goal.category");
  const status = useOptions("goal.status");
  return (
    <div className="stack">
      <F label="필터 (고르지 않으면 전체)">
        <div className="row">
          <MultiFilter label="카테고리" options={cat} value={ids(cfg.cat)} onChange={(v) => set({ cat: v })} />
          <MultiFilter label="상태" options={status} value={ids(cfg.status)} onChange={(v) => set({ status: v })} />
        </div>
      </F>
      <F label="정렬">
        <select aria-label="정렬" value={pick<GoalSort>(cfg.sort, GOAL_SORTS, "manual")} onChange={(e) => set({ sort: e.target.value })}>
          {GOAL_SORTS.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
      </F>
    </div>
  );
}

export const goalWidgets: WidgetDef[] = [
  { type: "goals", icon: flagIcon, label: "목표", desc: "고른 카테고리·상태의 목표 목록", size: [2, 2], path: () => "/goals", View: GoalsView, Config: GoalsConfig },
];
