import { useRef, useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { db, Row } from "../../lib/api";
import { useAutosave, useMediaQuery, useRows } from "../../lib/hooks";
import { daysUntil } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Empty, Field, Modal, PageHeader, SearchBox, Tabs, toast, useDebounced } from "../../components/ui";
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
 * note, due date and attachments.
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
 */
function Due({ due, done }: { due?: string | null; done: boolean }) {
  if (!due) return <span className="faint">-</span>;
  const n = daysUntil(due);
  const date = `${Number(due.slice(5, 7))}/${Number(due.slice(8, 10))}`;
  const tail = done ? "" : n < 0 ? ` · ${-n}일 지남` : n === 0 ? " · 오늘" : n === 1 ? " · 내일" : "";
  return <span style={{ color: done ? undefined : n < 0 ? "var(--danger)" : n <= 1 ? "#d9822b" : undefined }}>{date}{tail}</span>;
}

/**
 * Inline memo editor shown under a row when it is clicked. Title and note are
 * autosaved while typing; the due date and delete are saved at once.
 * `focusTitle`: put the cursor in the title (a task just made without one).
 */
function TaskMemo({ task, focusTitle }: { task: Row; focusTitle?: boolean }) {
  const [d, setD] = useAutosave({ title: task.title ?? "", note: task.note ?? "" }, (v) => db.upsert("tasks", { id: task.id, ...v }));
  return (
    // stopPropagation: clicks while editing stay in the editor (not passed to the list around it).
    <div className="task-memo" onClick={(e) => e.stopPropagation()}>
      <input className="bare task-title-edit" aria-label="할 일 제목" value={d.title} onChange={(e) => setD((x) => ({ ...x, title: e.target.value }))} placeholder="할 일" autoFocus={focusTitle} />
      <RichText value={d.note} onChange={(v) => setD((x) => ({ ...x, note: v }))} placeholder="메모를 적어 두세요" autoFocus={!focusTitle} owner={{ table: "tasks", id: task.id }} />
      <div className="row">
        <label className="row small muted">
          마감일
          <input type="date" value={(task.due_at ?? "").slice(0, 10)} onChange={(e) => db.upsert("tasks", { id: task.id, due_at: e.target.value || null })} />
        </label>
        <span className="spacer" />
        <button className="btn sm danger" onClick={async () => (await confirmDialog("이 할 일을 삭제할까요?", true)) && db.remove("tasks", task.id)}>삭제</button>
      </div>
      <LooseFiles ownerTable="tasks" ownerId={task.id} texts={[d.note]} />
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

/** The checklist page. `openId`: the task unfolded for editing (null = none). */
export default function Tasks() {
  const [tab, setTab] = useChoice("tasks.tab", ["open", "done", "all"] as const, "open");
  const [adding, setAdding] = useState(false);
  const [q, setQ] = useState("");
  const [openId, setOpenId] = useState<number | null>(null);
  // A task added with no title opens with its title field focused.
  const [freshId, setFreshId] = useState<number | null>(null);
  const search = useDebounced(q);
  // The phone layout (styles.css .task-row, max-width 760px) puts each row on two lines.
  const narrow = useMediaQuery("(max-width: 760px)");
  // A task is done when it has a done_at time (null = still open).
  const filters = tab === "open" ? [{ col: "done_at", op: "null" as const }] : tab === "done" ? [{ col: "done_at", op: "notnull" as const }] : [];
  const { rows } = useRows("tasks", { filters, search, order: [["done_at", "asc"], ["due_at", "asc"], ["id", "desc"]], limit: 2000 });
  // Dated tasks first (soonest due on top), then undated ones, newest first.
  // (Open before done; the 완료 tab lists the most recently done first.)
  // Sorted here because SQL would put the undated (null) ones first.
  const sorted = [...rows].sort((a, b) => {
    if (!!a.done_at !== !!b.done_at) return a.done_at ? 1 : -1;
    if (tab === "done") return (b.done_at ?? 0) - (a.done_at ?? 0);
    if (!!a.due_at !== !!b.due_at) return a.due_at ? -1 : 1;
    return (a.due_at ?? "").localeCompare(b.due_at ?? "") || b.id - a.id;
  });

  // Make sure a new task is on screen: not filtered out by the 완료 tab or a search.
  const added = (row: Row, untitled: boolean) => {
    if (tab === "done") setTab("open");
    if (q) setQ("");
    // Saved without a title: unfold it with the title field focused.
    if (untitled) {
      setOpenId(row.id);
      setFreshId(row.id);
    }
  };

  return (
    <div>
      <PageHeader
        title="체크리스트"
        icon={<Icon svg={checklistIcon} />}
        actions={
          <>
            <SearchBox value={q} onChange={setQ} />
            <button className="btn primary" aria-label="할 일 추가" title="할 일 추가" onClick={() => setAdding(true)}><Icon svg={addIcon} /> <span className="btn-label">추가</span></button>
          </>
        }
      />
      {adding && <AddTask onClose={() => setAdding(false)} onAdded={added} />}
      <Tabs value={tab} onChange={setTab} items={[["open", "진행 중"], ["done", "완료"], ["all", "전체"]]} />
      {sorted.length === 0 ? (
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
          {sorted.map((t) => {
            const done = !!t.done_at;
            const opened = openId === t.id;
            return (
              <div key={t.id} className={`task-item ${opened ? "open" : ""}`}>
                <div className="task-row click" onClick={() => setOpenId(opened ? null : t.id)}>
                  {/* A 36px tap area around the box (a near miss must not unfold the row);
                      ticking it must not also unfold the row (stopPropagation). On a phone
                      it spans the row's two lines, as the bare checkbox did (styles.css .task-row > input). */}
                  <label onClick={(e) => e.stopPropagation()} style={{ display: "inline-flex", alignItems: "center", justifyContent: "center", width: 36, height: 36, margin: "-4px -5px", cursor: "pointer", gridRow: narrow ? "1 / span 2" : undefined }}>
                    <input type="checkbox" checked={done} aria-label={`${t.title || "제목 없음"} 완료`} onChange={() => db.upsert("tasks", { id: t.id, done_at: done ? null : Date.now() })} />
                  </label>
                  {/* The keyboard way to unfold: a real button (its click bubbles to the row's). */}
                  <button type="button" className="row-btn task-main" aria-expanded={opened}>
                    <span className={done ? "done-text" : ""}>{t.title || <span className="faint">제목 없음</span>}</span>
                    {t.note && !opened && <span className="faint small ellipsis task-note"><Icon svg={noteIcon} size={14} />{richFirstLine(t.note)}</span>}
                  </button>
                  <span className="task-date" data-label="생성">{created(t.created_at)}</span>
                  {/* A phone row drops an empty "마감 -" line; the PC table keeps the column. */}
                  {(t.due_at || !narrow) && <span className="task-date" data-label="마감"><Due due={t.due_at} done={done} /></span>}
                </div>
                {opened && <TaskMemo key={t.id} task={t} focusTitle={freshId === t.id} />}
              </div>
            );
          })}
        </div>
      )}
      {sorted.length > 0 && <div className="faint small" style={{ marginTop: 10 }}>할 일을 누르면 메모를 적을 수 있습니다.</div>}
    </div>
  );
}
