import { useEffect, useState } from "react";
import { isDay, useLinkQuery } from "../../lib/links";
import { writeStore } from "../../lib/storage";
import { useMediaQuery, useRows } from "../../lib/hooks";
import { setPref, usePref } from "../../lib/uiPrefs";
import { PageHeader, SearchBox, Tabs, useDebounced } from "../../components/ui";
import { Icon } from "../../components/Icon";
import workIcon from "@material-symbols/svg-400/rounded/work.svg?raw";
import { ByProject } from "./ByProject";
import { ByDate } from "./ByDate";
import { SearchResults } from "./SearchResults";

// The 업무 (work) page, route /work. Two views over the same data:
//   - ByProject: pick a project on the left, see its phases / schedules /
//     logs / AI notes on the right.
//   - ByDate: day / week / month calendar of work items and AI notes.
// Typing in the search box replaces whichever view with SearchResults.
// Home widgets and other links open a specific day / item / project through
// the URL query (see lib/links.ts), handled by useLinkQuery below.
// Opened by: app/App (lazy-loaded route).

type View = "project" | "date";

/**
 * The work page shell: header + search box, the view tabs (remembered as the
 * synced "work-view" preference), and the chosen view below. Each view puts
 * its own add buttons into the header (HeaderActions), so they change with
 * the tab and disappear while a search shows results.
 */
export default function Work() {
  const [savedView, saveView] = usePref("work-view");
  const view = (savedView as View) || "project";
  const [q, setQ] = useState("");
  const search = useDebounced(q).trim();
  const narrow = useMediaQuery("(max-width: 760px)");
  // One table holds every kind of work; each view asks the database only for
  // the rows it shows (a project, a period, or a search).
  const projects = useRows("projects", { order: [["archived", "asc"], ["sort", "asc"], ["id", "asc"]] });
  const change = (v: View) => {
    setFocus(null);
    saveView(v);
  };
  // A home widget links to a day (link.workDay: "?date=", optionally "&item=")
  // or to a project (link.workProject: "?project=").
  // `jump` is used as ByDate's React `key`: bumping it throws the old ByDate
  // away and mounts a fresh one, so it re-reads the stored anchor day.
  const [jump, setJump] = useState(0);
  // The item a link asked to open (id + its day); ByDate unfolds and scrolls to it.
  const [focus, setFocus] = useState<{ id: number; date: string } | null>(null);
  // A search replaces the date view: the link's request ends there too.
  useEffect(() => {
    if (search) setFocus(null);
  }, [search]);
  // Runs when the address becomes /work?...; `qs` is the parsed query string.
  // Returning false means "nothing to handle" (the query is left alone);
  // otherwise the query is removed so a re-render never repeats the jump.
  useLinkQuery("/work", (qs) => {
    const d = qs.get("date");
    const pr = Number(qs.get("project"));
    const item = Number(qs.get("item"));
    if (isDay(d)) {
      setFocus(item ? { id: item, date: d } : null);
      writeStore("session", "anchor-work", d); // the day the date view opens on (see usePeriod)
      setPref("view-work", "day");
      saveView("date");
      setJump((n) => n + 1); // the date view re-reads the day
    } else if (pr) {
      setFocus(null);
      setPref("work.project", String(pr));
      saveView("project");
    } else return false;
    setQ("");
  });
  const searchBox = (className?: string) => <SearchBox value={q} onChange={setQ} placeholder="업무·AI 노트 검색" className={className} />;
  return (
    <div>
      {/* A phone's one-row header has no room for the search beside the title
          and the tab's add buttons: there it takes its own line in the page. */}
      <PageHeader title="업무" icon={<Icon svg={workIcon} />} actions={narrow ? undefined : searchBox()} />
      {narrow && searchBox("search-full")}
      <Tabs<View> value={view} onChange={change} items={[["project", "프로젝트별"], ["date", "날짜별"]]} />
      {/* Nothing until the projects are known: "프로젝트를 만들고…" would flash first. */}
      {projects.loading ? null : search ? <SearchResults q={search} projects={projects.rows} /> : view === "project" ? <ByProject projects={projects.rows} /> : <ByDate key={jump} projects={projects.rows} focus={focus} onLeave={() => setFocus(null)} />}
    </div>
  );
}
