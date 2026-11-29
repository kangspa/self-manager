import { Filter } from "../../../lib/api";
import { useRows } from "../../../lib/hooks";
import { addDays, today } from "../../../lib/date";
import { link } from "../../../lib/links";
import { mmdd as md } from "../../../lib/date";
import { F, labelOf, Note, num, pick, Seg } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";

/** 업무: 오늘부터 며칠 안의 업무 일정·기록. */

// ---------- 업무 ----------
const WORK_DAYS = [[1, "오늘"], [7, "7일"], [30, "30일"]] as const;
const WORK_ICON: Record<string, string> = { schedule: "🗓️", log: "📝" };
function WorkView({ cfg }: ViewProps) {
  const days = pick(cfg.days, WORK_DAYS, 7);
  const pid = num(cfg.project, 0);
  const from = today();
  const to = addDays(from, days - 1);
  const proj: Filter[] = pid ? [{ col: "project_id", op: "=", value: pid }] : [];
  // Starting in the period, or started earlier and still running.
  const starting = useRows("work_logs", { filters: [...proj, { col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: [["date", "asc"], ["id", "asc"]], limit: 300 });
  const running = useRows("work_logs", { filters: [...proj, { col: "date", op: "<", value: from }, { col: "end_date", op: ">=", value: from }], order: [["date", "asc"], ["id", "asc"]], limit: 300 });
  const projects = useRows("projects").rows;
  const items = [...running.rows, ...starting.rows].filter((i) => i.kind !== "phase");
  if (!starting.fresh || !running.fresh) return null;
  if (!items.length) return <Note>{days === 1 ? "오늘" : `${days}일 안에`} 잡힌 업무가 없습니다</Note>;
  const pname = (id: number | null) => projects.find((p) => p.id === id)?.name;
  return (
    <>
      {items.map((i) => (
        <div key={i.id} className="w-row" tabIndex={0} data-go={link.workDay(i.date < from ? from : i.date, i.id)}>
          <span className="meta">{i.date < from ? "진행 중" : md(i.date)}</span>
          <span className="ellipsis grow">
            {WORK_ICON[i.kind] ?? "📝"} {i.title || "제목 없음"}
            {!pid && pname(i.project_id) && <span className="faint"> · {pname(i.project_id)}</span>}
          </span>
          {i.status && <span className="meta">{i.status}</span>}
        </div>
      ))}
    </>
  );
}
function WorkConfig({ cfg, set }: ConfigProps) {
  const projects = useRows("projects", { order: [["archived", "asc"], ["sort", "asc"], ["id", "asc"]] }).rows;
  const pid = num(cfg.project, 0);
  return (
    <div className="stack">
      <F label="프로젝트">
        <select value={pid} onChange={(e) => set({ project: Number(e.target.value) || null })}>
          <option value={0}>모든 프로젝트</option>
          {projects.filter((p) => !p.archived || p.id === pid).map((p) => <option key={p.id} value={p.id}>{p.name || "이름 없음"}</option>)}
        </select>
      </F>
      <F label="기간 (오늘부터)"><Seg value={pick(cfg.days, WORK_DAYS, 7)} items={WORK_DAYS} onChange={(days) => set({ days })} /></F>
    </div>
  );
}

export const workWidgets: WidgetDef[] = [
  { type: "work", icon: "💼", label: "업무", desc: "오늘부터 며칠 안의 업무 일정·기록", size: [2, 2], path: (c) => (num(c.project, 0) ? link.workProject(num(c.project, 0)) : "/work"), note: (c) => labelOf(WORK_DAYS, pick(c.days, WORK_DAYS, 7)), View: WorkView, Config: WorkConfig },
];
