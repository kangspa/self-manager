import { useEffect, useState } from "react";
import { isDay, useLinkQuery } from "../../lib/links";
import { writeStore } from "../../lib/storage";
import { useRows } from "../../lib/hooks";
import { setPref, usePref } from "../../lib/uiPrefs";
import { PageHeader, SearchBox, Tabs, useDebounced } from "../../components/ui";
import { ByProject } from "./ByProject";
import { ByDate } from "./ByDate";
import { SearchResults } from "./SearchResults";

type View = "project" | "date";

export default function Work() {
  const [savedView, saveView] = usePref("work-view");
  const view = (savedView as View) || "project";
  const [q, setQ] = useState("");
  const search = useDebounced(q).trim();
  // One table holds every kind of work; each view asks the database only for
  // the rows it shows (a project, a period, or a search).
  const projects = useRows("projects", { order: [["archived", "asc"], ["sort", "asc"], ["id", "asc"]] });
  const change = (v: View) => {
    setFocus(null);
    saveView(v);
  };
  // A home widget links to a day (link.workDay: "?date=", optionally "&item=")
  // or to a project (link.workProject: "?project=").
  const [jump, setJump] = useState(0);
  const [focus, setFocus] = useState<{ id: number; date: string } | null>(null);
  // A search replaces the date view: the link's request ends there too.
  useEffect(() => {
    if (search) setFocus(null);
  }, [search]);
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
  return (
    <div>
      <PageHeader title="업무 관리" icon="💼" actions={<SearchBox value={q} onChange={setQ} placeholder="업무·AI 노트 검색" />} />
      <Tabs<View> value={view} onChange={change} items={[["project", "프로젝트별"], ["date", "날짜별"]]} />
      {search ? <SearchResults q={search} projects={projects.rows} /> : view === "project" ? <ByProject projects={projects.rows} /> : <ByDate key={jump} projects={projects.rows} focus={focus} onLeave={() => setFocus(null)} />}
    </div>
  );
}
