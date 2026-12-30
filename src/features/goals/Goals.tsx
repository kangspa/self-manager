import { useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { OptionItem, useOptionSet, useRows } from "../../lib/hooks";
import { today } from "../../lib/date";
import { OptionSetsButton } from "../settings/OptionsSection";
import { Chip, Empty, OptionChip, PageHeader, pressable, SearchBox, Seg, useDebounced } from "../../components/ui";
import { ChoiceMenu, MultiFilter } from "../../components/MultiFilter";
import { firstLive, liveIds } from "../../lib/filters";
import { useChoice, useIdList, usePref } from "../../lib/uiPrefs";
import { GOAL_ORDER, GOAL_SORTS as SORTS, GOAL_SORTS_SHORT, shownStatuses, sortGoals as sorted } from "./goalSort";
import { Icon } from "../../components/Icon";
import flagIcon from "@material-symbols/svg-400/rounded/flag.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import listIcon from "@material-symbols/svg-400/rounded/view_list.svg?raw";
import cardsIcon from "@material-symbols/svg-400/rounded/grid_view.svg?raw";

/**
 * 목표 page (route /goals): every goal grouped by status ("상태별" board) or by
 * category, each group drawn as cards or as list rows (one button switches).
 *
 * Flow: category/status filters and a search -> useRows reads the goals in the
 * manual order -> sortGoals applies the chosen date sort -> grouped and drawn.
 * "새 목표" (header) or a board column's "추가" inserts an empty goal right away and
 * opens its page, GoalDetail (/goals/<id>), where it is edited.
 * Grouping, layout, sort and filters are synced preferences (lib/uiPrefs).
 */

/** "start ~ end"; "?" for a missing start, nothing when neither is set. A line breaks only between the dates, not inside one. */
function Period({ g }: { g: Row }) {
  if (!g.start_date && !g.end_date) return null;
  return <><span className="goal-date">{g.start_date ?? "?"} ~</span> <span className="goal-date">{g.end_date}</span></>;
}

/** How far through its date range a goal is (for the portfolio bar): 0..1, or null without a valid range. */
function timeProgress(g: Row) {
  if (!g.start_date || !g.end_date) return null;
  const a = new Date(g.start_date).getTime();
  const b = new Date(g.end_date).getTime();
  const n = new Date(today()).getTime();
  if (b <= a) return null;
  return Math.min(1, Math.max(0, (n - a) / (b - a)));
}

/**
 * One goal as a card: title, status, summary, category, period and the time-elapsed bar.
 * hideStatus drops the status chip where the section header already shows it (status board).
 */
function GoalCard({ g, status, cat, hideStatus, onClick }: { g: Row; status: OptionItem[]; cat: OptionItem[]; hideStatus?: boolean; onClick: () => void }) {
  const p = timeProgress(g);
  return (
    <div className="card click goal-card" {...pressable(onClick)}>
      <div className="row nowrap goal-card-head">
        <b className="ellipsis grow">{g.title || "제목 없음"}</b>
        {!hideStatus && <OptionChip options={status} id={g.status_id} />}
      </div>
      {g.summary && <div className="muted small goal-card-summary">{g.summary}</div>}
      <div className="row" style={{ marginTop: "auto" }}>
        <OptionChip options={cat} id={g.category_id} />
        <span className="faint small"><Period g={g} /></span>
      </div>
      {/* The bar's meaning is written out: a title tooltip never shows on touch. */}
      {p !== null && (
        <div className="row nowrap" style={{ gap: 8 }}>
          <div className="progress grow" role="img" aria-label={`기간 경과 ${Math.round(p * 100)}%`}>
            <div style={{ width: `${p * 100}%` }} />
          </div>
          <span className="faint small tabnum">경과 {Math.round(p * 100)}%</span>
        </div>
      )}
    </div>
  );
}

/** One goal as a list row: title, summary, then chips and period on lines of their own, so a phone row never squeezes the title to nothing. */
function GoalRow({ g, status, cat, hideStatus, onClick }: { g: Row; status: OptionItem[]; cat: OptionItem[]; hideStatus?: boolean; onClick: () => void }) {
  return (
    <div className="list-row click" {...pressable(onClick)}>
      <div className="grow">
        <b className="ellipsis" style={{ display: "block" }}>{g.title || "제목 없음"}</b>
        {g.summary && <div className="muted small goal-row-summary">{g.summary}</div>}
        <div className="row small" style={{ gap: 6, marginTop: 2 }}>
          <OptionChip options={cat} id={g.category_id} />
          {!hideStatus && <OptionChip options={status} id={g.status_id} />}
          <span className="faint"><Period g={g} /></span>
        </div>
      </div>
    </div>
  );
}

/** The goals list page. No props. */
export default function Goals() {
  const nav = useNavigate();
  const { rows: stored, ready: statusReady } = useOptionSet("goal.status");
  const status = shownStatuses(stored);
  const { rows: cat, ready: catReady } = useOptionSet("goal.category");
  // View, filters and order are remembered (and shared by the profile's devices).
  const [view, setView] = useChoice("goals.view", ["board", "category"] as const, "board");
  // Up to 0.5.5 the list was a third view, "list": who left it there keeps rows, now in groups.
  const [lastView] = usePref("goals.view");
  const [layout, setLayout] = useChoice("goals.layout", ["cards", "list"] as const, lastView === "list" ? "list" : "cards");
  const [sort, setSort] = useChoice("goals.sort", SORTS.map(([k]) => k), "manual");
  const [fCat, setFCat] = useIdList("goals.filter.category");
  const [fStatus, setFStatus] = useIdList("goals.filter.status");
  const [q, setQ] = useState("");
  const search = useDebounced(q);
  // A remembered value that was deleted since filters nothing (never hides goals).
  const lCat = liveIds(fCat, cat);
  const lStatus = liveIds(fStatus, status);
  const filters = [
    ...(lCat.length ? [{ col: "category_id", op: "in" as const, value: lCat }] : []),
    ...(lStatus.length ? [{ col: "status_id", op: "in" as const, value: lStatus }] : []),
  ];
  const loaded = useRows("goals", { search, filters, order: GOAL_ORDER, limit: 5000 });
  const rows = sorted(loaded.rows, sort);
  // Nothing is drawn until the first goals for the real filters are there (the
  // filters need the option sets). After that a changed filter or search keeps
  // the goals before it on screen until its own arrive.
  const first = useRef(false);
  if (statusReady && catReady && loaded.fresh) first.current = true;
  const drawn = first.current;

  /** Creates an empty goal (in a board column's status, or the first status) and opens it. */
  const add = async (status_id?: number) => {
    const r = await db.upsert("goals", { title: "", status_id: status_id ?? firstLive(stored), start_date: today() });
    // GoalDetail takes it away again when it is left with nothing in it.
    nav(`/goals/${r.id}`, { state: { made: r.updated_at } });
  };

  // The sections to draw. Board: one per status (only the filtered ones), category:
  // one per category. A hidden (archived) status has no `id`: it shows only while
  // goals still have it, without "추가". Both end with a "none" bucket for goals
  // whose option is unset or deleted.
  const groups: { key: string; label: string; color?: string | null; id?: number; items: Row[] }[] =
    view === "board"
      ? [...status.filter((s) => !lStatus.length || lStatus.includes(s.id)).map((s) => ({ key: `s${s.id}`, label: s.label, color: s.color, id: s.archived ? undefined : s.id, items: rows.filter((g) => g.status_id === s.id) })), { key: "none", label: "상태 없음", items: rows.filter((g) => !status.some((s) => s.id === g.status_id)) }]
      : [...cat.map((c) => ({ key: `c${c.id}`, label: c.label, color: c.color, items: rows.filter((g) => g.category_id === c.id) })), { key: "none", label: "카테고리 없음", items: rows.filter((g) => !cat.some((c) => c.id === g.category_id)) }];

  const empty = drawn && rows.length === 0 && <Empty>{filters.length || search ? "조건에 맞는 목표가 없습니다" : "이루고 싶은 목표를 기록하고, 분기·월·주 단위로 진행 상황을 남겨 보세요"}</Empty>;

  return (
    <div className="goals-page">
      <PageHeader
        title="목표"
        icon={<Icon svg={flagIcon} />}
        actions={
          <>
            <SearchBox value={q} onChange={setQ} />
            <OptionSetsButton prefix="goal." />
            <button className="btn primary" aria-label="새 목표" title="새 목표" onClick={() => add()}><Icon svg={addIcon} /> <span className="btn-label">새 목표</span></button>
          </>
        }
      />
      {/* A phone draws the filters, the sort and 필터 해제 as a fixed 2 x 2 grid under the
          view and layout switches (.goals-filters). 필터 해제 is always there, so nothing moves with it. */}
      <div className="row goals-bar" style={{ marginBottom: 16 }}>
        <Seg value={view} items={[["board", "상태별"], ["category", "카테고리별"]]} onChange={(v) => { if (lastView === "list") setLayout(layout); setView(v); }} />
        {/* The icon shows what a press changes to. */}
        <button className="btn goals-switch" aria-label={layout === "cards" ? "리스트로 보기" : "카드로 보기"} title={layout === "cards" ? "리스트로 보기" : "카드로 보기"} onClick={() => setLayout(layout === "cards" ? "list" : "cards")}>
          <Icon svg={layout === "cards" ? listIcon : cardsIcon} />
        </button>
        <div className="goals-filters">
          <MultiFilter label="카테고리" fit options={cat} value={fCat} onChange={setFCat} />
          <MultiFilter label="상태" widthOf="카테고리" fit options={status} value={fStatus} onChange={setFStatus} />
          <ChoiceMenu label="정렬" value={sort} items={SORTS} short={GOAL_SORTS_SHORT} onChange={setSort} />
          <button className="btn ghost goals-clear" disabled={lCat.length + lStatus.length === 0} onClick={() => { setFCat([]); setFStatus([]); }}>필터 해제</button>
        </div>
        <span className="faint small tabnum goals-count">{drawn && `${rows.length}개`}</span>
      </div>
      {view !== "board" && empty}
      {drawn && (
        // Empty sections are hidden, except board status columns (they keep their "추가" button).
        groups.filter((gr) => gr.items.length || (view === "board" && gr.id)).map((gr) => (
          <div key={gr.key} className="section">
            <div className="section-title">
              <span className="row"><Chip label={gr.label} color={gr.color} /> <span className="faint small">{gr.items.length}</span></span>
              {view === "board" && gr.id && <button className="btn sm ghost" onClick={() => add(gr.id)}><Icon svg={addIcon} /> 추가</button>}
            </div>
            {gr.items.length > 0 && (
              <div className={layout === "cards" ? "grid3 goal-cards" : "list"}>
                {gr.items.map((g) => {
                  const Goal = layout === "cards" ? GoalCard : GoalRow;
                  return <Goal key={g.id} g={g} status={status} cat={cat} hideStatus={view === "board"} onClick={() => nav(`/goals/${g.id}`)} />;
                })}
              </div>
            )}
          </div>
        ))
      )}
      {/* The board keeps its status columns with nothing in them, so the message goes below them. */}
      {view === "board" && empty}
    </div>
  );
}
