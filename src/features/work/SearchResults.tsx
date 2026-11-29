import { Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { Empty } from "../../components/ui";
import { AiNote, WorkItem } from "./WorkItem";
import { useNotes, usePhases } from "./workData";

// The work page's search results: shown by Work instead of the project/date
// view while the search box has text.

/**
 * Searched in the database (title, body, tags / note title, summary), newest first.
 * Lists matching items (at most 300) as WorkItem cards, then matching AI notes
 * (at most 300). `q` is already debounced and trimmed by Work.
 */
export function SearchResults({ q, projects }: { q: string; projects: Row[] }) {
  const found = useRows("work_logs", { search: q, order: [["date", "desc"], ["id", "desc"]], limit: 300 }).rows;
  const foundNotes = useRows("meetings", { search: q, order: [["date", "desc"], ["id", "desc"]], limit: 300 }).rows;
  const notes = useNotes(found, []);
  const allPhases = usePhases();
  if (!found.length && !foundNotes.length) return <Empty>찾는 업무가 없습니다</Empty>;
  return (
    <>
      {found.map((i) => <WorkItem key={i.id} item={i} projects={projects} phases={allPhases} notes={notes} showProject />)}
      {foundNotes.map((m) => <AiNote key={m.id} m={m} />)}
    </>
  );
}
