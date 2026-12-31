import { ReactNode, useEffect, useId, useRef, useState } from "react";
import { richPlain } from "../../lib/rich";
import { api, db, Row } from "../../lib/api";
import { useAutosave, useLoad } from "../../lib/hooks";
import { fmtDate } from "../../lib/date";
import { Chip, confirmDialog, Empty, Modal, run, toast } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { PresetIcon } from "../../components/EmojiPicker";
import { Icon } from "../../components/Icon";
import noteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import checkIcon from "@material-symbols/svg-400/rounded/check.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";

/**
 * The dialog for one day of 일일 관리: tap a check item to log it as done (tap
 * again to undo), tap a memo item or "자유 메모" to write a short note, tap a
 * written note to change it, and see / delete that day's logs. Everything is
 * written to daily_logs at once, a note as it is typed (useAutosave); the lists
 * that show the day reload by themselves (useRows / useLoad).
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
      {p.kind === "memo" && <Icon svg={noteIcon} size={18} label="메모 항목" className="preset-mark" />}
      {p.kind !== "memo" && <Icon svg={checkIcon} size={18} label="완료" className="preset-mark" style={{ visibility: done ? undefined : "hidden" }} />}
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

/** Where a note is written: the item it is for (null = a free memo), and its log when there is one already. */
export type NoteAt = { preset: number | null; log?: number };

/**
 * What a press on memo item `preset` opens: the newest note it has that day, or a new one. (A log without a
 * note is a tick from when the item was a check item: it stays as it is.) Used by: the day dialog below, Daily and the home widget.
 */
export const noteAt = (day: Day, preset: number): NoteAt => ({ preset, log: day.logs.filter((l) => l.preset_id === preset && l.note).pop()?.id });

/** A row of "이 날의 기록": the item's icon, what was recorded (`children`), the time and the delete button. */
function LogRow({ p, at, onDelete, children }: { p?: Row; at: number; onDelete: () => void; children: ReactNode }) {
  return (
    <div className="list-row day-row">
      <PresetIcon emoji={p?.emoji} color={p?.color || "#9b9b9b"} />
      {children}
      <span className="meta">{new Date(at).toTimeString().slice(0, 5)}</span>
      <button className="icon-btn danger" onClick={onDelete} aria-label={`${p?.label ?? "메모"} 기록 삭제`} title="기록 삭제">
        <Icon svg={deleteIcon} size={20} />
      </button>
    </div>
  );
}

/**
 * The row of the note being written, in the place where it is read. What is typed is stored by
 * itself: the first text makes the log (`onMade` tells its id), later ones change it. A note left
 * without any text is deleted when the row closes.
 */
function NoteRow({ date, preset, p, log, onMade, onClose }: { date: string; preset: number | null; p?: Row; log?: Row; onMade: (id: number) => void; onClose: () => void }) {
  const id = useRef<number | undefined>(log?.id);
  const [began] = useState(() => Date.now());
  const [had] = useState(() => !!log?.note);
  const dropped = useRef(false);
  // One write after the other: a second text typed while the log is being made must not make another.
  const writes = useRef<Promise<void>>(Promise.resolve());
  // Without its log (not stored yet, or gone from the day: deleted on another device) the text stays as it is.
  const stored = useRef("");
  if (log) stored.current = log.note ?? "";
  const [note, setNote] = useAutosave(stored.current, (text) => {
    writes.current = writes.current.catch(() => undefined).then(async () => {
      if (dropped.current) return;
      // No row comes back when another device deleted it meanwhile: what is being written makes a new one.
      if (id.current && (await db.upsert("daily_logs", { id: id.current, note: text }))) return;
      if (!text) return;
      const made = await db.upsert("daily_logs", { date, preset_id: preset, done: 1, note: text });
      id.current = made.id;
      onMade(made.id);
    });
    return writes.current;
  });
  // What was typed last here (null = nothing yet), for the clean-up below.
  const typed = useRef<string | null>(null);
  // A tick keeps its log without the note: it still says the item was done.
  const [tick] = useState(() => !!log && !log.note);
  const keep = useRef(false);
  keep.current = tick || (!!p && p.kind !== "memo");
  // Runs after useAutosave's own clean-up, so after the last text was handed on.
  useEffect(
    () => () => {
      const emptied = typed.current !== null && !richPlain(typed.current).trim();
      if (!dropped.current && !(emptied && !keep.current)) return;
      void run(async () => {
        await writes.current.catch(() => undefined);
        if (!id.current) return;
        await db.remove("daily_logs", id.current);
        if (!dropped.current && had) toast("내용을 비운 메모를 지웠습니다");
      });
    },
    [], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const box = useRef<HTMLDivElement>(null);
  // A new note starts under the others, maybe below the visible part.
  // (Braces: newer WebViews give a promise back, which React would take for a clean-up.)
  useEffect(() => {
    box.current?.closest(".day-row")?.scrollIntoView({ block: "nearest" });
  }, []);
  const labelId = useId();
  const remove = async () => {
    if (richPlain(note).trim() && !(await confirmDialog("이 메모를 지울까요?", true))) return;
    dropped.current = true;
    onClose();
  };
  return (
    <LogRow p={p} at={log?.created_at ?? began} onDelete={remove}>
      {/* RichText takes no label of its own; the group names it after the item. */}
      <div ref={box} className="grow" role="group" aria-labelledby={labelId}>
        <b id={labelId}>{p?.label ?? "메모"}</b>
        <RichText value={note} onChange={(v) => { typed.current = v; setNote(v); }} autoFocus="end" placeholder="무엇을 했는지 짧게" />
      </div>
    </LogRow>
  );
}

/** Counts the notes begun here, so each has its own React key before it has an id. */
let begun = 0;

/**
 * One day's record: check items, memo items and free memos. Also opened from the home widget.
 * A press on a memo (in the list, or its item's button) opens its text right there; it saves itself.
 * `day` = what the opener knows of it, shown until the dialog has read the day itself: the opener's
 * period can move on while a note is being written (a new week begins at midnight). `presets` are the
 * active items (the buttons), `all` the hidden ones too (what the logs are called);
 * `note` = the note to open at once.
 */
export function DayModal({ date, day: known, presets, all, note, onClose }: { date: string; day: Day; presets: Row[]; all: Row[]; note?: NoteAt; onClose: () => void }) {
  const { data } = useLoad(() => api.dailyView(date, date), [date], ["daily_logs", "daily_rules", "daily_presets"]);
  const day = data ? data[date] ?? EMPTY_DAY : known;
  const start = (at: NoteAt) => ({ ...at, key: at.log === undefined ? `new${++begun}` : String(at.log) });
  // The note being written. `key` stays the same when a new one gets its id, so its editor goes on.
  const [open, setOpen] = useState(() => (note ? start(note) : null));
  const list = useRef<HTMLDivElement>(null);
  const openNote = (at: NoteAt) => {
    // Its text is open already (자유 메모: a new one with nothing in it yet): typing goes on there.
    const box = list.current?.querySelector<HTMLElement>("[contenteditable=true]");
    const again = at.log === undefined && (at.preset !== null || (open?.log === undefined && !box?.innerText.trim()));
    if (open && open.preset === at.preset && (again || (at.log !== undefined && at.log === open.log))) return box?.focus();
    setOpen(start(at));
  };
  // A memo item opens its note; a check item is checked/unchecked at once.
  const press = (p: Row) => (p.kind === "memo" ? openNote(noteAt(day, p.id)) : toggleCheck(date, p.id, day.logs));

  const rows: { key: string; preset: number | null; log?: Row }[] = day.logs.map((l) => ({ key: open?.log === l.id ? open.key : String(l.id), preset: l.preset_id, log: l }));
  // A note begun here is not in the day until it is stored and the day read again.
  if (open?.key.startsWith("new") && !rows.some((r) => r.key === open.key)) rows.push({ key: open.key, preset: open.preset });

  return (
    // steady (and .day-log on a PC): checks and notes change the content's height, not the dialog's.
    <Modal
      open
      steady
      onClose={onClose}
      title={`${fmtDate(date)} 기록`}
      footer={
        <>
          <span className="faint small grow" style={{ alignSelf: "center" }}>메모는 눌러서 고치고, 쓰는 대로 저장됩니다</span>
          <button className="btn primary" onClick={onClose}>완료</button>
        </>
      }
    >
      <p className="muted small" style={{ marginTop: 0 }}>눌러서 이 날 한 일로 기록합니다. 점선 항목은 이 날 하기로 정해 둔 일입니다.</p>
      <div className="preset-pick">
        {presets.map((p) => (
          <PresetButton key={p.id} p={p} done={day.logs.some((l) => l.preset_id === p.id)} planned={day.planned.includes(p.id)} onClick={() => press(p)} />
        ))}
        <button className="preset-btn" onClick={() => openNote({ preset: null })}><Icon svg={addIcon} size={18} /> 자유 메모</button>
      </div>
      <div className="section day-log" ref={list}>
        <div className="section-title">이 날의 기록</div>
        {rows.length === 0 && <Empty>아직 기록이 없습니다</Empty>}
        {rows.map(({ key, preset, log: l }) => {
          const p = all.find((x) => x.id === preset);
          if (key === open?.key)
            return <NoteRow key={key} date={date} preset={preset} p={p} log={l} onMade={(id) => setOpen((o) => (o?.key === key ? { ...o, log: id } : o))} onClose={() => setOpen(null)} />;
          if (!l) return null;
          return (
            <LogRow
              key={key}
              p={p}
              at={l.created_at}
              // A plain check is undone in one tap (tapping the item again restores it); a note asks first.
              onDelete={async () => {
                if (l.note && !(await confirmDialog("이 메모를 지울까요?", true))) return;
                await db.remove("daily_logs", l.id);
              }}
            >
              {/* A plain check has no text to open. (A memo can be without text too: emptied, then the app was closed.) */}
              {l.note || preset === null || p?.kind === "memo" ? (
                <button className="row-btn grow" title="눌러서 고치기" onClick={() => openNote({ preset, log: l.id })}>
                  <b>{p?.label ?? "메모"}</b>
                  <span className="day-text">{richPlain(l.note)}</span>
                </button>
              ) : (
                <b className="grow">{p?.label ?? "메모"}</b>
              )}
            </LogRow>
          );
        })}
      </div>
    </Modal>
  );
}
