import { useNavigate, useParams } from "react-router-dom";
import { AiNoteById } from "./AiNote";

// The stand-alone page for one AI note (route /work/meeting/:id): a back
// button and the note, opened unfolded. Opened by: app/App (lazy route),
// reached from RecordingPill.

// Re-export of AiNote's status labels (no file imports it from here at present).
export { MEETING_STATUS } from "./AiNote";

/**
 * One AI note on its own page (route /work/meeting/:id): opened from the
 * recording indicator, or a link kept from before notes opened in place.
 * `key={id}` makes React build a fresh note when the id in the address changes.
 * Back goes to the previous page, or to /work when there is no history.
 */
export default function MeetingDetail() {
  const { id } = useParams();
  const nav = useNavigate();
  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <button className="btn ghost" onClick={() => (window.history.length > 1 ? nav(-1) : nav("/work"))}>‹ 업무</button>
      </div>
      <AiNoteById key={id} id={Number(id)} defaultOpen />
    </div>
  );
}
