import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useLinkQuery } from "../../lib/links";
import { addTextMemo, memoPreview, memoTitle, offerSchedule } from "./memoText";
import { useRows } from "../../lib/hooks";
import { relTs } from "../../lib/date";
import { Empty, onEnter, PageHeader, SearchBox, toast, useDebounced } from "../../components/ui";
import { Icon } from "../../components/Icon";
import { MemoEditor } from "./MemoEditor";
import memoIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import pinnedIcon from "@material-symbols/svg-400/rounded/keep-fill.svg?raw";
import sendIcon from "@material-symbols/svg-400/rounded/send.svg?raw";

/**
 * The memo page (route "/memos"): a quick-add box (Enter or its button saves
 * the typed line as a memo), a search box and the memo
 * cards (pinned first, then latest edited). Clicking a card, or arriving by a
 * link such as "#/memos?open=5", opens it in MemoEditor. The search box and
 * "새 메모" sit in the app header (PageHeader). A quick memo that reads like an
 * appointment is offered as a calendar event (memoText.offerSchedule).
 *
 * Used by: app/App.tsx (route).
 */

/** The memo page; `openId` is the memo open in the editor (null = none). */
export default function Memos() {
  const [q, setQ] = useState("");
  const [quick, setQuick] = useState("");
  const [openId, setOpenId] = useState<number | null>(null);
  // The search runs once typing pauses, not on every key.
  const search = useDebounced(q);
  const { rows } = useRows("memos", { search, order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 1000 });
  // The open memo is read by its id, so a memo past the listed ones (a link)
  // opens too and shows every save, whether or not the list loaded.
  const one = useRows("memos", { filters: [{ col: "id", op: "=", value: openId ?? -1 }], limit: 1 });
  const open = (one.fresh ? one.rows[0] : undefined) ?? rows.find((r) => r.id === openId);
  // The open memo is gone (deleted here or on another device, or a bad link).
  useEffect(() => {
    if (openId && one.fresh && !one.rows.length) {
      toast("메모를 찾을 수 없습니다 (지워졌을 수 있습니다)", "error");
      setOpenId(null);
    }
  }, [openId, one.fresh, one.rows]);
  // link.memo(id) ("#/memos?open=<id>", a home widget) opens that memo.
  useLinkQuery("/memos", (q) => {
    const id = Number(q.get("open"));
    if (!id) return false;
    setQ("");
    setOpenId(id);
  });

  const go = useNavigate();
  // "새 메모" (header): always a new, empty memo opened for writing. Whatever is
  // typed in the quick-add box stays there (it is saved only by its own Enter / button).
  const addEmpty = async () => {
    const r = await addTextMemo("");
    setOpenId(r.id);
  };
  // Quick add (Enter or the button in the box): the typed text becomes a new
  // memo's body, without opening it.
  const addQuick = async () => {
    const text = quick.trim();
    if (!text) return;
    const r = await addTextMemo(text);
    setQuick("");
    void offerSchedule({ memoId: r.id, before: "", after: text, go });
  };

  return (
    <div>
      <PageHeader
        title="메모"
        icon={<Icon svg={memoIcon} />}
        actions={
          <>
            <SearchBox value={q} onChange={setQ} />
            <button className="btn primary" onClick={addEmpty}><Icon svg={addIcon} /> 새 메모</button>
          </>
        }
      />
      <div className="quick-add">
        <input placeholder="떠오른 생각을 적고 Enter" value={quick} onChange={(e) => setQuick(e.target.value)} onKeyDown={onEnter(addQuick)} />
        <button className="btn" onClick={addQuick} disabled={!quick.trim()} aria-label="메모 저장" title="메모 저장"><Icon svg={sendIcon} size={20} /></button>
      </div>
      {rows.length === 0 ? (
        <Empty>{search ? "검색 결과가 없습니다" : "아직 메모가 없습니다"}</Empty>
      ) : (
        <div className="memo-grid">
          {rows.map((m) => (
            <div key={m.id} className="memo-card" style={{ ["--mc" as any]: m.color || "transparent" }} onClick={() => setOpenId(m.id)}>
              <div className="row nowrap">
                <b className="ellipsis grow">{memoTitle(m)}</b>
                {m.pinned ? <Icon svg={pinnedIcon} size={18} label="고정됨" style={{ color: "var(--accent)" }} /> : null}
              </div>
              <div className="memo-body">{memoPreview(m)}</div>
              <div className="faint small" style={{ marginTop: "auto" }}>{relTs(m.updated_at)}</div>
            </div>
          ))}
        </div>
      )}
      {/* `key`: another memo gets a fresh editor, never the previous one's draft. */}
      {open && <MemoEditor key={open.id} memo={open} onClose={() => setOpenId(null)} />}
    </div>
  );
}
