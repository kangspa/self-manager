import { KeyboardEvent, ReactNode, useEffect, useRef, useState } from "react";
import { richNoteIds } from "../../lib/rich";
import { api, db, Row } from "../../lib/api";
import { useAutosave } from "../../lib/hooks";
import { fmtDate, today } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, useEscLayer } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { Icon } from "../../components/Icon";
import { AiNote } from "./AiNote";
import folderIcon from "@material-symbols/svg-400/rounded/folder.svg?raw";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";
import editNoteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";
import openIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";
import closedIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_right.svg?raw";

// Work items: the rows of `work_logs`, three kinds in one table (`kind`):
//   phase    (세부 단계) a period of a project that holds other items,
//   schedule (업무 일정) a planned task with a date range and status,
//   log      (업무 기록) a record of one day's work.
// The tree is at most two levels: project -> phase -> schedule/log
// (`parent_id` points at the phase). Any item can hold AI notes.
// This file has the kind constants, create helpers, the "추가" menu and the
// WorkItem card. Used by: ByDate, ByProject, SearchResults, Timeline,
// ProjectModal (STATUSES).

// Re-exported so the views can take AiNote from here along with WorkItem.
export { AiNote };

export type Kind = "phase" | "schedule" | "log";
/** Icon (a Material Symbol's raw SVG, drawn with <Icon>) and Korean label of each kind. */
export const KIND: Record<Kind, { icon: string; label: string }> = {
  phase: { icon: folderIcon, label: "세부 단계" },
  schedule: { icon: calendarIcon, label: "업무 일정" },
  log: { icon: editNoteIcon, label: "업무 기록" },
};

/** Status choices for projects, phases and schedules: planned, in progress, done, on hold. */
export const STATUSES = ["예정", "진행", "완료", "보류"];
const STATUS_COLOR: Record<string, string> = { 예정: "#9b9b9b", 진행: "#4b8bf5", 완료: "#3bb273", 보류: "#f5a623" };

/** The item's kind; any other or missing value counts as "log". */
export const kindOf = (r: Row): Kind => (r.kind === "phase" || r.kind === "schedule" ? r.kind : "log");

/**
 * Create a work item and return it (untitled, so its card opens for typing).
 * Phases and schedules start as 예정 (planned); logs have no status.
 * Used by: ByDate, ByProject, WorkItem (adding inside a phase).
 */
export function addItem(kind: Kind, fields: { project_id?: number | null; parent_id?: number | null; date?: string }) {
  return db.upsert("work_logs", {
    kind,
    title: "",
    date: fields.date ?? today(),
    project_id: fields.project_id ?? null,
    parent_id: fields.parent_id ?? null,
    status: kind === "log" ? null : "예정",
  });
}

/**
 * Create an AI note attached to an item (or to a project when `item` is null).
 * Its date: `owner.date` if given, else today for an item dated today or
 * earlier, else the item's future date. The note starts as "recorded" (no audio yet).
 * Used by: ByDate, ByProject, WorkItem (menu and the "/" note block in the text).
 */
export async function addAiNote(owner: { item?: Row | null; projectId?: number | null; date?: string }) {
  const it = owner.item;
  return db.upsert("meetings", {
    title: `${it?.title ? `${it.title} ` : ""}AI 노트`,
    date: owner.date ?? (it?.date && it.date <= today() ? today() : it?.date) ?? today(),
    work_log_id: it?.id ?? null,
    project_id: owner.projectId ?? it?.project_id ?? null,
    status: "recorded",
  });
}

/**
 * Move an item to another project together with what it holds: a phase's
 * children follow it, and every AI note inside goes along. Done in one database
 * transaction, so nothing is left behind whatever the number of rows.
 */
const moveToProject = (item: Row, projectId: number | null) => api.workMove(item.id, projectId);

/** Change an item's kind. Only phases hold items, so a phase with children asks first (they move up). */
async function changeKind(item: Row, kind: Kind) {
  if (kindOf(item) === "phase" && kind !== "phase") {
    const n = (await db.list("work_logs", { filters: [{ col: "parent_id", op: "=", value: item.id }], limit: 5000 })).length;
    if (n && !(await confirmDialog(`이 단계 안의 항목 ${n}개는 단계 밖(프로젝트 바로 아래)으로 옮겨집니다. 바꿀까요?`))) return;
  }
  // The database keeps the tree two levels deep (a phase never has a parent).
  await db.upsert("work_logs", { id: item.id, kind, ...(kind === "log" ? { end_date: null } : {}), ...(kind === "phase" ? { parent_id: null } : {}) });
}

/**
 * The "추가" button: with one kind it adds that kind directly; with several
 * it opens a small pop-up list (a transparent backdrop closes it on outside
 * click). `onPick` gets the chosen kind, or "ai" for an AI note.
 * `className` is the button's classes: small inside a card (default), the
 * primary "btn primary" when placed in the app header (ByDate, ByProject).
 */
export function AddMenu({ label = <><Icon svg={addIcon} /> 추가</>, kinds, onPick, className = "btn sm" }: { label?: ReactNode; kinds: (Kind | "ai")[]; onPick: (k: Kind | "ai") => void; className?: string }) {
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLSpanElement>(null);
  // Close and give focus back to the button (Esc, outside click).
  const close = () => {
    setOpen(false);
    btn.current?.focus();
  };
  // Esc closes only this list, not a dialog underneath it.
  useEscLayer(open, close);
  // Focus the first choice when the list opens, so arrows / Tab start there.
  useEffect(() => {
    if (open) pop.current?.querySelector("button")?.focus();
  }, [open]);
  if (kinds.length === 1) return <button className={className} onClick={() => onPick(kinds[0])}>{label}</button>;
  // ↑ / ↓ move between the choices.
  const arrows = (e: KeyboardEvent<HTMLSpanElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = [...(pop.current?.querySelectorAll("button") ?? [])];
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(i + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
  };
  return (
    <span className="add-menu">
      <button ref={btn} className={className} onClick={() => setOpen(!open)} aria-expanded={open} aria-haspopup="true">{label}</button>
      {open && (
        <>
          <span className="add-menu-back" onClick={close} />
          <span className="add-menu-pop" ref={pop} onKeyDown={arrows}>
            {kinds.map((k) => (
              <button key={k} onClick={() => { setOpen(false); onPick(k); }}>
                {k === "ai" ? <><Icon svg={micIcon} /> AI 노트 (회의 녹음·요약)</> : <><Icon svg={KIND[k].icon} /> {KIND[k].label}</>}
              </button>
            ))}
          </span>
        </>
      )}
    </span>
  );
}

/** Start (and, unless `single`, end) date inputs, saved straight to the item. The start date cannot be cleared. */
function DateRange({ item, single }: { item: Row; single: boolean }) {
  const set = (k: "date" | "end_date", v: string) => {
    if (k === "date" && !v) return;
    const row: Record<string, unknown> = { id: item.id, [k]: v || null };
    // Keep the range in order.
    if (k === "date" && item.end_date && v > item.end_date) row.end_date = v;
    if (k === "end_date" && v && v < item.date) row.end_date = item.date;
    db.upsert("work_logs", row);
  };
  // The CSS widths (152px on phones) are a preferred size: minWidth 0 lets the
  // pair shrink to fit a narrow (or nested) card instead of spilling out of it.
  const fit = { minWidth: 0, flexShrink: 1 };
  return (
    <span className="row nowrap date-range" style={{ minWidth: 0, maxWidth: "100%" }}>
      <input type="date" style={fit} value={item.date ?? ""} onChange={(e) => set("date", e.target.value)} aria-label="시작일" />
      {!single && (
        <>
          <span className="faint">~</span>
          <input type="date" style={fit} value={item.end_date ?? ""} min={item.date} onChange={(e) => set("end_date", e.target.value)} aria-label="종료일" />
        </>
      )}
    </span>
  );
}

/**
 * A work item card. Phases list their children (and can add more inside);
 * every item can hold AI notes. `projects`/`phases` feed the move selects.
 *
 * Props: `notes` = every loaded AI note (this card picks its own by
 * work_log_id); `children` = a list of items that may include this phase's
 * children (ByProject passes all of the project's items; the card filters by
 * parent_id; it is passed as a normal prop, not as nested JSX); `showProject` adds the project select (views that mix projects).
 * Folded it shows one line (icon, title, status, dates, counts); unfolded, the
 * dates / status / kind / project / phase selects, delete, the rich-text body
 * (autosaved with title and tags), AI notes and, for a phase, its children.
 * Deleting moves its children and notes up a level (`delete` in src-tauri/src/db.rs).
 */
export function WorkItem({ item, projects, phases, notes, children, showProject, openByDefault, nested, focus }: {
  item: Row;
  projects: Row[];
  phases: Row[];
  notes: Row[];
  children?: Row[];
  showProject?: boolean;
  openByDefault?: boolean;
  /** Set on children: they never render children of their own (the tree is two levels). */
  nested?: boolean;
  /** The item a link opened (a home widget): shown open and scrolled to. */
  focus?: boolean;
}) {
  const kind = kindOf(item);
  // A new (untitled) item starts open so the title can be typed at once.
  const [open, setOpen] = useState(!!openByDefault || !item.title || !!focus);
  const box = useRef<HTMLDivElement>(null);
  // A linked item: open it, scroll it into view, and briefly highlight it ("flash" CSS class).
  useEffect(() => {
    if (!focus) return;
    setOpen(true);
    box.current?.scrollIntoView({ block: "center" });
    box.current?.classList.add("flash");
  }, [focus]);
  const [d, setD] = useAutosave({ title: item.title ?? "", body: item.body ?? "", tags: item.tags ?? "" }, (v) => db.upsert("work_logs", { id: item.id, ...v }));
  // Phases this item could be moved into: those of its own project.
  const projPhases = phases.filter((p) => p.project_id === item.project_id && p.id !== item.id);
  const project = projects.find((p) => p.id === item.project_id);
  const myNotes = notes.filter((n) => n.work_log_id === item.id);
  // Notes placed in the text show there; the rest are listed under it.
  const placed = new Set(richNoteIds(d.body));
  const listedNotes = myNotes.filter((n) => !placed.has(n.id));
  const kids = kind === "phase" && !nested ? (children ?? []).filter((c) => c.parent_id === item.id && c.id !== item.id && kindOf(c) !== "phase") : [];

  // "이 단계에 추가" / "AI 노트": a new child starts on the phase's date.
  const pick = async (k: Kind | "ai") => {
    if (k === "ai") await addAiNote({ item });
    else await addItem(k, { project_id: item.project_id, parent_id: item.id, date: item.date });
    setOpen(true);
  };

  return (
    <div ref={box} className={`work-item kind-${kind} ${open ? "open" : ""}`} style={{ ["--c" as any]: project?.color || "var(--line)" }}>
      <div className="work-item-head">
        <button className="icon-btn" onClick={() => setOpen(!open)} aria-expanded={open} aria-label={open ? "접기" : "펼치기"}><Icon svg={open ? openIcon : closedIcon} size={20} /></button>
        {/* `label` also gives the hover tooltip (an SVG <title>). */}
        <Icon svg={KIND[kind].icon} label={KIND[kind].label} />
        <input className="bare grow work-item-title" aria-label={`${KIND[kind].label} 제목`} placeholder={`${KIND[kind].label} 제목`} value={d.title} onChange={(e) => setD((x) => ({ ...x, title: e.target.value }))} />
        {item.status && <span className="chip" style={{ ["--c" as any]: STATUS_COLOR[item.status] ?? "#9b9b9b" }}>{item.status}</span>}
        {/* One wrapper (display: contents on PC) so the phone can line these up under the title. */}
        {!open && (
          <span className="work-item-sub">
            <span className="faint small nowrap">{fmtDate(item.date)}{item.end_date && item.end_date !== item.date ? ` ~ ${fmtDate(item.end_date)}` : ""}</span>
            {myNotes.length > 0 && <span className="faint small nowrap" title={`AI 노트 ${myNotes.length}개`}><Icon svg={micIcon} />{myNotes.length}</span>}
            {kids.length > 0 && <span className="faint small">하위 {kids.length}</span>}
          </span>
        )}
      </div>
      {open && (
        <div className="work-item-body">
          <div className="row work-item-meta">
            <DateRange item={item} single={kind === "log"} />
            {kind !== "log" && (
              <select value={item.status ?? ""} onChange={(e) => db.upsert("work_logs", { id: item.id, status: e.target.value || null })} style={{ width: 90 }} aria-label="상태">
                <option value="">상태</option>
                {STATUSES.map((s) => <option key={s} value={s}>{s}</option>)}
              </select>
            )}
            <select value={kind} onChange={(e) => changeKind(item, e.target.value as Kind)} style={{ width: 110 }} aria-label="종류">
              {(Object.keys(KIND) as Kind[]).map((k) => <option key={k} value={k}>{KIND[k].label}</option>)}
            </select>
            {showProject && (
              <select value={item.project_id ?? ""} onChange={(e) => moveToProject(item, e.target.value ? Number(e.target.value) : null)} style={{ width: 140 }} aria-label="프로젝트">
                <option value="">프로젝트 없음</option>
                {projects.filter((p) => !p.archived || p.id === item.project_id).map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
              </select>
            )}
            {kind !== "phase" && projPhases.length > 0 && (
              <select value={item.parent_id ?? ""} onChange={(e) => db.upsert("work_logs", { id: item.id, parent_id: e.target.value ? Number(e.target.value) : null })} style={{ width: 140 }} aria-label="단계">
                <option value="">단계 없음</option>
                {projPhases.map((p) => <option key={p.id} value={p.id}>{p.title || "제목 없음"}</option>)}
              </select>
            )}
            <span className="spacer" />
            <button className="icon-btn danger" aria-label={`${d.title || KIND[kind].label} 삭제`} title="삭제" onClick={async () => (await confirmDialog(kids.length || myNotes.length ? "이 항목을 삭제할까요? 안에 있던 항목과 AI 노트는 한 단계 위로 옮겨집니다." : "이 항목을 삭제할까요?", true)) && db.remove("work_logs", item.id)}><Icon svg={deleteIcon} size={20} /></button>
          </div>
          <RichText value={d.body} onChange={(v) => setD((x) => ({ ...x, body: v }))} placeholder={kind === "phase" ? "이 단계의 목표, 범위…" : "한 일, 이슈, 다음 할 일…"} owner={{ table: "work_logs", id: item.id }} onAiNote={async () => (await addAiNote({ item })).id} />
          <input className="bare small" style={{ width: "100%", color: "var(--text-soft)" }} aria-label="태그" placeholder="#태그 (쉼표로 구분)" value={d.tags} onChange={(e) => setD((x) => ({ ...x, tags: e.target.value }))} />
          {listedNotes.map((m) => <AiNote key={m.id} m={m} />)}
          {kind === "phase" && (
            <div className="work-children">
              {kids.map((c) => <WorkItem key={c.id} item={c} projects={projects} phases={phases} notes={notes} nested />)}
            </div>
          )}
          <div className="row">
            <AddMenu kinds={kind === "phase" ? ["schedule", "log", "ai"] : ["ai"]} label={kind === "phase" ? <><Icon svg={addIcon} /> 이 단계에 추가</> : <><Icon svg={micIcon} /> AI 노트 추가</>} onPick={pick} />
          </div>
          <LooseFiles ownerTable="work_logs" ownerId={item.id} texts={[d.body]} />
        </div>
      )}
    </div>
  );
}
