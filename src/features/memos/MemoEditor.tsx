import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { useAutosave } from "../../lib/hooks";
import { getPref, setPref } from "../../lib/uiPrefs";
import { relTs } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Modal } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { ColorField } from "../../components/ColorField";
import { Icon } from "../../components/Icon";
import { memoPlain, offerSchedule } from "./memoText";
import pinIcon from "@material-symbols/svg-400/rounded/keep.svg?raw";
import pinnedIcon from "@material-symbols/svg-400/rounded/keep-fill.svg?raw";
import fullIcon from "@material-symbols/svg-400/rounded/open_in_full.svg?raw";
import windowIcon from "@material-symbols/svg-400/rounded/close_fullscreen.svg?raw";
import backIcon from "@material-symbols/svg-400/rounded/arrow_back.svg?raw";

/**
 * The memo editor: title + rich-text body, autosaved while typing, plus pin,
 * color, attachments and delete. It opens as a dialog or as a full-screen page
 * (with the formatting toolbar); that choice is a synced preference.
 * Pin and color are saved at once and read back from `memo` (the row the
 * page passes in, which reloads after every save); title and body live in the
 * autosave draft.
 * Closing after the text changed offers to add a calendar event when the new
 * text reads like one (memoText.offerSchedule); deleting does not.
 *
 * Used by: features/memos/Memos.tsx.
 */

/** Preference key: "1" = open memos full screen. */
export const FULL_KEY = "memo.full";
/** Whether memos open full screen (the stored preference). */
export const loadFull = () => getPref(FULL_KEY) === "1";

/** Edits `memo`; closing first starts saving any pending typing, then calls `onClose`. */
export function MemoEditor({ memo, onClose }: { memo: Row; onClose: () => void }) {
  // `flush` writes pending typing now (before switching view or closing).
  const [draft, setDraft, flush] = useAutosave({ title: memo.title ?? "", body: memo.body ?? "" }, (v) => db.upsert("memos", { id: memo.id, ...v }));
  // The text as it was when opened: only schedules written in this session are offered.
  const [before] = useState(() => memoPlain(memo.title, memo.body));
  const go = useNavigate();
  // Full screen is remembered (on every device): whoever writes that way keeps doing so.
  const [full, setFullState] = useState(loadFull);
  const setFull = (on: boolean) => {
    flush();
    setFullState(on);
    setPref(FULL_KEY, on ? "1" : "0");
  };
  const close = () => {
    flush();
    onClose();
    // After closing, so the question shows over the memo list, not the editor.
    void offerSchedule({ memoId: memo.id, title: draft.title, before, after: memoPlain(draft.title, draft.body), go });
  };
  const del = async () => {
    if (await confirmDialog("이 메모를 삭제할까요?", true)) {
      await db.remove("memos", memo.id);
      onClose();
    }
  };
  // The same header and fields are placed in either the dialog or the full page.
  const head = (
    <div className="row">
      <button className="btn sm" onClick={() => db.upsert("memos", { id: memo.id, pinned: memo.pinned ? 0 : 1 })} aria-pressed={!!memo.pinned}>
        <Icon svg={memo.pinned ? pinnedIcon : pinIcon} /> {memo.pinned ? "고정 해제" : "고정"}
      </button>
      <ColorField value={memo.color} onChange={(c) => db.upsert("memos", { id: memo.id, color: c })} none="var(--bg-hover)" />
      <button className="btn sm" onClick={() => setFull(!full)} title={full ? "창으로 보기" : "화면 가득 보며 쓰기 (글자 색·배경 색 툴바)"}>
        <Icon svg={full ? windowIcon : fullIcon} /> {full ? "창으로 보기" : "크게 보기"}
      </button>
    </div>
  );
  const fields = (
    <>
      <input className="title-input" style={{ fontSize: full ? 28 : 20 }} placeholder="제목" value={draft.title} onChange={(e) => setDraft((d) => ({ ...d, title: e.target.value }))} />
      {/* `key`: switching view makes a new editor, so it starts with the toolbar setting. */}
      <RichText key={full ? "full" : "modal"} value={draft.body} onChange={(v) => setDraft((d) => ({ ...d, body: v }))} placeholder="내용을 입력하세요" autoFocus owner={{ table: "memos", id: memo.id }} toolbar={full} />
      <LooseFiles ownerTable="memos" ownerId={memo.id} texts={[draft.body]} />
    </>
  );
  if (full) {
    return (
      <div className="fullpage" role="dialog" aria-label="메모">
        <div className="fullpage-head">
          <button className="btn ghost" onClick={close}><Icon svg={backIcon} /> 메모</button>
          {head}
          <span className="spacer" />
          <span className="faint small">자동 저장됨 · {relTs(memo.updated_at)}</span>
          <button className="btn danger sm" onClick={del}>삭제</button>
          <button className="btn primary sm" onClick={close}>완료</button>
        </div>
        <div className="fullpage-body">{fields}</div>
      </div>
    );
  }
  return (
    <Modal
      open
      onClose={close}
      wide
      title={head}
      footer={
        <>
          <span className="faint small spacer">자동 저장됨 · {relTs(memo.updated_at)}</span>
          <button className="btn danger" onClick={del}>삭제</button>
          <button className="btn primary" onClick={close}>완료</button>
        </>
      }
    >
      {fields}
    </Modal>
  );
}
