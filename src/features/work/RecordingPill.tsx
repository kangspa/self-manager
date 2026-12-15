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
  // Pages with a control along the bottom edge (챗봇's message box, 타임테이블's
  // "예약 추가" bar, 홈's layout bar): sit above it instead of covering its buttons.
  const lifted = ["/chat", "/timetable", "/"].some((p) => (p === "/" ? loc.pathname === "/" : loc.pathname.startsWith(p)));
  return (
    <button className="rec-pill" style={lifted ? { bottom: "calc(112px + env(safe-area-inset-bottom))" } : undefined} onClick={() => nav(`/work/meeting/${r.id}`)} title="녹음 중인 AI 노트 열기">
      {!r.paused && <span className="rec-dot" />}
      <b>{r.paused ? "녹음 일시정지" : "녹음 중"}</b>
      <span className="tabnum">{fmtClock(r.seconds)}</span>
      {recs.length > 1 && <span className="faint small">외 {recs.length - 1}개</span>}
    </button>
  );
}
