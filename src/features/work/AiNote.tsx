import { useEffect, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTauriEvent } from "../../lib/events";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, db, Row } from "../../lib/api";
import { useAutosave, useLoad, useOnce } from "../../lib/hooks";
import { appendRich, richToMarkdown } from "../../lib/rich";
import { fmtDate, today } from "../../lib/date";
import { deleteNote, discardRecording, fmtClock, importAudio, pauseRecording, recoverRecording, startRecording, stopRecording, useRecording } from "./recordings";
import { fmtSize, LooseFiles, useAttachmentList } from "../../components/Attachments";
import { RichText } from "../../components/RichText";
import { confirmDialog, Empty, run, SteadyText, Tabs, toast } from "../../components/ui";
import { DayBox } from "../../components/DayBox";
import { Icon } from "../../components/Icon";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";
import recordIcon from "@material-symbols/svg-400/rounded/fiber_manual_record.svg?raw";
import stopIcon from "@material-symbols/svg-400/rounded/stop.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";
import downloadIcon from "@material-symbols/svg-400/rounded/download.svg?raw";
import openIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";
import closedIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_right.svg?raw";

// AI notes (table `meetings`): a meeting recording turned into minutes, all on
// this device. Flow and the `status` column:
//   record (recordings.ts) or import an audio file -> "recorded"
//   -> ① 받아쓰기: api.meetingTranscribe (Rust, whisper) -> "transcribed",
//      `transcript_json` = [{start, end, text}]
//   -> ② AI 요약·정리: api.meetingSummarize (Rust, local LLM) -> "done",
//      `summary_md` = the minutes (editable rich text).
// Rust reports progress with "stt-progress" / "llm-progress" events.
// The minutes' "할 일" (to-do) lines can be copied to the checklist, and the
// summary into the work item that owns the note.
// Used by: WorkItem (re-exports AiNote), ByDate, ByProject, SearchResults,
// MeetingDetail, components/RichEditor (AiNoteById, a note block inside text).

/** Korean label for each `status` value of a note. */
const MEETING_STATUS: Record<string, string> = { recording: "녹음 중", importing: "가져오는 중", recorded: "녹음 대기", transcribing: "받아쓰는 중", transcribed: "받아쓰기 완료", summarizing: "요약 중", done: "정리 완료", error: "오류" };

/** The note's state in words. A new note starts as "recorded" too, with no audio yet (WorkItem.tsx, addAiNote). */
const statusText = (m: Row) => (m.status === "recorded" && m.duration_sec > 0 ? "녹음 완료" : (MEETING_STATUS[m.status] ?? m.status));

/** One transcript segment: start/end in seconds and the spoken text. */
type Seg = { start: number; end: number; text: string };
/** States in which Rust is working on the note: recording and the two steps are disabled. */
const BUSY = ["transcribing", "summarizing", "importing"];

/**
 * `working`: work on the note goes on on this device. A BUSY status alone does
 * not say so: it stays when the app is killed, and it syncs from another
 * device; the note would be blocked for good. Until Rust has answered it counts
 * as working, so the buttons never flash enabled during a real job.
 * `leftover`: seconds of a recording that was cut off (0: none); asked for only
 * with `withLeftover`.
 */
function useWorkHere(m: Row, withLeftover = false) {
  const busy = BUSY.includes(m.status);
  const ask = busy || withLeftover;
  const state = `${m.id} ${m.status}`;
  const [here, setHere] = useState<{ state: string; running: boolean; leftover: number } | null>(null);
  // Asked again whenever the row is read anew (`m`): a step started from a left-over state keeps the same status.
  useEffect(() => {
    if (!ask) return;
    let current = true;
    api.meetingHere(m.id).then(
      (r) => current && setHere({ state, running: r.running, leftover: r.leftover_sec ?? 0 }),
      () => undefined,
    );
    return () => {
      current = false;
    };
  }, [ask, m, state]);
  const known = here?.state === state ? here : null;
  return { working: busy && known?.running !== false, leftover: known?.leftover ?? 0 };
}

/** "- [ ] item" lines under the 할 일 heading of a summary. */
function actionItems(value: string) {
  const out: string[] = [];
  let inTodo = false;
  // The summary may have been edited into blocks since the AI wrote it.
  for (const l of richToMarkdown(value).split("\n")) {
    if (/^#{1,4}\s/.test(l)) inTodo = /할 일/.test(l);
    const m = l.match(/^\s*[-*]\s+\[ \]\s+(.*)/);
    if (inTodo && m && m[1].trim()) out.push(m[1].trim());
  }
  return out;
}

// Keeps a click or key press inside the note's header row (title input,
// buttons) from also reaching the row itself, which folds/unfolds the note.
const stop = (e: React.SyntheticEvent) => e.stopPropagation();

/**
 * An AI note by id (the block placed in a text with "/"). Loads the row and
 * reloads it whenever `meetings` changes; shows a placeholder while loading
 * (`null`) or when the note was deleted (`undefined`).
 */
export function AiNoteById({ id, defaultOpen }: { id: number; defaultOpen?: boolean }) {
  const { data: m } = useLoad(async () => (await db.get("meetings", id)) ?? undefined, [id], ["meetings"]);
  // As tall as the folded note's head, so the text under it hardly moves when the note arrives.
  if (m === null) return <div className="ai-note ai-note-wait faint small">AI 노트 불러오는 중…</div>;
  if (!m) return <div className="ai-note faint small" style={{ padding: "8px 12px" }}><Icon svg={micIcon} /> 삭제된 AI 노트입니다. 이 줄은 지워도 됩니다.</div>;
  return <AiNote m={m} defaultOpen={defaultOpen} />;
}

/**
 * Record / pause / stop, usable while the note is folded. Shows a "녹음"
 * button when idle, or the running clock with pause and stop while this note
 * records. Re-recording a note that has audio asks first (the old audio goes).
 * Pausing changes nothing's size or place: the dot only turns invisible.
 */
function RecordControls({ m }: { m: Row }) {
  const rec = useRecording(m.id);
  const { working } = useWorkHere(m);
  const [busy, setBusy] = useState(false);
  const hasAudio = m.duration_sec > 0;
  const start = async () => {
    if (hasAudio && !(await confirmDialog("기존 녹음을 지우고 새로 녹음할까요?", true))) return;
    setBusy(true);
    try {
      await startRecording(m.id);
    } catch (e) {
      toast(`녹음을 시작할 수 없습니다: ${e}`, "error");
    }
    setBusy(false);
  };
  const end = async () => {
    setBusy(true);
    await run(() => stopRecording(m.id), "녹음을 저장했습니다");
    setBusy(false);
  };
  if (rec) {
    return (
      <span className="row nowrap rec-controls" onClick={stop}>
        <span className="rec-dot" style={rec.paused ? { visibility: "hidden" } : undefined} />
        <span className="tabnum">{rec.paused && <span className="sr-only">일시정지됨 </span>}{fmtClock(rec.seconds)}</span>
        <button className="btn sm" onClick={() => pauseRecording(m.id, !rec.paused)}><SteadyText sizes={["일시정지", "계속"]}>{rec.paused ? "계속" : "일시정지"}</SteadyText></button>
        <button className="btn sm primary" onClick={end} disabled={busy}><Icon svg={stopIcon} /> 종료</button>
      </span>
    );
  }
  return (
    <button className="btn sm rec-start" onClick={(e) => { stop(e); start(); }} disabled={busy || working} title={hasAudio ? "기존 녹음을 지우고 다시 녹음" : "녹음 시작"}>
      <Icon svg={recordIcon} /> {hasAudio ? "다시 녹음" : "녹음"}
    </button>
  );
}

/**
 * One AI note: a folded line (title, date, state, recording controls) that
 * opens in place into the minutes and the full transcript.
 * `m` is the `meetings` row, whole or from a list that leaves the transcript
 * out (`has_transcript_json` instead); the title autosaves as you type.
 */
export function AiNote({ m, defaultOpen }: { m: Row; defaultOpen?: boolean }) {
  const [open, setOpen] = useState(!!defaultOpen);
  const [title, setTitle] = useAutosave(m.title ?? "", (v) => db.upsert("meetings", { id: m.id, title: v }));
  // Folded preview: the first line of the minutes with headings and list
  // markers ("- ", "- [ ] ") removed.
  const preview = richToMarkdown(m.summary_md).replace(/^#+\s.*$/gm, "").replace(/[-*]\s+(\[.\]\s+)?/g, "").split("\n").map((s: string) => s.trim()).filter(Boolean)[0];
  return (
    <div className={`ai-note ${open ? "open" : ""}`}>
      {/* The whole line folds for a mouse; the caret is the keyboard's button (as on WorkItem cards). */}
      <div className="ai-note-head click" onClick={() => setOpen(!open)}>
        <button
          type="button"
          className="icon-btn faint ai-note-caret"
          aria-expanded={open}
          aria-label={open ? "접기" : "펼치기"}
          onClick={(e) => {
            stop(e);
            setOpen(!open);
          }}
        >
          <Icon svg={open ? openIcon : closedIcon} size={18} />
        </button>
        <Icon svg={micIcon} />
        <input className="bare grow ai-note-title" value={title} placeholder="AI 노트 제목" onClick={stop} onKeyDown={stop} onChange={(e) => setTitle(e.target.value)} aria-label="AI 노트 제목" />
        {/* The controls right after the title (it gives way when they grow), so the date and
            the state at the end never move; those two have a fixed width in styles.css.
            On a phone they stand first in the second line, and leave it to the running controls. */}
        <RecordControls m={m} />
        <span className="faint small nowrap tabnum ai-note-date">{m.duration_sec ? `${Math.max(1, Math.round(m.duration_sec / 60))}분 · ` : ""}{fmtDate(m.date)}</span>
        <span className={`badge ${m.status === "done" ? "ok" : m.status === "error" ? "warn" : ""}`}>{statusText(m)}</span>
      </div>
      {!open && preview && <div className="faint small ellipsis ai-note-preview">{preview}</div>}
      {open && <AiNoteBody m={m} />}
    </div>
  );
}

/**
 * The unfolded note: step buttons (transcribe, summarize, import audio), date,
 * delete, one status line (progress, an error, or what to do next), then two
 * tabs: 회의록 (minutes, editable) and 전체 대화 (audio player + transcript).
 * Mounted only while the note is open, so the progress listeners below exist
 * only then.
 */
function AiNoteBody({ m }: { m: Row }) {
  const mid = m.id;
  const hasTranscript = !!(m.has_transcript_json ?? (m.transcript_json && m.transcript_json !== "[]"));
  // Rows of a list come without the text: read it now (null until it is here).
  const { data: read } = useLoad<string | null>(async () => (m.transcript_json === undefined ? ((await db.get("meetings", mid))?.transcript_json ?? null) : null), [mid, m.transcript_json === undefined], ["meetings"]);
  const transcript: string | null = m.transcript_json ?? read;
  // Open on the minutes if there are any, else on the transcript if there is one.
  const [tab, setTab] = useState<"minutes" | "transcript">(m.summary_md ? "minutes" : hasTranscript ? "transcript" : "minutes");
  // Transcription progress 0..1, and summary progress (chunks done / total, stage text).
  const [progress, setProgress] = useState<number | null>(null);
  const [llm, setLlm] = useState<{ done: number; total: number; stage: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [summary, setSummary, flushSummary] = useAutosave(m.summary_md ?? "", (v) => db.upsert("meetings", { id: mid, summary_md: v }));
  // The work item this note belongs to (null for a project-level note).
  // `id` tells "not read yet" (the button below waits) from "gone" (deleted on another device: row is null).
  const { data: owner } = useLoad(async () => ({ id: m.work_log_id ?? null, row: m.work_log_id ? ((await db.get("work_logs", m.work_log_id)) ?? null) : null }), [m.work_log_id], ["work_logs"]);
  const ownerKnown = !!owner && owner.id === (m.work_log_id ?? null);
  const item = ownerKnown ? owner.row : null;
  const files = useAttachmentList("meetings", mid);
  // The recording is stored as an attachment with role "audio"; its `local`
  // flag is false when the file has not reached this device (sync).
  const audio = files.find((a) => a.role === "audio");

  // Progress events from Rust carry the note id; keep only this note's
  // (listening ends when the body closes).
  useTauriEvent<{ id: number; progress: number }>("stt-progress", (p) => p.id === mid && setProgress(p.progress));
  useTauriEvent<{ id: number; done: number; total: number; stage: string }>("llm-progress", (p) => p.id === mid && setLlm(p));

  let segs: Seg[] = [];
  try {
    segs = JSON.parse(transcript ?? "[]");
  } catch {
    /* not transcribed */
  }
  const rec = useRecording(mid);
  const { working, leftover } = useWorkHere(m, true);
  // A note whose recording was cut off says so first; on others an error does.
  const lost = !rec && !working && leftover > 0 && (m.status === "recording" || !m.error);
  const items = actionItems(summary);

  // Pick an audio file (mp4 too); Rust converts it into this note's recording
  // (status "importing" meanwhile).
  const importFile = async () => {
    const path = await openDialog({ multiple: false, filters: [{ name: "오디오", extensions: ["mp3", "m4a", "aac", "wav", "flac", "ogg", "mp4"] }] });
    if (typeof path !== "string") return;
    setBusy(true);
    await run(() => importAudio(mid, path), "오디오를 가져왔습니다");
    setBusy(false);
  };
  // The summary replaces the minutes: ask when there are any, and keep the
  // editor closed meanwhile (see `editable` below), or what is typed would be lost.
  const summarize = useOnce(async () => {
    await flushSummary();
    if (summary.trim() && !(await confirmDialog("지금 회의록을 AI 요약으로 바꿀까요? 직접 고친 내용은 사라집니다.", true, "바꾸기"))) return;
    await run(() => api.meetingSummarize(mid), "회의록을 정리했습니다");
  });
  // It takes the place of the audio the note has, so that one is asked about.
  const recover = async () => {
    if (m.duration_sec > 0 && !(await confirmDialog(`지금 있는 녹음(${fmtClock(m.duration_sec)})을 지우고 끊긴 녹음(${fmtClock(leftover)})으로 바꿀까요?`, true, "바꾸기"))) return;
    setBusy(true);
    await run(() => recoverRecording(mid), "녹음을 되살렸습니다");
    setBusy(false);
  };
  const discard = async () => {
    if (!(await confirmDialog(`끊긴 녹음(${fmtClock(leftover)})을 버릴까요? 다시 되살릴 수 없습니다.`, true, "버리기"))) return;
    setBusy(true);
    await run(() => discardRecording(mid), "끊긴 녹음을 버렸습니다");
    setBusy(false);
  };
  // Each "할 일" line of the minutes becomes a checklist task, in one write.
  const toTasks = useOnce(async () => {
    await db.bulk(items.map((t) => ({ table: "tasks" as const, row: { title: t, note: `회의: ${m.title}` } })));
    toast(`체크리스트에 ${items.length}개를 추가했습니다`, "ok");
  });
  // The note belongs to an item: put the summary into that item. Otherwise
  // (a project-level note) it becomes a new work record of the project.
  const toWorkLog = useOnce(async () => {
    if (item) {
      await db.upsert("work_logs", { id: item.id, body: appendRich(item.body, summary) });
      toast(`'${item.title || "업무"}' 내용에 요약을 붙였습니다`, "ok");
    } else {
      await db.upsert("work_logs", { date: m.date ?? today(), project_id: m.project_id, kind: "log", title: `회의: ${m.title}`, body: summary });
      toast("업무 기록으로 추가했습니다", "ok");
    }
  });
  // Save a copy of the audio file (PC asks where; Android puts it in Download).
  const download = async () => {
    if (!audio) return;
    const at = await run(() => api.attExport(audio));
    if (at) toast(`녹음 파일을 저장했습니다: ${at}`, "ok");
  };

  return (
    <div className="ai-note-panel">
      <div className="row ai-note-tools">
        <div className="btn-group">
          <button className="btn sm" disabled={working || !(m.duration_sec > 0)} onClick={() => run(() => api.meetingTranscribe(mid), "받아쓰기를 마쳤습니다")}>① 받아쓰기</button>
          <button className="btn sm primary" disabled={working || !hasTranscript} onClick={summarize}>② AI 요약·정리</button>
          <button className="btn sm" onClick={importFile} disabled={busy || working}>오디오 파일 가져오기</button>
        </div>
        <DayBox value={m.date ?? ""} onChange={(v) => v && db.upsert("meetings", { id: mid, date: v })} aria-label="날짜" />
        <button className="icon-btn danger" aria-label="AI 노트 삭제" title="AI 노트 삭제" onClick={async () => (await confirmDialog("이 AI 노트와 녹음 파일을 삭제할까요?", true)) && deleteNote(mid)}><Icon svg={deleteIcon} size={20} /></button>
      </div>
      {/* Always one line of one height: a step starting, ending or failing never
          moves the tabs and the minutes under it. */}
      <div className="row nowrap ai-note-status">
        {working && m.status === "transcribing" ? (
          <>
            <div className="progress grow"><div style={{ width: `${Math.round((progress ?? 0) * 100)}%` }} /></div>
            <span className="small muted nowrap tabnum"><SteadyText sizes={["받아쓰는 중 100%"]}>받아쓰는 중 {Math.round((progress ?? 0) * 100)}%</SteadyText></span>
            <button className="btn sm" onClick={() => api.meetingCancel(mid)}>취소</button>
          </>
        ) : working && m.status === "summarizing" ? (
          <>
            <div className="progress grow"><div style={{ width: `${llm && llm.total ? Math.round((llm.done / llm.total) * 100) : 5}%` }} /></div>
            <span className="small muted ellipsis">{llm?.stage ?? "모델 불러오는 중…"}</span>
            <button className="btn sm" onClick={() => api.meetingCancel(mid)}>취소</button>
          </>
        ) : working ? (
          <>
            <span className="muted small grow">오디오 변환 중…</span>
            <button className="btn sm" onClick={() => api.meetingCancel(mid)}>취소</button>
          </>
        ) : lost ? (
          <>
            <span className="small muted grow ellipsis" title="앱이 꺼져 저장되지 않은 녹음입니다">끊긴 녹음이 있습니다 ({fmtClock(leftover)})</span>
            <button className="btn sm" disabled={busy} onClick={recover}>되살리기</button>
            <button className="btn sm" disabled={busy} onClick={discard}>버리기</button>
          </>
        ) : m.error ? (
          <>
            <span className="small grow ellipsis" style={{ color: "var(--danger)" }} title={m.error}>{m.error}</span>
            {/* The line cuts a long error; a phone has no hover to read the rest. */}
            <button className="btn sm" onClick={() => toast(String(m.error), "error")}>자세히</button>
          </>
        ) : (
          <span className="faint small ellipsis">{m.status === "recording" ? "녹음을 종료하면 글로 옮길 수 있습니다" : !(m.duration_sec > 0) && !hasTranscript ? "녹음하거나 오디오 파일을 가져오세요" : !hasTranscript ? "①을 누르면 녹음을 글로 옮깁니다" : !summary ? "②를 누르면 요약·결정 사항·할 일을 정리합니다" : "회의록은 직접 고쳐도 됩니다"}</span>
        )}
      </div>

      {/* The shared tab bar (roles, ←/→ keys). Its own 16px bottom margin less 6px
          gives the 10px gap .ai-note-tabs had. */}
      <div className="ai-note-tabs" style={{ marginBottom: -6 }}>
        <Tabs
          value={tab}
          onChange={setTab}
          label="AI 노트 보기"
          items={[
            ["minutes", "회의록"],
            ["transcript", <>전체 대화{segs.length > 0 && <span className="faint small"> {segs.length}</span>}</>],
          ]}
        />
      </div>

      {tab === "minutes" && (
        <div>
          {/* Both always there (disabled with nothing to use): coming with the first letter or
              the first to-do, they would push the editor being typed in. The count is last,
              and work_log_id (known at once, unlike `item`) names the first one. */}
          <div className="btn-group" style={{ marginBottom: 8 }}>
            <button className="btn sm" disabled={!summary || !ownerKnown} onClick={toWorkLog}>{m.work_log_id && !(ownerKnown && !item) ? "업무 내용에 요약 붙이기" : "업무 기록으로 추가"}</button>
            <button className="btn sm tabnum" disabled={!items.length} onClick={toTasks}>할 일 {items.length}개 → 체크리스트</button>
          </div>
          <div className="card ai-note-minutes">
            <RichText value={summary} onChange={setSummary} editable={!(working && m.status === "summarizing")} owner={{ table: "meetings", id: mid }} placeholder="회의록을 적거나 AI 요약을 받으세요" />
          </div>
          <LooseFiles ownerTable="meetings" ownerId={mid} texts={[summary]} />
        </div>
      )}

      {tab === "transcript" && (
        <div>
          <div className="row ai-note-audio">
            {audio ? (
              <>
                {audio.local && audio.path ? <audio className="grow" src={convertFileSrc(audio.path)} controls preload="none" /> : <span className="faint small grow">녹음 파일이 이 기기에 없습니다 (동기화 대기 또는 동기화 안 함)</span>}
                <span className="faint small nowrap">{fmtClock(m.duration_sec || 0)} · {fmtSize(audio.size)}</span>
                <button className="btn sm" disabled={!audio.local} onClick={download}><Icon svg={downloadIcon} /> 녹음 파일 받기</button>
              </>
            ) : m.duration_sec > 0 ? (
              // Recorded, but the file list is not in yet: the same row, so the transcript stays put.
              <>
                <span className="faint small ai-note-audio-wait">녹음 파일</span>
                <span className="faint small nowrap">{fmtClock(m.duration_sec)}</span>
                <button className="btn sm" disabled><Icon svg={downloadIcon} /> 녹음 파일 받기</button>
              </>
            ) : (
              <span className="faint small">아직 녹음이 없습니다. 위의 ‘녹음’ 버튼으로 시작하세요.</span>
            )}
          </div>
          {segs.length === 0 ? (
            // Nothing for the moment a transcript takes to be read.
            (!hasTranscript || transcript) && <Empty>아직 받아쓴 내용이 없습니다</Empty>
          ) : (
            <div className="card transcript">
              {segs.map((s, i) => (
                <div key={i} className="seg-line"><span className="seg-ts">{fmtClock(s.start)}</span><span>{s.text}</span></div>
              ))}
            </div>
          )}
          <div className="faint small" style={{ marginTop: 6 }}>화자 구분은 지원하지 않습니다. 받아쓰기와 요약 모두 이 기기 안에서 처리됩니다.</div>
        </div>
      )}
    </div>
  );
}
