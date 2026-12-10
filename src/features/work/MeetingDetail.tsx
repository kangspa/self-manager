import { useNavigate, useParams } from "react-router-dom";
import { PageHeader } from "../../components/ui";
import { Icon } from "../../components/Icon";
import { AiNoteById } from "./AiNote";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";
import backIcon from "@material-symbols/svg-400/rounded/arrow_back.svg?raw";

/**
 * One AI note on its own page (route /work/meeting/:id): opened from the
 * recording indicator, or a link kept from before notes opened in place.
 * The header says "AI 노트" rather than the note's title: the note below has
 * its own editable title, and showing the name twice (header + input) read
 * as a duplicate. `key={id}` makes React build a fresh note when the id in
 * the address changes.
 * Back goes to the previous page, or to /work when there is no history.
 * Opened by: app/App (lazy route), reached from RecordingPill.
 */
export default function MeetingDetail() {
  const { id } = useParams();
  const nav = useNavigate();
  return (
    <div>
      <PageHeader
        title="AI 노트"
        icon={<Icon svg={micIcon} />}
        actions={<button className="btn" aria-label="업무로 돌아가기" title="업무로 돌아가기" onClick={() => (window.history.length > 1 ? nav(-1) : nav("/work"))}><Icon svg={backIcon} /> <span className="btn-label">업무</span></button>}
      />
      <AiNoteById key={id} id={Number(id)} defaultOpen />
    </div>
  );
}
