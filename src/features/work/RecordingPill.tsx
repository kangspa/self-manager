import { useLocation, useNavigate } from "react-router-dom";
import { fmtClock, useRecordings } from "./recordings";

// The floating "녹음 중" (recording) button shown on every page while a
// meeting recording runs (state from recordings.ts).

/**
 * A meeting recording keeps going while you use other pages: this floating
 * button shows it (time, paused) on every page and opens its AI note.
 * With several recordings it shows the first and counts the rest; it hides on
 * that note's own page, where the note shows its own controls.
 * Shown by: app/App.
 */
export function RecordingPill() {
  const recs = useRecordings();
  const nav = useNavigate();
  const loc = useLocation();
  if (!recs.length) return null;
  const r = recs[0];
  if (loc.pathname === `/work/meeting/${r.id}`) return null;
  return (
    <button className="rec-pill" onClick={() => nav(`/work/meeting/${r.id}`)} title="녹음 중인 AI 노트 열기">
      {!r.paused && <span className="rec-dot" />}
      <b>{r.paused ? "녹음 일시정지" : "녹음 중"}</b>
      <span className="tabnum">{fmtClock(r.seconds)}</span>
      {recs.length > 1 && <span className="faint small">외 {recs.length - 1}개</span>}
    </button>
  );
}
