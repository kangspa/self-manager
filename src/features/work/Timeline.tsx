import { Row } from "../../lib/api";
import { addDays, fmtDate, parseYmd, today } from "../../lib/date";
import { KIND, kindOf } from "./WorkItem";

/** Bars of the project's phases and schedules over the project's whole period. */
export function Timeline({ project, items }: { project: Row; items: Row[] }) {
  const dated = items.filter((i) => kindOf(i) !== "log");
  const starts = [project.start_date, ...dated.map((i) => i.date)].filter(Boolean) as string[];
  const ends = [project.end_date, ...dated.map((i) => i.end_date || i.date)].filter(Boolean) as string[];
  if (!dated.length || !starts.length) return null;
  const a = project.start_date || starts.sort()[0];
  const b = project.end_date || ends.sort().slice(-1)[0];
  const span = Math.max(1, (parseYmd(b).getTime() - parseYmd(a).getTime()) / 86400000 + 1);
  const pos = (s: string) => Math.min(100, Math.max(0, ((parseYmd(s).getTime() - parseYmd(a).getTime()) / 86400000 / span) * 100));
  const t = today();
  return (
    <div className="timeline">
      <div className="timeline-scale faint small"><span>{fmtDate(a)}</span><span>{fmtDate(b)}</span></div>
      {dated.map((i) => (
        <div key={i.id} className="timeline-row">
          <span className="timeline-name ellipsis">{KIND[kindOf(i)].icon} {i.title || "제목 없음"}</span>
          <span className="timeline-track">
            <span className={`timeline-bar ${i.status === "완료" ? "done" : ""}`} style={{ left: `${pos(i.date)}%`, width: `${Math.max(1.5, pos(addDays(i.end_date || i.date, 1)) - pos(i.date))}%` }} />
            {t >= a && t <= b && <span className="timeline-today" style={{ left: `${pos(t)}%` }} />}
          </span>
        </div>
      ))}
    </div>
  );
}
