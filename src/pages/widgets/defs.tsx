import { ComponentType, ReactNode, useState } from "react";
import { api, db, Filter, Row } from "../../lib/api";
import { OptionItem, useLoad, useOptions, useRows, useStats } from "../../lib/hooks";
import { addDays, daysBetween, daysUntil, fmtDate, monthRange, parseYmd, relTs, today, weekRange, WEEKDAYS, won } from "../../lib/date";
import { Basis, basisCol, dashRange, DASH_PERIODS, DashPeriod, monthsAgo } from "../../lib/ledger";
import { GOAL_ORDER, GOAL_SORTS, GoalSort, sortGoals } from "../../lib/goalSort";
import { richFirstLine, richPlain } from "../../lib/rich";
import { setPref } from "../../lib/uiPrefs";
import { useWeekStart } from "../../lib/weekStart";
import { Chip, OptionChip, run } from "../../components/ui";
import { MultiFilter } from "../../components/MultiFilter";
import { PresetIcon } from "../../components/EmojiPicker";
import { DayModal, toggleCheck } from "../Daily";

export type Cfg = Record<string, unknown>;
export type ViewProps = { cfg: Cfg; w: number; h: number };
export type ConfigProps = { cfg: Cfg; set: (patch: Cfg) => void };

/**
 * A kind of home widget. A tap opens `path` (or the row's own `data-go` link);
 * `Config`, when there is one, is what "설정값 변경" edits.
 */
export type WidgetDef = {
  type: string;
  icon: string;
  label: string;
  desc: string;
  /** Size when added, in cells. */
  size: [number, number];
  path: (cfg: Cfg) => string;
  /** Runs right before opening `path` (e.g. which tab the page opens on). */
  onOpen?: (cfg: Cfg) => void;
  /** A short note beside the label (the period shown, ...). */
  note?: (cfg: Cfg) => string;
  View: ComponentType<ViewProps>;
  Config?: ComponentType<ConfigProps>;
};

// ---------- small helpers ----------
const num = (v: unknown, d: number) => (typeof v === "number" && Number.isFinite(v) ? v : d);
function pick<T extends string | number>(v: unknown, items: readonly (readonly [T, string])[], d: T): T {
  return items.some(([k]) => k === v) ? (v as T) : d;
}
const ids = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : []);
/** A chosen option that was deleted since filters nothing (never hides rows). */
const live = (list: number[], opts: { id: number }[]) => list.filter((id) => opts.some((o) => o.id === id));
const labelOf = <T,>(items: readonly (readonly [T, string])[], v: T) => items.find(([k]) => k === v)?.[1] ?? "";
const md = (s?: string | null) => (s ?? "").slice(5, 10).replace("-", "/");

const Note = ({ children }: { children: ReactNode }) => <div className="w-empty">{children}</div>;

/** A labelled block in a settings dialog (not a <label>: it holds buttons). */
function F({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      {children}
    </div>
  );
}
function Seg<T extends string | number>({ value, items, onChange }: { value: T; items: readonly (readonly [T, string])[]; onChange: (v: T) => void }) {
  return (
    <div className="seg" style={{ flexWrap: "wrap" }}>
      {items.map(([k, l]) => (
        <button key={String(k)} type="button" className={value === k ? "on" : ""} onClick={() => onChange(k)}>{l}</button>
      ))}
    </div>
  );
}

/** An option set with its loading state (filters wait for it: no unfiltered flash). */
function useOpts(setKey: string) {
  const r = useRows<OptionItem>("option_items", { filters: [{ col: "set_key", op: "=", value: setKey }], order: [["sort", "asc"], ["id", "asc"]] });
  return { rows: r.rows, ready: !r.loading };
}

// ---------- 빠른 메모 ----------
function QuickMemo() {
  const [v, setV] = useState("");
  const save = async () => {
    const t = v.trim();
    if (!t) return;
    if (await run(() => db.upsert("memos", { title: "", body: t }), "메모를 저장했습니다")) setV("");
  };
  return (
    <div className="w-quick">
      <input placeholder="빠른 메모… (Enter로 저장)" value={v} onChange={(e) => setV(e.target.value)} onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && save()} />
      <button className="btn" onClick={save}>저장</button>
    </div>
  );
}

// ---------- 메모 ----------
const memoTitle = (m: Row) => m.title || richFirstLine(m.body) || "제목 없음";
function MemoView({ cfg }: ViewProps) {
  const id = num(cfg.memoId, 0);
  return id ? <OneMemo id={id} /> : <RecentMemos />;
}
function OneMemo({ id }: { id: number }) {
  const { rows, fresh } = useRows("memos", { filters: [{ col: "id", op: "=", value: id }], limit: 1 });
  const m = rows[0];
  if (!fresh) return null;
  if (!m) return <Note>메모가 지워졌습니다. 설정값 변경에서 다른 메모를 고르세요</Note>;
  const text = richPlain(m.body);
  const body = m.title ? text : text.split("\n").filter((l) => l.trim()).slice(1).join("\n");
  return (
    <div className="w-memo">
      <b>{m.pinned ? "📌 " : ""}{memoTitle(m)}</b>
      {body && <div className="w-memo-body">{body}</div>}
    </div>
  );
}
function RecentMemos() {
  const { rows, loading } = useRows("memos", { order: [["pinned", "desc"], ["updated_at", "desc"]], limit: 30 });
  if (!rows.length) return loading ? null : <Note>아직 메모가 없습니다</Note>;
  return (
    <>
      {rows.map((m) => (
        <div key={m.id} className="w-row" tabIndex={0} data-go={`/memos?open=${m.id}`}>
          <span className="ellipsis grow">{m.pinned ? "📌 " : ""}{memoTitle(m)}</span>
          <span className="meta">{relTs(m.updated_at)}</span>
        </div>
      ))}
    </>
  );
}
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

// ---------- 체크리스트 ----------
const TASK_MODES = [["due", "3일 안 마감"], ["all", "미완료 전체"]] as const;
function TasksView({ cfg }: ViewProps) {
  const mode = pick(cfg.mode, TASK_MODES, "due");
  const t = today();
  const { rows, loading } = useRows("tasks", { filters: [{ col: "done_at", op: "null" }], order: [["due_at", "asc"], ["id", "desc"]], limit: 300 });
  // Dated ones first (soonest), then the rest.
  const list = (mode === "all" ? [...rows] : rows.filter((x) => x.due_at && x.due_at.slice(0, 10) <= addDays(t, 3))).sort((a, b) => (a.due_at ? 0 : 1) - (b.due_at ? 0 : 1));
  if (!list.length) return loading ? null : <Note>{mode === "all" ? "남은 할 일이 없습니다" : "3일 안에 마감인 할 일이 없습니다"}</Note>;
  return (
    <>
      {list.map((x) => {
        const n = x.due_at ? daysUntil(x.due_at) : null;
        return (
          <div key={x.id} className="w-row">
            <input type="checkbox" onChange={() => db.upsert("tasks", { id: x.id, done_at: Date.now() })} aria-label={`${x.title} 완료`} />
            <span className="ellipsis grow">{x.title || "제목 없음"}</span>
            {n !== null && <span className="meta" style={{ color: n < 0 ? "var(--danger)" : undefined }}>{n < 0 ? `${-n}일 지남` : n === 0 ? "오늘" : `D-${n}`}</span>}
          </div>
        );
      })}
    </>
  );
}
const TasksConfig = ({ cfg, set }: ConfigProps) => (
  <F label="보여 줄 할 일"><Seg value={pick(cfg.mode, TASK_MODES, "due")} items={TASK_MODES} onChange={(mode) => set({ mode })} /></F>
);

// ---------- 일정 ----------
const EVENT_DAYS = [[1, "오늘"], [3, "3일"], [7, "7일"]] as const;
function EventsView({ cfg }: ViewProps) {
  const days = pick(cfg.days, EVENT_DAYS, 1);
  const t = today();
  const { rows, fresh } = useRows("events", { filters: [{ col: "start_at", op: ">=", value: t }, { col: "start_at", op: "<", value: addDays(t, days) }], order: [["start_at", "asc"]], limit: 200 });
  if (!fresh) return null;
  if (!rows.length) return <Note>일정 없음</Note>;
  return (
    <>
      {rows.map((e) => (
        <div key={e.id} className="w-row">
          <span className="meta">{days > 1 ? `${md(e.start_at)} ` : ""}{e.all_day ? "종일" : e.start_at.slice(11, 16)}</span>
          <span className="ellipsis grow">{e.title}</span>
        </div>
      ))}
    </>
  );
}
const EventsConfig = ({ cfg, set }: ConfigProps) => (
  <F label="기간"><Seg value={pick(cfg.days, EVENT_DAYS, 1)} items={EVENT_DAYS} onChange={(days) => set({ days })} /></F>
);

// ---------- 지출 내역 ----------
const EX_RANGES = [["month", "이번 달"], ["1", "최근 1개월"], ["3", "최근 3개월"], ["6", "최근 6개월"], ["12", "최근 1년"], ["all", "전체 기간"]] as const;
const BASES = [["purchase", "구매일"], ["paid", "출금일"], ["delivery", "배송일"]] as const;
const ORDERS = [["desc", "최신순"], ["asc", "오래된순"]] as const;
function ExpensesView({ cfg }: ViewProps) {
  const loc = useOpts("expense.location");
  const item = useOpts("expense.item");
  const status = useOpts("expense.status");
  const basis: Basis = pick(cfg.basis, BASES, "purchase");
  const range = pick(cfg.range, EX_RANGES, "month");
  const order = pick(cfg.order, ORDERS, "desc");
  const col = basisCol(basis);
  const [from, to] = range === "month" ? monthRange(new Date()) : range === "all" ? [null, null] : [monthsAgo(Number(range)), today()];
  const filters: Filter[] = [];
  if (from) filters.push({ col, op: ">=", value: from });
  if (to) filters.push({ col, op: "<", value: `${to} 99` });
  if (!from && !to && basis === "delivery") filters.push({ col, op: "notnull" });
  ([["location_id", "loc", loc.rows], ["item_id", "item", item.rows], ["status_id", "status", status.rows]] as const).forEach(([c, k, opts]) => {
    const l = live(ids(cfg[k]), opts);
    if (l.length) filters.push({ col: c, op: "in", value: l });
  });
  const ready = loc.ready && item.ready && status.ready;
  const { rows, fresh } = useRows("expenses", { filters, order: [[col, order], ["id", order]], limit: 50 });
  const st = useStats("expenses", { filters }, "amount", col);
  const day = (r: Row) => (basis === "paid" ? r.paid_at || r.purchased_at : basis === "delivery" ? r.expected_delivery : r.purchased_at) ?? "";
  if (!ready || !fresh) return null;
  return (
    <>
      <div className="w-sum">{!st ? "계산 중…" : st.ok ? <>{st.count.toLocaleString("ko-KR")}건 · <b>{won(st.sum)}</b></> : "합계를 계산하지 못했습니다"}</div>
      {rows.length === 0 && <Note>지출이 없습니다</Note>}
      {rows.map((r) => (
        <div key={r.id} className="w-row" tabIndex={0} data-go={`/ledger/list?edit=${r.id}`}>
          <span className="meta">{md(day(r))}</span>
          <span className="ellipsis grow">{r.name || "이름 없음"}</span>
          <span className="meta">{won(r.amount)}</span>
        </div>
      ))}
    </>
  );
}
function ExpensesConfig({ cfg, set }: ConfigProps) {
  const loc = useOptions("expense.location");
  const item = useOptions("expense.item");
  const status = useOptions("expense.status");
  return (
    <div className="stack">
      <F label="기간">
        <select value={pick(cfg.range, EX_RANGES, "month")} onChange={(e) => set({ range: e.target.value })}>
          {EX_RANGES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
      </F>
      <F label="날짜 기준"><Seg value={pick(cfg.basis, BASES, "purchase")} items={BASES} onChange={(basis) => set({ basis })} /></F>
      <F label="정렬"><Seg value={pick(cfg.order, ORDERS, "desc")} items={ORDERS} onChange={(order) => set({ order })} /></F>
      <F label="필터 (고르지 않으면 전체)">
        <div className="row">
          <MultiFilter label="결제 위치" options={loc} value={ids(cfg.loc)} onChange={(v) => set({ loc: v })} />
          <MultiFilter label="품목" options={item} value={ids(cfg.item)} onChange={(v) => set({ item: v })} />
          <MultiFilter label="상태" options={status} value={ids(cfg.status)} onChange={(v) => set({ status: v })} />
        </div>
      </F>
    </div>
  );
}

// ---------- 가계부 대시보드 ----------
const DASH_BASES = [["purchase", "구매일"], ["paid", "출금일"]] as const;
function DashView({ cfg, h }: ViewProps) {
  const p: DashPeriod = pick(cfg.period, DASH_PERIODS, "month");
  const byPaid = cfg.basis === "paid";
  const [from, to] = dashRange(p);
  const key = `${from}|${to}|${byPaid}`;
  const { data } = useLoad(() => api.expenseDashboard(from, to, byPaid).then((d) => ({ key, d })), [key], ["expenses", "subscriptions", "option_items"]);
  const d = data?.key === key ? data.d : null;
  if (!d) return <Note>불러오는 중…</Note>;
  const end = to < today() ? to : today();
  const days = Math.max(1, Math.round((parseYmd(end).getTime() - parseYmd(from).getTime()) / 86400000) + 1);
  const items = (d.by_item as { label: string | null; color: string | null; total: number }[]).slice(0, Math.max(0, h * 2 - 1));
  return (
    <>
      <div className="w-big">{won(d.total)}</div>
      <div className="faint small">{d.count}건 · 하루 평균 {won(d.total / days)}</div>
      {items.map((r, i) => (
        <div key={i} className="w-hbar">
          <span className="ellipsis">{r.label ?? "미지정"}</span>
          <div className="hbar-track"><div className="hbar-fill" style={{ width: `${(r.total / Math.max(1, d.total)) * 100}%`, ["--c" as any]: r.color || "#9b9b9b" }} /></div>
          <span className="meta">{won(r.total)}</span>
        </div>
      ))}
    </>
  );
}
function DashConfig({ cfg, set }: ConfigProps) {
  return (
    <div className="stack">
      <F label="기간"><Seg value={pick(cfg.period, DASH_PERIODS, "month")} items={DASH_PERIODS} onChange={(period) => set({ period })} /></F>
      <F label="날짜 기준"><Seg value={pick(cfg.basis, DASH_BASES, "purchase")} items={DASH_BASES} onChange={(basis) => set({ basis })} /></F>
    </div>
  );
}

// ---------- 정기 결제 ----------
const SUB_DAYS = [[7, "7일"], [14, "14일"], [30, "30일"]] as const;
function SubsView({ cfg }: ViewProps) {
  const days = pick(cfg.days, SUB_DAYS, 7);
  const t = today();
  const { data } = useLoad(() => api.subscriptionSchedule(t, addDays(t, days)).then((d) => ({ key: `${t}|${days}`, d })), [t, days], ["subscriptions"]);
  const list = data?.key === `${t}|${days}` ? data.d : null;
  if (!list) return null;
  if (!list.length) return <Note>예정된 결제 없음</Note>;
  return (
    <>
      <div className="w-sum">{list.length}건 · <b>{won(list.reduce((s, x) => s + (x.amount ?? 0), 0))}</b></div>
      {list.map((s, i) => (
        <div key={i} className="w-row">
          <span className="meta">{fmtDate(s.date)}</span>
          <span className="ellipsis grow">{s.name}</span>
          <span className="meta">{won(s.amount)}</span>
        </div>
      ))}
    </>
  );
}
const SubsConfig = ({ cfg, set }: ConfigProps) => (
  <F label="앞으로 며칠"><Seg value={pick(cfg.days, SUB_DAYS, 7)} items={SUB_DAYS} onChange={(days) => set({ days })} /></F>
);

// ---------- 알림함 ----------
const INBOX_MAX = 100;
function InboxView() {
  const { rows, loading } = useRows("notif_inbox", { filters: [{ col: "status", op: "=", value: "pending" }], order: [["posted_at", "desc"], ["id", "desc"]], limit: INBOX_MAX });
  const apps = useRows("notif_apps").rows;
  if (!rows.length) return loading ? null : <Note>확인할 결제 알림이 없습니다</Note>;
  const app = (p: string) => apps.find((a) => a.package === p)?.label || p;
  return (
    <>
      <div className="w-sum">확인 필요 <b>{rows.length >= INBOX_MAX ? `${INBOX_MAX}건 이상` : `${rows.length}건`}</b></div>
      {rows.map((n) => (
        <div key={n.id} className="w-row">
          <span className="ellipsis grow"><span className="faint">{app(n.package)} · </span>{n.text || n.title}</span>
          <span className="meta">{relTs(n.posted_at)}</span>
        </div>
      ))}
    </>
  );
}

// ---------- 목표 ----------
function GoalsView({ cfg }: ViewProps) {
  const cat = useOpts("goal.category");
  const status = useOpts("goal.status");
  const lCat = live(ids(cfg.cat), cat.rows);
  const lStatus = live(ids(cfg.status), status.rows);
  const filters: Filter[] = [
    ...(lCat.length ? [{ col: "category_id", op: "in" as const, value: lCat }] : []),
    ...(lStatus.length ? [{ col: "status_id", op: "in" as const, value: lStatus }] : []),
  ];
  const { rows, fresh } = useRows("goals", { filters, order: GOAL_ORDER, limit: 500 });
  if (!cat.ready || !status.ready || !fresh) return null;
  const list = sortGoals(rows, pick<GoalSort>(cfg.sort, GOAL_SORTS, "manual"));
  if (!list.length) return <Note>보여 줄 목표가 없습니다</Note>;
  return (
    <>
      {list.map((g) => (
        <div key={g.id} className="w-row" tabIndex={0} data-go={`/goals/${g.id}`}>
          <span className="ellipsis grow">{g.title || "제목 없음"}</span>
          {g.end_date && <span className="meta">~{md(g.end_date)}</span>}
          <OptionChip options={status.rows} id={g.status_id} />
        </div>
      ))}
    </>
  );
}
function GoalsConfig({ cfg, set }: ConfigProps) {
  const cat = useOptions("goal.category");
  const status = useOptions("goal.status");
  return (
    <div className="stack">
      <F label="필터 (고르지 않으면 전체)">
        <div className="row">
          <MultiFilter label="카테고리" options={cat} value={ids(cfg.cat)} onChange={(v) => set({ cat: v })} />
          <MultiFilter label="상태" options={status} value={ids(cfg.status)} onChange={(v) => set({ status: v })} />
        </div>
      </F>
      <F label="정렬">
        <select value={pick<GoalSort>(cfg.sort, GOAL_SORTS, "manual")} onChange={(e) => set({ sort: e.target.value })}>
          {GOAL_SORTS.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
      </F>
    </div>
  );
}

// ---------- 업무 ----------
const WORK_DAYS = [[1, "오늘"], [7, "7일"], [30, "30일"]] as const;
const WORK_ICON: Record<string, string> = { schedule: "🗓️", log: "📝" };
function WorkView({ cfg }: ViewProps) {
  const days = pick(cfg.days, WORK_DAYS, 7);
  const pid = num(cfg.project, 0);
  const from = today();
  const to = addDays(from, days - 1);
  const proj: Filter[] = pid ? [{ col: "project_id", op: "=", value: pid }] : [];
  // Starting in the period, or started earlier and still running.
  const starting = useRows("work_logs", { filters: [...proj, { col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: [["date", "asc"], ["id", "asc"]], limit: 300 });
  const running = useRows("work_logs", { filters: [...proj, { col: "date", op: "<", value: from }, { col: "end_date", op: ">=", value: from }], order: [["date", "asc"], ["id", "asc"]], limit: 300 });
  const projects = useRows("projects").rows;
  const items = [...running.rows, ...starting.rows].filter((i) => i.kind !== "phase");
  if (!starting.fresh || !running.fresh) return null;
  if (!items.length) return <Note>{days === 1 ? "오늘" : `${days}일 안에`} 잡힌 업무가 없습니다</Note>;
  const pname = (id: number | null) => projects.find((p) => p.id === id)?.name;
  return (
    <>
      {items.map((i) => (
        <div key={i.id} className="w-row" tabIndex={0} data-go={`/work?date=${i.date < from ? from : i.date}&item=${i.id}`}>
          <span className="meta">{i.date < from ? "진행 중" : md(i.date)}</span>
          <span className="ellipsis grow">
            {WORK_ICON[i.kind] ?? "📝"} {i.title || "제목 없음"}
            {!pid && pname(i.project_id) && <span className="faint"> · {pname(i.project_id)}</span>}
          </span>
          {i.status && <span className="meta">{i.status}</span>}
        </div>
      ))}
    </>
  );
}
function WorkConfig({ cfg, set }: ConfigProps) {
  const projects = useRows("projects", { order: [["archived", "asc"], ["sort", "asc"], ["id", "asc"]] }).rows;
  const pid = num(cfg.project, 0);
  return (
    <div className="stack">
      <F label="프로젝트">
        <select value={pid} onChange={(e) => set({ project: Number(e.target.value) || null })}>
          <option value={0}>모든 프로젝트</option>
          {projects.filter((p) => !p.archived || p.id === pid).map((p) => <option key={p.id} value={p.id}>{p.name || "이름 없음"}</option>)}
        </select>
      </F>
      <F label="기간 (오늘부터)"><Seg value={pick(cfg.days, WORK_DAYS, 7)} items={WORK_DAYS} onChange={(days) => set({ days })} /></F>
    </div>
  );
}

// ---------- 일일 관리 (이번 주) ----------
// A day opens the same record dialog as the 일일 관리 page (check, memo, free
// memo); when the widget is large enough, a check item's chip checks it at once.
function DailyWeekView({ w, h }: ViewProps) {
  useWeekStart(); // follows the week start setting
  const t = today();
  const [from, to] = weekRange(t);
  const presets = useRows("daily_presets", { filters: [{ col: "archived", op: "=", value: 0 }], order: [["sort", "asc"], ["id", "asc"]] }).rows;
  const { data } = useLoad(() => api.dailyView(from, to), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  const [open, setOpen] = useState<string | null>(null);
  const roomy = w * h >= 8;
  const empty = { planned: [] as number[], logs: [] as Row[] };
  return (
    <div className="w-week">
      {daysBetween(from, to).map((d) => {
        const day = data?.[d] ?? empty;
        const done = new Set(day.logs.map((l) => l.preset_id));
        const shown = presets.filter((p) => day.planned.includes(p.id) || done.has(p.id));
        return (
          <button key={d} type="button" className={`w-day ${d === t ? "today" : ""}`} onClick={() => setOpen(d)} title={`${fmtDate(d)} 기록하기`}>
            <span className="w-day-head">{WEEKDAYS[parseYmd(d).getDay()]} {Number(d.slice(8))}</span>
            <span className="w-day-items">
              {shown.map((p) =>
                roomy ? (
                  <span
                    key={p.id}
                    role="button"
                    tabIndex={0}
                    className="w-check"
                    title={p.kind === "memo" ? `${p.label} 메모 쓰기` : done.has(p.id) ? `${p.label} 체크 해제` : `${p.label} 체크`}
                    onClick={(e) => {
                      if (p.kind === "memo") return; // the day dialog opens for the memo
                      e.stopPropagation();
                      void run(() => toggleCheck(d, p.id, day.logs));
                    }}
                    onKeyDown={(e) => {
                      if ((e.key !== "Enter" && e.key !== " ") || p.kind === "memo") return;
                      e.preventDefault();
                      e.stopPropagation();
                      void run(() => toggleCheck(d, p.id, day.logs));
                    }}
                  >
                    <Chip label={p.label} color={p.color} faded={!done.has(p.id)} icon={p.emoji ? <PresetIcon emoji={p.emoji} color={p.color} size={14} /> : undefined} />
                  </span>
                ) : (
                  <span key={p.id} className={`w-dot ${done.has(p.id) ? "" : "faded"}`} title={p.label} style={{ ["--c" as any]: p.color || "#9b9b9b" }} />
                ),
              )}
            </span>
          </button>
        );
      })}
      {open && <DayModal date={open} day={data?.[open] ?? empty} presets={presets} onClose={() => setOpen(null)} />}
    </div>
  );
}

// ---------- 일기 ----------
function previewOf(r: Row) {
  try {
    return Object.values(JSON.parse(r.values_json)).filter((x) => typeof x === "string" && x).join(" · ");
  } catch {
    return "";
  }
}
function DiaryView() {
  const t = today();
  const { rows, loading } = useRows("diary_entries", { filters: [{ col: "date", op: "<=", value: t }], order: [["date", "desc"]], limit: 15 });
  if (loading) return null;
  const mine = rows.find((r) => r.date === t);
  return (
    <>
      <div className="w-row" tabIndex={0} data-go={`/diary?date=${t}`}>
        {mine ? (
          <>
            <b>오늘</b>
            <span className="ellipsis grow faint">{previewOf(mine) || "내용 없음"}</span>
          </>
        ) : (
          <b className="w-link">✏️ 오늘 일기 쓰기</b>
        )}
      </div>
      {rows.filter((r) => r.date !== t).map((r) => (
        <div key={r.id} className="w-row" tabIndex={0} data-go={`/diary?date=${r.date}`}>
          <span className="meta">{fmtDate(r.date)}</span>
          <span className="ellipsis grow">{r.mood ? `${"★".repeat(r.mood)} ` : ""}{previewOf(r) || "내용 없음"}</span>
        </div>
      ))}
    </>
  );
}

export const DEFS: WidgetDef[] = [
  { type: "quickMemo", icon: "⚡", label: "빠른 메모", desc: "한 줄 적고 Enter로 메모에 저장", size: [3, 1], path: () => "/memos", View: QuickMemo },
  { type: "memo", icon: "📝", label: "메모", desc: "고른 메모의 앞부분, 또는 최근 메모 목록", size: [2, 2], path: (c) => (num(c.memoId, 0) ? `/memos?open=${c.memoId}` : "/memos"), View: MemoView, Config: MemoConfig },
  { type: "tasks", icon: "✅", label: "할 일", desc: "마감이 가까운 할 일, 또는 남은 할 일 전체", size: [2, 2], path: () => "/tasks", note: (c) => labelOf(TASK_MODES, pick(c.mode, TASK_MODES, "due")), View: TasksView, Config: TasksConfig },
  { type: "events", icon: "🗓️", label: "일정", desc: "오늘(또는 며칠 안)의 일정", size: [2, 2], path: () => "/calendar", note: (c) => labelOf(EVENT_DAYS, pick(c.days, EVENT_DAYS, 1)), View: EventsView, Config: EventsConfig },
  { type: "expenses", icon: "💳", label: "지출 내역", desc: "미리 정한 기간·필터·정렬로 본 지출과 합계", size: [2, 2], path: () => "/ledger/list", note: (c) => labelOf(EX_RANGES, pick(c.range, EX_RANGES, "month")), View: ExpensesView, Config: ExpensesConfig },
  { type: "ledgerDash", icon: "📊", label: "가계부 대시보드", desc: "기간 안의 총 지출, 하루 평균, 품목별 비율", size: [2, 2], path: () => "/ledger/dashboard", note: (c) => labelOf(DASH_PERIODS, pick(c.period, DASH_PERIODS, "month")), View: DashView, Config: DashConfig },
  { type: "subs", icon: "🔁", label: "정기 결제", desc: "앞으로 며칠 안에 나갈 정기 결제", size: [2, 2], path: () => "/ledger/subs", note: (c) => `${pick(c.days, SUB_DAYS, 7)}일 안`, View: SubsView, Config: SubsConfig },
  { type: "inbox", icon: "🔔", label: "알림함", desc: "확인이 필요한 결제 알림", size: [2, 2], path: () => "/ledger/inbox", onOpen: () => setPref("ledger.inbox.tab", "pending"), View: InboxView },
  { type: "goals", icon: "🎯", label: "목표", desc: "고른 카테고리·상태의 목표 목록", size: [2, 2], path: () => "/goals", View: GoalsView, Config: GoalsConfig },
  { type: "work", icon: "💼", label: "업무", desc: "오늘부터 며칠 안의 업무 일정·기록", size: [2, 2], path: (c) => (num(c.project, 0) ? `/work?project=${c.project}` : "/work"), note: (c) => labelOf(WORK_DAYS, pick(c.days, WORK_DAYS, 7)), View: WorkView, Config: WorkConfig },
  { type: "dailyWeek", icon: "📅", label: "일일 관리 (이번 주)", desc: "이번 주 요일별로 한 것·할 것", size: [4, 1], path: () => "/daily", onOpen: () => setPref("daily.mode", "week"), View: DailyWeekView },
  { type: "diary", icon: "📔", label: "일기", desc: "오늘 일기 쓰기와 최근 일기", size: [2, 2], path: () => `/diary?date=${today()}`, View: DiaryView },
];
export const defOf = (type: string) => DEFS.find((d) => d.type === type);
