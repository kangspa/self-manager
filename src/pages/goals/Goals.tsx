import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { OptionItem, useOptions, useRows } from "../../lib/hooks";
import { today } from "../../lib/date";
import { OptionSetsButton } from "../settings/OptionsSection";
import { Chip, Empty, OptionChip, PageHeader, SearchBox, useDebounced } from "../../components/ui";
import { MultiFilter } from "../../components/MultiFilter";
import { useChoice, useIdList } from "../../lib/uiPrefs";

/** List order: the order you arranged, or by a date (goals without that date go last). */
type Sort = "manual" | "start_asc" | "start_desc" | "end_asc" | "end_desc";
const SORTS: [Sort, string][] = [["manual", "기본 순서"], ["start_asc", "시작일 빠른순"], ["start_desc", "시작일 늦은순"], ["end_asc", "종료일 빠른순"], ["end_desc", "종료일 늦은순"]];
function sorted(rows: Row[], s: Sort) {
  if (s === "manual") return rows;
  const col = s.startsWith("start") ? "start_date" : "end_date";
  const dir = s.endsWith("asc") ? 1 : -1;
  return [...rows].sort((a, b) => {
    const x = a[col] as string | null;
    const y = b[col] as string | null;
    if (!x || !y) return x ? -1 : y ? 1 : 0;
    return x < y ? -dir : x > y ? dir : 0;
  });
}

function period(g: Row) {
  if (!g.start_date && !g.end_date) return "";
  return `${g.start_date ?? "?"} ~ ${g.end_date ?? ""}`;
}

/** How far through its date range a goal is (for the portfolio bar). */
function timeProgress(g: Row) {
  if (!g.start_date || !g.end_date) return null;
  const a = new Date(g.start_date).getTime();
  const b = new Date(g.end_date).getTime();
  const n = new Date(today()).getTime();
  if (b <= a) return null;
  return Math.min(1, Math.max(0, (n - a) / (b - a)));
}

function GoalCard({ g, status, cat, onClick }: { g: Row; status: OptionItem[]; cat: OptionItem[]; onClick: () => void }) {
  const p = timeProgress(g);
  return (
    <div className="card click" onClick={onClick} style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      <div className="row nowrap">
        <b className="ellipsis grow">{g.title || "제목 없음"}</b>
        <OptionChip options={status} id={g.status_id} />
      </div>
      {g.summary && <div className="muted small" style={{ whiteSpace: "pre-wrap" }}>{g.summary}</div>}
      <div className="row" style={{ marginTop: "auto" }}>
        <OptionChip options={cat} id={g.category_id} />
        <span className="faint small">{period(g)}</span>
      </div>
      {p !== null && (
        <div className="progress" title={`기간 경과 ${Math.round(p * 100)}%`}>
          <div style={{ width: `${p * 100}%` }} />
        </div>
      )}
    </div>
  );
}

export default function Goals() {
  const nav = useNavigate();
  const status = useOptions("goal.status");
  const cat = useOptions("goal.category");
  // View, filters and order are remembered (and shared by the profile's devices).
  const [view, setView] = useChoice("goals.view", ["board", "category", "list"] as const, "board");
  const [sort, setSort] = useChoice("goals.sort", SORTS.map(([k]) => k), "manual");
  const [fCat, setFCat] = useIdList("goals.filter.category");
  const [fStatus, setFStatus] = useIdList("goals.filter.status");
  const [q, setQ] = useState("");
  const search = useDebounced(q);
  // A remembered value that was deleted since filters nothing (never hides goals).
  const lCat = fCat.filter((id) => cat.some((c) => c.id === id));
  const lStatus = fStatus.filter((id) => status.some((s) => s.id === id));
  const filters = [
    ...(lCat.length ? [{ col: "category_id", op: "in" as const, value: lCat }] : []),
    ...(lStatus.length ? [{ col: "status_id", op: "in" as const, value: lStatus }] : []),
  ];
  const loaded = useRows("goals", { search, filters, order: [["sort", "asc"], ["start_date", "asc"], ["id", "desc"]], limit: 5000 });
  const rows = sorted(loaded.rows, sort);

  const add = async (status_id?: number) => {
    const r = await db.upsert("goals", { title: "", status_id: status_id ?? status[0]?.id ?? null, start_date: today() });
    nav(`/goals/${r.id}`);
  };

  const groups: { key: string; label: string; color?: string | null; id?: number; items: Row[] }[] =
    view === "board"
      ? [...status.filter((s) => !s.archived && (!lStatus.length || lStatus.includes(s.id))).map((s) => ({ key: `s${s.id}`, label: s.label, color: s.color, id: s.id, items: rows.filter((g) => g.status_id === s.id) })), { key: "none", label: "상태 없음", items: rows.filter((g) => !status.some((s) => s.id === g.status_id)) }]
      : view === "category"
        ? [...cat.map((c) => ({ key: `c${c.id}`, label: c.label, color: c.color, items: rows.filter((g) => g.category_id === c.id) })), { key: "none", label: "카테고리 없음", items: rows.filter((g) => !cat.some((c) => c.id === g.category_id)) }]
        : [{ key: "all", label: "", items: rows }];

  return (
    <div>
      <PageHeader
        title="개인 목표"
        icon="🎯"
        actions={
          <>
            <SearchBox value={q} onChange={setQ} />
            <OptionSetsButton prefix="goal." />
            <button className="btn primary" onClick={() => add()}>+ 새 목표</button>
          </>
        }
      />
      <div className="row" style={{ marginBottom: 16 }}>
        <div className="seg">
          {([["board", "상태별"], ["category", "카테고리별"], ["list", "목록"]] as const).map(([k, l]) => (
            <button key={k} className={view === k ? "on" : ""} onClick={() => setView(k)}>{l}</button>
          ))}
        </div>
        <MultiFilter label="카테고리" options={cat} value={fCat} onChange={setFCat} />
        <MultiFilter label="상태" options={status} value={fStatus} onChange={setFStatus} />
        {lCat.length + lStatus.length > 0 && <button className="link-btn small" onClick={() => (setFCat([]), setFStatus([]))}>필터 해제</button>}
        <select value={sort} onChange={(e) => setSort(e.target.value as Sort)} title="정렬" style={{ width: "auto" }}>
          {SORTS.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
        <span className="faint small">{rows.length}개</span>
      </div>
      {rows.length === 0 && <Empty>{filters.length || search ? "조건에 맞는 목표가 없습니다" : "이루고 싶은 목표를 기록하고, 분기·월·주 단위로 진행 상황을 남겨 보세요"}</Empty>}
      {view === "list" ? (
        <div className="list">
          {rows.map((g) => (
            <div key={g.id} className="list-row click" onClick={() => nav(`/goals/${g.id}`)}>
              <b className="grow ellipsis">{g.title || "제목 없음"}</b>
              <OptionChip options={cat} id={g.category_id} />
              <OptionChip options={status} id={g.status_id} />
              <span className="meta">{period(g)}</span>
            </div>
          ))}
        </div>
      ) : (
        groups.filter((gr) => gr.items.length || (view === "board" && gr.id)).map((gr) => (
          <div key={gr.key} className="section">
            <div className="section-title">
              <span className="row"><Chip label={gr.label} color={gr.color} /> <span className="faint small">{gr.items.length}</span></span>
              {view === "board" && gr.id && <button className="btn sm ghost" onClick={() => add(gr.id)}>+ 추가</button>}
            </div>
            <div className="grid3">
              {gr.items.map((g) => <GoalCard key={g.id} g={g} status={status} cat={cat} onClick={() => nav(`/goals/${g.id}`)} />)}
            </div>
          </div>
        ))
      )}
    </div>
  );
}
