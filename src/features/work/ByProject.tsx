import { useState } from "react";
import { richPlain } from "../../lib/rich";
import { db, Row } from "../../lib/api";
import { useMediaQuery, useRows } from "../../lib/hooks";
import { usePref } from "../../lib/uiPrefs";
import { today } from "../../lib/date";
import { Chip, Empty, HeaderActions, pressable } from "../../components/ui";
import { Icon } from "../../components/Icon";
import { addAiNote, addItem, AddMenu, AiNote, Kind, kindOf, WorkItem } from "./WorkItem";
import { ProjectModal } from "./ProjectModal";
import { Timeline } from "./Timeline";
import { Capped, LIMIT, newest, NEWEST, NONE, useMeetings, useNotes } from "./workData";
import newFolderIcon from "@material-symbols/svg-400/rounded/create_new_folder.svg?raw";
import settingsIcon from "@material-symbols/svg-400/rounded/settings.svg?raw";

// The "프로젝트별" (by project) view of the work page. Left: the project list
// (archived ones hidden unless asked; a dropdown on phones). Right: the selected project's dates,
// description, a Timeline of its phases/schedules, its project-level AI notes,
// then each phase (holding its children) and the items outside any phase.
// Its buttons "새 프로젝트" and "추가" (into the selected project) sit in the
// app header (HeaderActions) while this view shows.
// Shown by: Work.

/** The by-project view. `projects` is every project, already sorted by Work. */
export function ByProject({ projects }: { projects: Row[] }) {
  // The project last opened (a deleted one falls back to the first).
  const [selPref, setSelPref] = usePref("work.project");
  const sel = Number(selPref) || null;
  // The project open in ProjectModal: `{}` for a new one, null when closed.
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
  const [showArchived, setShowArchived] = useState(false);
  // Phone layout (styles.css makes .split one column at 760px).
  const narrow = useMediaQuery("(max-width: 760px)");
  const cur = projects.find((p) => p.id === sel) ?? projects.find((p) => !p.archived);
  // The selected project stays listed even when archived and hidden.
  const visible = projects.filter((p) => showArchived || !p.archived || p.id === cur?.id);
  const choose = (id: number) => {
    setSelPref(String(id));
  };
  // Only this project's rows are read from the database.
  // Newest first from the database, so a very large project keeps its recent work.
  const mineRows = useRows("work_logs", { filters: cur ? [{ col: "project_id", op: "=", value: cur.id }] : NONE, order: NEWEST, limit: LIMIT }).rows;
  const { rows: mine, capped } = newest(mineRows);
  const byProject = useMeetings(cur ? [{ col: "project_id", op: "=", value: cur.id }] : NONE).rows;
  const notes = useNotes(mine, byProject);
  const ids = new Set(mine.map((i) => i.id));
  const phases = mine.filter((i) => kindOf(i) === "phase");
  const phaseIds = new Set(phases.map((i) => i.id));
  // Items not inside a phase of this project (no parent, or a parent not loaded).
  const loose = mine.filter((i) => kindOf(i) !== "phase" && !(i.parent_id && phaseIds.has(i.parent_id)));
  // Project-level notes: not inside any item of this project.
  const projectNotes = notes.filter((n) => n.project_id === cur?.id && !(n.work_log_id && ids.has(n.work_log_id)));

  // "추가" menu: a new phase starts on the project's start date when that is
  // still ahead; anything else starts today.
  const pick = async (k: Kind | "ai") => {
    if (!cur) return;
    if (k === "ai") await addAiNote({ projectId: cur.id });
    else await addItem(k, { project_id: cur.id, date: k === "phase" && cur.start_date && cur.start_date > today() ? cur.start_date : today() });
  };

  return (
    <div className="split split-left">
      <HeaderActions>
        {/* Primary only while there is no project yet: then it is the one thing to do. */}
        {/* On phones, like every header button with an icon, it shows only its icon (styles.css). */}
        <button className={`btn ${cur ? "" : "primary"}`} aria-label="새 프로젝트" title="새 프로젝트" onClick={() => setEdit({})}><Icon svg={newFolderIcon} /> <span className="btn-label">새 프로젝트</span></button>
        {cur && <AddMenu className="btn primary" kinds={["phase", "schedule", "log", "ai"]} onPick={pick} />}
      </HeaderActions>
      {/* On a phone the list would come before the project's content (one column),
          so a picker takes its place there. */}
      {narrow ? (
        // projects, not visible: with only archived projects the checkbox must stay to reach them.
        projects.length > 0 && (
          <div className="row" style={{ marginBottom: 4 }}>
            {visible.length > 0 && (
              <select className="grow" aria-label="프로젝트" value={cur?.id ?? ""} onChange={(e) => e.target.value && choose(Number(e.target.value))}>
                {!cur && <option value="">프로젝트 고르기</option>}
                {visible.map((p) => (
                  <option key={p.id} value={p.id}>{p.name}{p.archived ? " (보관됨)" : ""}</option>
                ))}
              </select>
            )}
            <label className="row nowrap small muted"><input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} /> 보관된 것도</label>
          </div>
        )
      ) : (
        <div>
          <div className="section-title">프로젝트</div>
          <div className="list">
            {visible.map((p) => (
              <div key={p.id} className="list-row click" {...pressable(() => choose(p.id))} aria-current={cur?.id === p.id ? "true" : undefined} style={{ background: cur?.id === p.id ? "var(--bg-hover)" : undefined, opacity: p.archived ? 0.5 : 1 }}>
                <span className="dot" style={{ ["--c" as any]: p.color || "#9b9b9b" }} />
                <span className="grow ellipsis">{p.name}</span>
                {p.status && <span className="faint small">{p.status}</span>}
              </div>
            ))}
          </div>
          <label className="row small muted" style={{ marginTop: 8 }}><input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} /> 보관된 프로젝트 보기</label>
        </div>
      )}
      {/* minWidth 0: the grid column must not grow to the cards' widest content
          (date inputs, tool rows), or the page is cut off on a phone. */}
      <div style={{ minWidth: 0 }}>
        {!cur ? (
          <Empty action={<button className="btn primary" onClick={() => setEdit({})}><Icon svg={newFolderIcon} /> 새 프로젝트</button>}>프로젝트를 만들고, 그 안에 세부 단계·업무 일정·업무 기록·AI 노트를 추가해 보세요</Empty>
        ) : (
          <>
            <div className="row" style={{ marginBottom: 6 }}>
              <span className="dot" style={{ ["--c" as any]: cur.color || "#9b9b9b", width: 12, height: 12 }} />
              <h2 style={{ fontSize: 20 }}>{cur.name}</h2>
              {cur.status && <Chip label={cur.status} color={cur.color} />}
              <span className="spacer" />
              <button className="btn sm" onClick={() => setEdit(cur)}><Icon svg={settingsIcon} /> 설정</button>
            </div>
            <div className="row small muted proj-range" style={{ marginBottom: 8 }}>
              전체 일정
              {/* The pair stays on one line (like WorkItem's DateRange) and shrinks to fit. */}
              <span className="row nowrap date-range" style={{ minWidth: 0, maxWidth: "100%" }}>
                <input type="date" aria-label="전체 일정 시작" style={{ minWidth: 0, flexShrink: 1 }} value={cur.start_date ?? ""} onChange={(e) => db.upsert("projects", { id: cur.id, start_date: e.target.value || null })} />
                <span className="faint">~</span>
                <input type="date" aria-label="전체 일정 종료" style={{ minWidth: 0, flexShrink: 1 }} value={cur.end_date ?? ""} min={cur.start_date ?? undefined} onChange={(e) => db.upsert("projects", { id: cur.id, end_date: e.target.value || null })} />
              </span>
            </div>
            {cur.description && <p className="muted" style={{ whiteSpace: "pre-wrap", marginTop: 0 }}>{richPlain(cur.description)}</p>}
            <Capped on={capped} />
            <Timeline project={cur} items={mine} />
            {projectNotes.map((m) => <AiNote key={m.id} m={m} />)}
            {mine.length === 0 && projectNotes.length === 0 && (
              <Empty action={<AddMenu className="btn primary" kinds={["phase", "schedule", "log", "ai"]} onPick={pick} />}>세부 단계(분기), 업무 일정, 업무 기록, AI 노트를 만들 수 있습니다</Empty>
            )}
            {phases.map((ph) => <WorkItem key={ph.id} item={ph} projects={projects} phases={phases} notes={notes} children={mine} />)}
            {loose.length > 0 && phases.length > 0 && <div className="section-title" style={{ marginTop: 18 }}>단계 밖의 업무</div>}
            {loose.map((i) => <WorkItem key={i.id} item={i} projects={projects} phases={phases} notes={notes} />)}
          </>
        )}
      </div>
      {edit && <ProjectModal p={edit} onClose={() => setEdit(null)} />}
    </div>
  );
}
