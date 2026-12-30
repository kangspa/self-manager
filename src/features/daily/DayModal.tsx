import { useId, useRef, useState } from "react";
import { richPlain } from "../../lib/rich";
import { db, Row } from "../../lib/api";
import { useOnce } from "../../lib/hooks";
import { useUnsaved } from "../../lib/unsaved";
import { fmtDate } from "../../lib/date";
import { Chip, confirmDialog, Empty, Modal } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { PresetIcon } from "../../components/EmojiPicker";
import { Icon } from "../../components/Icon";
import noteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";

/**
 * The dialog for one day of 일일 관리: tap a check item to log it as done (tap
 * again to undo), tap a memo item or "자유 메모" to write a short note, and
 * see / delete that day's logs. Every change is written to daily_logs at once;
 * the lists that show the day reload by themselves (useRows / useLoad).
 *
 * Used by: features/daily/Daily.tsx, features/home/widgets/daily.tsx.
 */

/** One day as api.dailyView returns it: preset ids planned for it, and its logs. */
export type Day = { planned: number[]; logs: Row[] };

/** A day with nothing planned or recorded (a day the loaded range has no entry for). */
export const EMPTY_DAY: Day = { planned: [], logs: [] };

/**
 * A daily item as a chip: its emoji icon (if any) and label; `faded` = planned, not done yet.
 * `hideLabel`: only the icon (narrow month cells). Used by: Daily, home widget (daily).
 */
export function PresetChip({ p, size = 16, hideLabel, faded }: { p: Row; size?: number; hideLabel?: boolean; faded?: boolean }) {
  return <Chip label={hideLabel && p.emoji ? "" : p.label} color={p.color} faded={faded} icon={p.emoji ? <PresetIcon emoji={p.emoji} color={p.color} size={size} /> : undefined} />;
}

/** A daily item as a button: dashed = planned, filled with its colour = done. Used by: the day dialog below and Daily (today's row). */
export function PresetButton({ p, done, planned, onClick }: { p: Row; done: boolean; planned: boolean; onClick: () => void }) {
  return (
    <button className={`preset-btn ${done ? "done" : planned ? "planned" : ""}`} style={{ ["--c" as any]: p.color || "var(--accent)" }} aria-pressed={p.kind === "memo" ? undefined : done} onClick={onClick}>
      <PresetIcon emoji={p.emoji} color={p.color} />
      {p.label}
      {/* Marks: a memo item opens a note box; a done check item shows a check
          (its place is kept, so checking never pushes the buttons after it). */}
      {p.kind === "memo" && <Icon svg={noteIcon} size={18} label="메모 항목" />}
      {p.kind !== "memo" && <Icon svg={checkIcon} size={18} label="완료" style={{ visibility: done ? undefined : "hidden" }} />}
    </button>
  );
}

/**
 * Checks (or unchecks) a check item on a day: deletes its log if there is one,
 * otherwise adds one. `logs` = what the screen shows, so what the press meant; the rows are
 * read again, and a second press while the first is being written is ignored (a quick double
 * tap would record the item twice). Two devices can each have ticked it: unticking takes both.
 * A written note is never deleted without asking.
 * Used by: the day dialog below, Daily (today's items) and features/home/widgets/daily.tsx.
 */
export async function toggleCheck(date: string, presetId: number, logs: Row[]) {
  const key = `${date}|${presetId}`;
  if (ticking.has(key)) return;
  ticking.add(key);
  try {
    const untick = logs.some((l) => l.preset_id === presetId);
    const now = await db.list("daily_logs", { filters: [{ col: "date", op: "=", value: date }, { col: "preset_id", op: "=", value: presetId }] });
    if (!untick) {
      if (!now.length) await db.upsert("daily_logs", { date, preset_id: presetId, done: 1 });
      return;
    }
    // Notes stay as long as a plain check can be taken. An item can also hold only notes (it was a
    // memo item before its kind was changed in 설정); taking one of those asks, like the list's 삭제.
    const plain = now.filter((l) => !l.note);
    if (!plain.length && now.length && !(await confirmDialog(`이 항목에 적은 메모를 지울까요?\n\n${richPlain(now[0].note).slice(0, 80)}`, true))) return;
    for (const l of plain.length ? plain : now.slice(0, 1)) await db.remove("daily_logs", l.id);
  } finally {
    ticking.delete(key);
  }
}
const ticking = new Set<string>();

/**
 * One day's record: check items, memo items and free memos. Also opened from the home widget.
 * `day` comes from the opener (it reloads after each write), `presets` are the
 * active items (the buttons), `all` the hidden ones too (what the logs are called).
 */
export function DayModal({ date, day, presets, all, onClose }: { date: string; day: Day; presets: Row[]; all: Row[]; onClose: () => void }) {
  // The note being written: undefined = no note box, null = a free memo,
  // a number = a memo for that preset.
  const [memoFor, setMemoFor] = useState<number | null | undefined>(undefined);
  const [note, setNote] = useState("");
  const pending = memoFor !== undefined && !!note.trim();
  useUnsaved(pending);
  // Asks before a note being typed is dropped. (Modal's own question, `form`, would miss a text
  // pasted in one go.) A second Esc can come before the question is on screen: it does not ask again.
  const asking = useRef(false);
  const mayDrop = async () => {
    if (!pending) return true;
    if (asking.current) return false;
    asking.current = true;
    try {
      return await confirmDialog("적던 메모를 저장하지 않고 버릴까요?", true, "버리기");
    } finally {
      asking.current = false;
    }
  };
  const noteLabelId = useId();
  const logsOf = (pid: number) => day.logs.filter((l) => l.preset_id === pid);

  // Opens the note box for memo item `id` (null = a free memo); pressed again, it keeps the text.
  const openNote = async (id: number | null) => {
    if (memoFor === id || !(await mayDrop())) return;
    setMemoFor(id);
    setNote("");
  };
  // A memo item opens the note box; a check item is checked/unchecked at once.
  const toggle = (p: Row) => (p.kind === "memo" ? openNote(p.id) : toggleCheck(date, p.id, day.logs));
  // A note is a log with `note` set (preset_id null for a free memo).
  const saveNote = useOnce(async () => {
    if (!note.trim()) return;
    await db.upsert("daily_logs", { date, preset_id: memoFor ?? null, done: 1, note: note.trim() });
    setMemoFor(undefined);
    setNote("");
  });
  const noteBox = useRef<HTMLDivElement>(null);
  const close = async () => {
    // On Esc the dialog has let go of the focus. It takes it back before the question, which
    // returns it there: after 취소, Tab must not walk through the page behind.
    if (pending && document.activeElement === document.body) noteBox.current?.closest<HTMLElement>("[role=dialog]")?.focus({ preventScroll: true });
    if (await mayDrop()) onClose();
  };
  // 완료 also stores the note still in the box (not stored: it throws, and the dialog stays).
  const finish = async () => {
    if (pending) await saveNote();
    onClose();
  };

  return (
    // steady (and .day-log on a PC): checks and notes change the content's height, not the dialog's.
    <Modal open steady onClose={close} title={`${fmtDate(date)} 기록`} footer={<button className="btn primary" onClick={finish}>완료</button>}>
      <p className="muted small" style={{ marginTop: 0 }}>눌러서 이 날 한 일로 기록합니다. 점선 항목은 이 날 하기로 정해 둔 일입니다.</p>
      <div className="preset-pick">
        {presets.map((p) => {
          const done = logsOf(p.id).length > 0;
          const planned = day.planned.includes(p.id);
          return (
            <PresetButton key={p.id} p={p} done={done} planned={planned} onClick={() => toggle(p)} />
          );
        })}
        <button className="preset-btn" onClick={() => openNote(null)}><Icon svg={addIcon} size={18} /> 자유 메모</button>
      </div>
      {memoFor !== undefined && (
        <div ref={noteBox} className="section" style={{ marginTop: 14 }}>
          <div className="field-label" id={noteLabelId}>{memoFor ? presets.find((p) => p.id === memoFor)?.label : "자유 메모"}</div>
          {/* RichText takes no label of its own; the group names it after the caption. */}
          <div role="group" aria-labelledby={noteLabelId}>
            <RichText value={note} onChange={setNote} autoFocus placeholder="무엇을 했는지 짧게" owner={undefined} />
          </div>
          {/* Same order as the dialog footers: 취소, then the main action on the right. */}
          <div className="row" style={{ marginTop: 6, justifyContent: "flex-end" }}>
            <button className="btn sm" onClick={() => setMemoFor(undefined)}>취소</button>
            <button className="btn primary sm" onClick={saveNote}>추가</button>
          </div>
        </div>
      )}
      <div className="section day-log">
        <div className="section-title">이 날의 기록</div>
        {day.logs.length === 0 && <Empty>아직 기록이 없습니다</Empty>}
        {day.logs.map((l) => {
          const p = all.find((x) => x.id === l.preset_id);
          return (
            <div key={l.id} className="list-row">
              <PresetIcon emoji={p?.emoji} color={p?.color || "#9b9b9b"} />
              <div className="grow">
                <b>{p?.label ?? "메모"}</b>
                {l.note && <div className="small" style={{ whiteSpace: "pre-wrap" }}>{richPlain(l.note)}</div>}
              </div>
              <span className="meta">{new Date(l.created_at).toTimeString().slice(0, 5)}</span>
              {/* A plain check is undone in one tap (tapping the item again restores it); a note asks first. */}
              <button
                className="icon-btn danger"
                onClick={async () => {
                  if (l.note && !(await confirmDialog("이 메모를 지울까요?", true))) return;
                  await db.remove("daily_logs", l.id);
                }}
                aria-label={`${p?.label ?? "메모"} 기록 삭제`}
                title="기록 삭제"
              >
                <Icon svg={deleteIcon} size={20} />
              </button>
            </div>
          );
        })}
      </div>
    </Modal>
  );
}
