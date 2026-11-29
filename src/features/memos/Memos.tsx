import { useEffect, useState } from "react";
import { useLinkQuery } from "../../lib/links";
import { memoPreview, memoTitle } from "./memoText";
import { db } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { relTs } from "../../lib/date";
import { Empty, PageHeader, SearchBox, toast, useDebounced } from "../../components/ui";
import { MemoEditor } from "./MemoEditor";


export default function Memos() {
  const [q, setQ] = useState("");
  const [quick, setQuick] = useState("");
  const [openId, setOpenId] = useState<number | null>(null);
  const search = useDebounced(q);
  const { rows } = useRows("memos", { search, order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 1000 });
  // The open memo is read by its id, so a memo past the listed ones (a link)
  // opens too and shows every save, whether or not the list loaded.
  const one = useRows("memos", { filters: [{ col: "id", op: "=", value: openId ?? -1 }], limit: 1 });
  const open = (one.fresh ? one.rows[0] : undefined) ?? rows.find((r) => r.id === openId);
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

  const add = async () => {
    const text = quick.trim();
    const r = await db.upsert("memos", { title: "", body: text });
    setQuick("");
    if (!text) setOpenId(r.id);
  };

  return (
    <div>
      <PageHeader title="메모" icon="📝" actions={<SearchBox value={q} onChange={setQ} />} />
      <div className="quick-add">
        <input placeholder="떠오른 생각을 적고 Enter" value={quick} onChange={(e) => setQuick(e.target.value)} onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && add()} />
        <button className="btn primary" onClick={add}>+ 새 메모</button>
      </div>
      {rows.length === 0 ? (
        <Empty>{search ? "검색 결과가 없습니다" : "아직 메모가 없습니다"}</Empty>
      ) : (
        <div className="memo-grid">
          {rows.map((m) => (
            <div key={m.id} className="memo-card" style={{ ["--mc" as any]: m.color || "transparent" }} onClick={() => setOpenId(m.id)}>
              <div className="row nowrap">
                <b className="ellipsis grow">{memoTitle(m)}</b>
                {m.pinned ? <span>📌</span> : null}
              </div>
              <div className="memo-body">{memoPreview(m)}</div>
              <div className="faint small" style={{ marginTop: "auto" }}>{relTs(m.updated_at)}</div>
            </div>
          ))}
        </div>
      )}
      {open && <MemoEditor key={open.id} memo={open} onClose={() => setOpenId(null)} />}
    </div>
  );
}
