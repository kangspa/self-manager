import { memo, useEffect, useRef, useState } from "react";
import { useLinkQuery } from "../../lib/links";
import { addTextMemo, memoPreview, memoTitle } from "./memoText";
import type { Row } from "../../lib/api";
import { useOnce, useRows } from "../../lib/hooks";
import { relTs } from "../../lib/date";
import { Empty, PageHeader, pressable, SearchBox, toast, useDebounced } from "../../components/ui";
import { Icon } from "../../components/Icon";
import { holdOrder } from "../../lib/heldRows";
import { MemoEditor } from "./MemoEditor";
import memoIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import pinnedIcon from "@material-symbols/svg-400/rounded/keep-fill.svg?raw";

/**
 * The memo page (route "/memos"): a search box and the memo cards (pinned
 * first, then latest edited; the order of the last save is applied when the
 * editor closes, so no card moves behind it while writing). Clicking a card, or arriving by a link such as
 * "#/memos?open=5", opens it in MemoEditor. The search box and "새 메모" sit in
 * the app header (PageHeader); on a phone they share the title's line, with
 * "새 메모" shown as its icon only (the shared phone header rules in styles.css).
 *
 * Used by: app/App.tsx (route).
 */

// A card's texts, worked out again only when the memo's own text changed: every autosave of the open
// memo and every search key redraws all cards, and each text is parsed from the editor's JSON.
type Text = { title: string; body: string };
const CardTitle = memo(({ title, body }: Text) => <>{memoTitle({ title, body } as unknown as Row)}</>);
/** The card shows six lines (styles.css): 1,000 characters are more than fit. */
const CardBody = memo(({ title, body }: Text) => <>{memoPreview({ title, body } as unknown as Row).slice(0, 1000)}</>);

/** The memo page; `openId` is the memo open in the editor (null = none). */
export default function Memos() {
  const [q, setQ] = useState("");
  const [openId, setOpenId] = useState<number | null>(null);
  // The search runs once typing pauses, not on every key.
  const search = useDebounced(q);
  const { rows, loading } = useRows("memos", { search, order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 1000 });
  // Pinning, a colour or typing re-sorts the query's rows at once; the cards follow on closing.
  const drawn = useRef<number[]>([]);
  const cards = openId === null ? rows : holdOrder(drawn.current, rows);
  drawn.current = cards.map((r) => r.id);
  // The open memo is read by its id, so a memo past the listed ones (a link)
  // opens too and shows every save, whether or not the list loaded.
  const one = useRows("memos", { filters: [{ col: "id", op: "=", value: openId ?? -1 }], limit: 1 });
  const open = (one.fresh ? one.rows[0] : undefined) ?? rows.find((r) => r.id === openId);
  // The open memo is gone (deleted here or on another device, or a bad link).
  useEffect(() => {
    if (openId && one.fresh && !one.failed && !one.rows.length) {
      toast("메모를 찾을 수 없습니다 (지워졌을 수 있습니다)", "error");
      setOpenId(null);
    }
  }, [openId, one.fresh, one.failed, one.rows]);
  // link.memo(id) ("#/memos?open=<id>", a home widget) opens that memo; link.newMemo starts one.
  useLinkQuery("/memos", (q) => {
    if (q.get("new")) return void addEmpty();
    const id = Number(q.get("open"));
    if (!id) return false;
    setQ("");
    setOpenId(id);
  });

  // The memo "새 메모" just made (MemoEditor deletes it if closed still empty).
  const [freshId, setFreshId] = useState<number | null>(null);
  // "새 메모" (header): always a new, empty memo opened for writing.
  const addEmpty = useOnce(async () => {
    const r = await addTextMemo("");
    setFreshId(r.id);
    setOpenId(r.id);
  });

  return (
    <div>
      <PageHeader
        title="메모"
        icon={<Icon svg={memoIcon} />}
        actions={
          <>
            <SearchBox value={q} onChange={setQ} />
            <button className="btn primary memo-add" onClick={addEmpty} aria-label="새 메모" title="새 메모"><Icon svg={addIcon} /> <span className="btn-label">새 메모</span></button>
          </>
        }
      />
      {loading ? null : rows.length === 0 ? (
        <Empty action={!search && <button className="btn primary" onClick={addEmpty}>새 메모</button>}>{search ? "검색 결과가 없습니다" : "아직 메모가 없습니다"}</Empty>
      ) : (
        <div className="memo-grid">
          {cards.map((m) => (
            <div key={m.id} className="memo-card" style={{ ["--mc" as any]: m.color || "transparent" }} {...pressable(() => setOpenId(m.id))}>
              <div className="row nowrap">
                <b className="ellipsis grow"><CardTitle title={m.title} body={m.body} /></b>
                {m.pinned ? <Icon svg={pinnedIcon} size={18} label="고정됨" style={{ color: "var(--accent)" }} /> : null}
              </div>
              <div className="memo-body"><CardBody title={m.title} body={m.body} /></div>
              <div className="faint small" style={{ marginTop: "auto" }}>{relTs(m.updated_at)}</div>
            </div>
          ))}
        </div>
      )}
      {/* `key`: another memo gets a fresh editor, never the previous one's draft. */}
      {open && (
        <MemoEditor
          key={open.id}
          memo={open}
          fresh={open.id === freshId}
          onClose={() => {
            setOpenId(null);
            setFreshId(null);
          }}
        />
      )}
    </div>
  );
}
