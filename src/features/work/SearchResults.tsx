import { Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { Empty } from "../../components/ui";
import { AiNote, WorkItem } from "./WorkItem";
import { NO_TRANSCRIPT, useKept, useNotes, usePhases, useSettled } from "./workData";

// The work page's search results: shown by Work instead of the project/date
// view while the search box has text.

/** The queries' order below. */
const newestFirst = (a: Row, b: Row) => (b.date ?? "").localeCompare(a.date ?? "") || b.id - a.id;

/**
 * Searched in the database (title, body, tags / note title, summary), newest first.
 * Lists matching items (at most 300) as WorkItem cards, then matching AI notes
 * (at most 300). `q` is already debounced and trimmed by Work.
 * A result edited until it no longer matches stays until the search changes,
 * and the previous search's results stay (not usable) until the new ones are in.
 */
export function SearchResults({ q, projects }: { q: string; projects: Row[] }) {
  const logsQ = useRows("work_logs", { search: q, order: [["date", "desc"], ["id", "desc"]], limit: 300 });
  const notesQ = useRows("meetings", { search: q, order: [["date", "desc"], ["id", "desc"]], limit: 300, omit: NO_TRANSCRIPT });
  const logs = useKept("work_logs", q, logsQ.rows, logsQ.fresh, newestFirst).rows;
  const loose = useKept("meetings", q, notesQ.rows, notesQ.fresh, newestFirst).rows;
  const linked = useNotes(q, logs, []);
  const allPhases = usePhases();
  const { view, stale } = useSettled(q, { logs, loose, notes: linked.rows }, logsQ.fresh && notesQ.fresh && linked.fresh);
  if (!view) return null;
  return (
    <div inert={stale}>
      {!view.logs.length && !view.loose.length && <Empty>찾는 업무가 없습니다</Empty>}
      {view.logs.map((i) => <WorkItem key={i.id} item={i} projects={projects} phases={allPhases} notes={view.notes} showProject />)}
      {view.loose.map((m) => <AiNote key={m.id} m={m} />)}
    </div>
  );
}
