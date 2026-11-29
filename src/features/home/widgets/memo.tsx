import { useState } from "react";
import { db } from "../../../lib/api";
import { useRows } from "../../../lib/hooks";
import { relTs } from "../../../lib/date";
import { run } from "../../../components/ui";
import { link } from "../../../lib/links";
import { memoPreview, memoTitle } from "../../memos/memoText";
import { F, Note, num } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";

/**
 * 빠른 메모, 메모: 한 줄 메모 저장 / 고른 메모의 앞부분 또는 최근 메모 목록.
 * Two memo widgets: "quickMemo" (a text box that saves a new memo on Enter)
 * and "memo" (one chosen memo's text, or, with none chosen, the latest memos,
 * each row opening that memo via link.memo).
 * Used by: widgets/index.ts.
 */

// ---------- 빠른 메모 ----------
/** Input + 저장: the text becomes the body of a new untitled memo. */
function QuickMemo() {
  const [v, setV] = useState("");
  const save = async () => {
    const t = v.trim();
    if (!t) return;
    if (await run(() => db.upsert("memos", { title: "", body: t }), "메모를 저장했습니다")) setV("");
  };
  // `isComposing`: an Enter that only finishes a Korean syllable is not a save.
  return (
    <div className="w-quick">
      <input placeholder="빠른 메모… (Enter로 저장)" value={v} onChange={(e) => setV(e.target.value)} onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && save()} />
      <button className="btn" onClick={save}>저장</button>
    </div>
  );
}

// ---------- 메모 ----------
/** Setting `memoId`: that memo (OneMemo), or 0/none for the recent list. */
function MemoView({ cfg }: ViewProps) {
  const id = num(cfg.memoId, 0);
  return id ? <OneMemo id={id} /> : <RecentMemos />;
}
/** One memo's title and text (read by id, so it updates as the memo is edited). */
function OneMemo({ id }: { id: number }) {
  const { rows, fresh } = useRows("memos", { filters: [{ col: "id", op: "=", value: id }], limit: 1 });
  const m = rows[0];
  if (!fresh) return null;
  if (!m) return <Note>메모가 지워졌습니다. 설정값 변경에서 다른 메모를 고르세요</Note>;
  const body = memoPreview(m);
  return (
    <div className="w-memo">
      <b>{m.pinned ? "📌 " : ""}{memoTitle(m)}</b>
      {body && <div className="w-memo-body">{body}</div>}
    </div>
  );
}
/** The 30 latest memos, pinned ones first. */
function RecentMemos() {
  const { rows, loading } = useRows("memos", { order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 30 });
  if (!rows.length) return loading ? null : <Note>아직 메모가 없습니다</Note>;
  return (
    <>
      {rows.map((m) => (
        <div key={m.id} className="w-row" tabIndex={0} data-go={link.memo(m.id)}>
          <span className="ellipsis grow">{m.pinned ? "📌 " : ""}{memoTitle(m)}</span>
          <span className="meta">{relTs(m.updated_at)}</span>
        </div>
      ))}
    </>
  );
}
/**
 * Settings: which memo to show. A chosen memo that is not among the 500 listed
 * gets a "지금 고른 메모" entry, so the select never silently shows another one.
 */
function MemoConfig({ cfg, set }: ConfigProps) {
  const { rows } = useRows("memos", { order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 500 });
  const id = num(cfg.memoId, 0);
  return (
    <F label="보여 줄 메모">
      <select value={id} onChange={(e) => set({ memoId: Number(e.target.value) || null })}>
        <option value={0}>최근 메모 목록</option>
        {id > 0 && !rows.some((m) => m.id === id) && <option value={id}>지금 고른 메모</option>}
        {rows.map((m) => (
          <option key={m.id} value={m.id}>{memoTitle(m).slice(0, 40)}</option>
        ))}
      </select>
    </F>
  );
}

export const memoWidgets: WidgetDef[] = [
  { type: "quickMemo", icon: "⚡", label: "빠른 메모", desc: "한 줄 적고 Enter로 메모에 저장", size: [3, 1], path: () => "/memos", View: QuickMemo },
  { type: "memo", icon: "📝", label: "메모", desc: "고른 메모의 앞부분, 또는 최근 메모 목록", size: [2, 2], path: (c) => (num(c.memoId, 0) ? link.memo(num(c.memoId, 0)) : "/memos"), View: MemoView, Config: MemoConfig },
];
