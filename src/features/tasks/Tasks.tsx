import { memo, useEffect, useRef, useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { db, Row } from "../../lib/api";
import { useAutosave, useMediaQuery, useRows } from "../../lib/hooks";
import { daysUntil, relTs } from "../../lib/date";
import { useLinkQuery } from "../../lib/links";
import { isAndroid } from "../../lib/platform";
import { DayBox } from "../../components/DayBox";
import { useHeldRows } from "../../lib/heldRows";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Empty, Field, Modal, PageHeader, run, SearchBox, Tabs, toast, useDebounced } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { richFirstLine } from "../../lib/rich";
import { Icon } from "../../components/Icon";
import checklistIcon from "@material-symbols/svg-400/rounded/checklist.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import noteIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";

/**
 * The checklist page (route "/tasks"): the header's add button (a dialog with
 * title + optional due date), tabs 진행 중 / 완료 / 전체 (remembered as a synced preference), and the
 * task table. Clicking a row unfolds TaskMemo under it to edit the title,
 * note, due date and attachments; several can be open at once (closing another
 * one above would pull the pressed row away).
 * The list keeps its order, and a task ticked or unticked its place, until
 * another tab or search is chosen or the page is left (useHeldRows).
 *
 * Used by: app/App.tsx (route). The home "할 일" widget reads the same table.
 */

/** "11/22" from a created_at timestamp ("24.11/22" when not this year). */
const created = (ms: number) => {
  const d = new Date(ms);
  return `${d.getFullYear() !== new Date().getFullYear() ? `${String(d.getFullYear()).slice(2)}.` : ""}${d.getMonth() + 1}/${d.getDate()}`;
};

/**
 * The due-date cell: "M/D", plus "N일 지남" / "오늘" / "내일" for open tasks,
 * colored red when overdue and orange when due today or tomorrow.
 * `keepRoom`: a task ticked just now keeps the tail's room (invisible), so its
 * title does not wrap differently.
 */
function Due({ due, done, keepRoom }: { due?: string | null; done: boolean; keepRoom?: boolean }) {
  if (!due) return <span className="faint">-</span>;
  const n = daysUntil(due);
  const date = `${Number(due.slice(5, 7))}/${Number(due.slice(8, 10))}`;
  const tail = n < 0 ? ` · ${-n}일 지남` : n === 0 ? " · 오늘" : n === 1 ? " · 내일" : "";
  return <span style={{ color: done ? undefined : n < 0 ? "var(--danger)" : n <= 1 ? "var(--warn)" : undefined }}>{date}{(!done || keepRoom) && <span style={done ? { visibility: "hidden" } : undefined}>{tail}</span>}</span>;
}

/**
 * Inline memo editor shown under a row when it is clicked. Title and note are
 * autosaved while typing; the due date and delete are saved at once.
 * `focus`: what gets the cursor when it appears. "title" is for a task just made
 * without one, "note" for one just opened (not on Android, where the on-screen
 * keyboard would take half the window from someone who only looks at a task).
 */
function TaskMemo({ task, focus }: { task: Row; focus?: "title" | "note" }) {
  const [d, setD] = useAutosave({ title: task.title ?? "", note: task.note ?? "" }, (v) => db.upsert("tasks", { id: task.id, ...v }));
  return (
    // stopPropagation: clicks while editing stay in the editor (not passed to the list around it).
    <div className="task-memo" onClick={(e) => e.stopPropagation()}>
      <input className="bare task-title-edit" aria-label="할 일 제목" value={d.title} onChange={(e) => setD((x) => ({ ...x, title: e.target.value }))} placeholder="할 일" autoFocus={focus === "title"} />
      <RichText value={d.note} onChange={(v) => setD((x) => ({ ...x, note: v }))} placeholder="메모를 적어 두세요" autoFocus={focus === "note" && !isAndroid} owner={{ table: "tasks", id: task.id }} />
      <div className="row">
        <label className="row small muted">
          마감일
          <DayBox value={(task.due_at ?? "").slice(0, 10)} onChange={(v) => db.upsert("tasks", { id: task.id, due_at: v || null })} />
        </label>
        <span className="spacer" />
        <button className="btn sm danger" onClick={async () => (await confirmDialog("이 할 일을 삭제할까요?", true)) && db.remove("tasks", task.id)}>삭제</button>
      </div>
      <LooseFiles ownerTable="tasks" ownerId={task.id} texts={[d.note]} />
      <div className="faint small">자동 저장됨 · {relTs(task.updated_at)}</div>
    </div>
  );
}

/**
 * The "할 일 추가" dialog (the header's add button): title and optional due
 * date. `onAdded` gets the saved row (`untitled`: saved with no title, so the
 * page unfolds it for editing).
 */
function AddTask({ onClose, onAdded }: { onClose: () => void; onAdded: (row: Row, untitled: boolean) => void }) {
  const [title, setTitle] = useState("");
  const [due, setDue] = useState("");
  // Enter pressed while a Korean syllable is still being composed only ends the
  // composition; remember it and add once the composition is committed. Some
  // browsers then also send a plain Enter, so a second add right after one is
  // ignored. The input's own value is used: React state can lag behind the IME.
  const pendingEnter = useRef(false);
  const lastAdd = useRef(0);
  const titleEl = useRef<HTMLInputElement>(null);
  const add = async () => {
    if (Date.now() - lastAdd.current < 400) return;
    lastAdd.current = Date.now();
    const t = (titleEl.current?.value ?? title).trim();
    try {
      const row = await db.upsert("tasks", { title: t, due_at: due || null });
      onClose();
      onAdded(row, !t);
    } catch (e) {
      toast(`추가하지 못했습니다: ${e}`, "error");
    }
  };
  return (
    <Modal
      open
      form
      onClose={onClose}
      title="할 일 추가"
      footer={
        <>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={add}>추가</button>
        </>
      }
    >
      <div>
        <Field label="할 일">
          <input
            ref={titleEl}
            value={title}
            autoFocus
            enterKeyHint="done"
            placeholder="무엇을 할까요?"
            onChange={(e) => setTitle(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              // An empty Enter does nothing (the 추가 button can still add a
              // blank task to fill in).
              if (e.nativeEvent.isComposing) pendingEnter.current = true;
              else if (e.currentTarget.value.trim()) add();
            }}
            onCompositionEnd={() => {
              if (pendingEnter.current) {
                pendingEnter.current = false;
                add();
              }
            }}
          />
        </Field>
        <Field label="마감일 (선택)">
          <input
            type="date"
            value={due}
            onChange={(e) => setDue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              if (titleEl.current?.value.trim()) add();
            }}
          />
        </Field>
      </div>
    </Modal>
  );
}

/** The first line of a task's note, parsed again only when the note changed (typing redraws all rows). */
const NoteLine = memo(({ note }: { note: string }) => <>{richFirstLine(note)}</>);

/** The checklist page. `openIds`: the tasks unfolded for editing. */
export default function Tasks() {
  const [tab, setTab] = useChoice("tasks.tab", ["open", "done", "all"] as const, "open");
  const [adding, setAdding] = useState(false);
  const [q, setQ] = useState("");
  const [openIds, setOpenIds] = useState<ReadonlySet<number>>(new Set());
  // Which open task takes the cursor when its editor appears: the one just opened
  // or added. Editors that only come back with a tab or search must not take it.
  const [focus, setFocus] = useState<{ id: number; at: "title" | "note" } | null>(null);
  const search = useDebounced(q);
  // The phone layout (styles.css .task-row, max-width 760px) puts each row on two lines.
  const narrow = useMediaQuery("(max-width: 760px)");
  // A task is done when it has a done_at time (null = still open).
  const filters = tab === "open" ? [{ col: "done_at", op: "null" as const }] : tab === "done" ? [{ col: "done_at", op: "notnull" as const }] : [];
  // What a full list leaves out are the oldest finished ones in 완료. (In 전체 it is the newest finished
  // ones, never an open one: that tab reads as many as the database gives.)
  const { rows, fresh } = useRows("tasks", {
    filters,
    search,
    order: tab === "done" ? [["done_at", "desc"], ["id", "desc"]] : [["done_at", "asc"], ["due_at", "asc"], ["id", "desc"]],
    limit: tab === "all" ? 5000 : 2000,
  });
  // Dated tasks first (soonest due on top), then undated ones, newest first.
  // (Open before done; the 완료 tab lists the most recently done first.)
  // Sorted here because SQL would put the undated (null) ones first.
  const sorted = [...rows].sort((a, b) => {
    if (!!a.done_at !== !!b.done_at) return a.done_at ? 1 : -1;
    if (tab === "done") return (b.done_at ?? 0) - (a.done_at ?? 0);
    if (!!a.due_at !== !!b.due_at) return a.due_at ? -1 : 1;
    return (a.due_at ?? "").localeCompare(b.due_at ?? "") || b.id - a.id;
  });
  const { rows: list, keep } = useHeldRows("tasks", sorted, `${tab}|${search}`, fresh);
  /** Ticks or unticks a task: saved at once, while its row stays where it is. */
  const tick = async (t: Row) => {
    const done_at = t.done_at ? null : Date.now();
    keep({ ...t, done_at });
    // Not saved (run says why): show the row as it is stored again.
    if (!(await run(() => db.upsert("tasks", { id: t.id, done_at })))) keep(t);
  };
  const toggleOpen = (t: Row) => {
    // An open task stays too when its new title no longer matches the search.
    if (!openIds.has(t.id)) {
      keep(t);
      setFocus({ id: t.id, at: "note" });
    }
    setOpenIds((s) => {
      const next = new Set(s);
      if (!next.delete(t.id)) next.add(t.id);
      return next;
    });
  };

  // link.task(id) (a home widget) unfolds that task and brings it into view; link.newTask opens the add dialog.
  const [target, setTarget] = useState<number | null>(null);
  useLinkQuery("/tasks", (query) => {
    if (query.get("new")) return setAdding(true);
    const id = Number(query.get("open"));
    if (!id) return false;
    void run(async () => {
      const t = await db.get("tasks", id);
      if (!t) throw new Error("할 일을 찾을 수 없습니다 (지워졌을 수 있습니다)");
      setTab(t.done_at ? "done" : "open");
      setQ("");
      setOpenIds(new Set([id]));
      setFocus(null);
      setTarget(id);
    });
  });
  const shown = target !== null && list.some((t) => t.id === target);
  useEffect(() => {
    if (!shown) return;
    document.getElementById(`task-${target}`)?.scrollIntoView({ block: "center" });
    setTarget(null);
  }, [shown, target]);

  // Make sure a new task is on screen: not filtered out by the 완료 tab or a search.
  const added = (row: Row, untitled: boolean) => {
    if (tab === "done") setTab("open");
    if (q) setQ("");
    // Saved without a title: unfold it with the title field focused.
    if (untitled) {
      setOpenIds((s) => new Set(s).add(row.id));
      setFocus({ id: row.id, at: "title" });
    }
  };

  return (
    <div>
      <PageHeader
        title="체크리스트"
        icon={<Icon svg={checklistIcon} />}
        actions={
          <>
            <SearchBox value={q} onChange={(v) => { setFocus(null); setQ(v); }} />
            <button className="btn primary" aria-label="할 일 추가" title="할 일 추가" onClick={() => setAdding(true)}><Icon svg={addIcon} /> <span className="btn-label">할 일 추가</span></button>
          </>
        }
      />
      {adding && <AddTask onClose={() => setAdding(false)} onAdded={added} />}
      <Tabs value={tab} onChange={(v) => { setFocus(null); setTab(v); }} items={[["open", "진행 중"], ["done", "완료"], ["all", "전체"]]} />
      {/* "Nothing here" only once this tab's own rows are read. */}
      {list.length === 0 ? fresh && (
        <Empty action={!search && tab !== "done" && <button className="btn primary" onClick={() => setAdding(true)}>할 일 추가</button>}>
          {search ? "검색 결과가 없습니다" : tab === "done" ? "완료한 할 일이 없습니다" : "할 일이 없습니다"}
        </Empty>
      ) : (
        <div className="task-list">
          <div className="task-row task-head">
            <span>완료</span>
            <span>할 일</span>
            <span>생성일</span>
            <span>마감일</span>
          </div>
          {list.map((t) => {
            const done = !!t.done_at;
            const opened = openIds.has(t.id);
            return (
              <div key={t.id} id={`task-${t.id}`} className={`task-item ${opened ? "open" : ""}`}>
                <div className="task-row click" onClick={() => toggleOpen(t)}>
                  {/* A 36px tap area around the box (a near miss must not unfold the row);
                      ticking it must not also unfold the row (stopPropagation). On a phone
                      it spans the row's two lines, as the title does. The margins put the box on the
                      title's first line, which stays put when the row's height changes. */}
                  <label onClick={(e) => e.stopPropagation()} style={{ display: "inline-flex", alignItems: "center", justifyContent: "center", width: 36, height: 36, margin: "-7px -5px", cursor: "pointer", gridRow: narrow ? "1 / span 2" : undefined }}>
                    <input type="checkbox" checked={done} aria-label={`${t.title || "제목 없음"} 완료`} onChange={() => tick(t)} />
                  </label>
                  {/* The keyboard way to unfold: a real button (its click bubbles to the row's). */}
                  <button type="button" className="row-btn task-main" aria-expanded={opened}>
                    {/* One line while open: the title typed below must not wrap here and push its own box down. */}
                    <span className={`${done ? "done-text" : ""} ${opened ? "ellipsis" : ""}`}>{t.title || <span className="faint">제목 없음</span>}</span>
                    {t.note && !opened && <span className="faint small ellipsis task-note"><Icon svg={noteIcon} size={14} /><NoteLine note={t.note} /></span>}
                  </button>
                  <span className="task-date" data-label="생성">{created(t.created_at)}</span>
                  {/* A phone row drops an empty "마감 -" line; the PC table keeps the column. An open
                      phone row keeps the line's room: a day set below must not push the box it is set in. */}
                  {(t.due_at || !narrow || opened) && <span className="task-date" data-label="마감" style={narrow && !t.due_at ? { visibility: "hidden" } : undefined}><Due due={t.due_at} done={done} keepRoom={tab === "open"} /></span>}
                </div>
                {opened && <TaskMemo key={t.id} task={t} focus={focus?.id === t.id ? focus.at : undefined} />}
              </div>
            );
          })}
        </div>
      )}
      {list.length > 0 && <div className="faint small" style={{ marginTop: 10 }}>할 일을 누르면 메모를 적을 수 있습니다.</div>}
    </div>
  );
}
