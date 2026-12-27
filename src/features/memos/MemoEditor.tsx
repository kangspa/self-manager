import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { api, db, Row } from "../../lib/api";
import { useAutosave, useMediaQuery } from "../../lib/hooks";
import { relTs } from "../../lib/date";
import { isAndroid } from "../../lib/platform";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Modal, tintVar, toast, useEscLayer } from "../../components/ui";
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
 * color, attachments and delete. Both views show the formatting toolbar.
 *   PC (wide screen)  a tall centred window; "크게 보기" switches to the
 *                     full-screen page until the editor closes (every memo
 *                     opens as a window again; nothing is remembered, so a
 *                     phone's full screen never carries over to the PC).
 *   phone (Android in either orientation, or <= 760px)
 *                     always the full-screen page: a window with margins would
 *                     leave little room above the on-screen keyboard.
 * The body has the cursor at once, except in an existing memo on Android: the
 * keyboard would take half the screen from someone who only reads it.
 * Title, toolbar, attachments and the window's head/foot rows start at the
 * body text's left edge (past the editor's drag-handle gutter): .memo-edit in
 * styles.css. The whole editor takes on the memo's color, like its card.
 * Pin and color are saved at once and read back from `memo` (the row the
 * page passes in, which reloads after every save); title and body live in the
 * autosave draft.
 * Closing after the text changed offers to add a calendar event when the new
 * text reads like one (memoText.offerSchedule); deleting does not.
 *
 * Used by: features/memos/Memos.tsx.
 */

/**
 * Edits `memo`; closing first starts saving any pending typing, then calls `onClose`.
 * `fresh`: the memo was just made by "새 메모"; closed still empty, it is deleted.
 */
export function MemoEditor({ memo, fresh = false, onClose }: { memo: Row; fresh?: boolean; onClose: () => void }) {
  // `flush` writes pending typing now (before switching view or closing).
  const [draft, setDraft, flush] = useAutosave({ title: memo.title ?? "", body: memo.body ?? "" }, (v) => db.upsert("memos", { id: memo.id, ...v }));
  // The text as it was when opened: only schedules written in this session are offered.
  const [before] = useState(() => memoPlain(memo.title, memo.body));
  const go = useNavigate();
  // A phone always edits full screen; the PC opens a window and may switch for this memo only.
  // Android counts as a phone in landscape too (wider than 760px), so turning
  // it never swaps the view (and remounts the editor) mid-edit.
  const narrow = useMediaQuery("(max-width: 760px)");
  const phone = isAndroid || narrow;
  const [big, setBig] = useState(false);
  const full = phone || big;
  const setFull = (on: boolean) => {
    flush();
    setBig(on);
  };
  const close = () => {
    onClose();
    // A memo made by "새 메모" and closed with nothing in it is removed, not left as "제목 없음".
    if (fresh && !memoPlain(draft.title, draft.body) && !memo.pinned && !memo.color) {
      void dropIfEmpty();
      return;
    }
    flush();
    // After closing, so the question shows over the memo list, not the editor.
    void offerSchedule({ memoId: memo.id, title: draft.title, before, after: memoPlain(draft.title, draft.body), go });
  };
  // Pending typing is written first, so the delete always comes after it; a
  // memo with files is kept (deleting it would delete them too).
  const dropIfEmpty = async () => {
    try {
      await flush();
      if ((await api.attList("memos", memo.id)).length === 0) await db.remove("memos", memo.id);
    } catch (e) {
      toast(String(e), "error");
    }
  };
  const del = async () => {
    if (await confirmDialog("이 메모를 삭제할까요?", true)) {
      await db.remove("memos", memo.id);
      onClose();
    }
  };
  // The full page closes on Esc too, like the window (Modal) does; an Esc that
  // closes the editor's "/" menu or block menu does not (see useEscLayer).
  useEscLayer(full, close);
  const saved = <span className="faint small">자동 저장됨 · {relTs(memo.updated_at)}</span>;
  // The same header and fields are placed in either the dialog or the full page.
  const head = (
    <div className="row">
      {/* "고정" either way (the filled, coloured icon and aria-pressed say it is on): a longer
          text would push the colours and 삭제 along. */}
      <button className="btn sm" onClick={() => db.upsert("memos", { id: memo.id, pinned: memo.pinned ? 0 : 1 })} aria-pressed={!!memo.pinned} title={memo.pinned ? "고정 해제" : "맨 앞에 고정"}>
        <Icon svg={memo.pinned ? pinnedIcon : pinIcon} style={memo.pinned ? { color: "var(--accent)" } : undefined} /> 고정
      </button>
      {/* A phone gets the one-dot picker, so the head stays one line above the keyboard. */}
      <ColorField value={memo.color} onChange={(c) => db.upsert("memos", { id: memo.id, color: c })} none="var(--bg-hover)" compact={phone} label="메모 색" />
      {!phone && (
        <button className="btn sm" onClick={() => setFull(!full)} title={full ? "창으로 보기" : "화면 가득 보며 쓰기"}>
          <Icon svg={full ? windowIcon : fullIcon} /> {full ? "창으로 보기" : "크게 보기"}
        </button>
      )}
    </div>
  );
  const fields = (
    <div className="memo-edit">
      <input className="title-input" style={{ fontSize: full ? 28 : 22 }} placeholder="제목" aria-label="메모 제목" value={draft.title} onChange={(e) => setDraft((d) => ({ ...d, title: e.target.value }))} />
      <RichText value={draft.body} onChange={(v) => setDraft((d) => ({ ...d, body: v }))} placeholder="내용을 입력하세요" autoFocus={fresh || !isAndroid} owner={{ table: "memos", id: memo.id }} toolbar />
      <div className="memo-edit-files">
        <LooseFiles ownerTable="memos" ownerId={memo.id} texts={[draft.body]} />
        {phone && <div style={{ marginTop: 8 }}>{saved}</div>}
      </div>
    </div>
  );
  if (full) {
    // 삭제 sits before the spacer, away from 완료 (the dialogs' footer order).
    // A phone shows the saved time under the text instead, so the head stays one line.
    return (
      <div className={`fullpage ${memo.color ? "tinted" : ""}`} style={tintVar(memo.color)} role="dialog" aria-modal="true" aria-label="메모">
        <div className="fullpage-head">
          <button className="btn ghost" onClick={close}><Icon svg={backIcon} /> 메모</button>
          {head}
          <button className="btn danger sm" onClick={del}>삭제</button>
          <span className="spacer" />
          {!phone && saved}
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
      tint={memo.color}
      title={head}
      footer={
        <>
          <button className="btn danger" onClick={del}>삭제</button>
          <span className="spacer" />
          {saved}
          <button className="btn primary" onClick={close}>완료</button>
        </>
      }
    >
      {fields}
    </Modal>
  );
}
